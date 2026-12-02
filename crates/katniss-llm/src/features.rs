//! Feature grouping, the deterministic part (PLAN A3.4). A feature is the piece of work behind a
//! branch or a ticket: its sessions, commits and PRs. Items are joined when they share a branch
//! (other than `main` and friends) or a ticket key such as `AD-1483`, and a ticket joins every
//! branch that carries it. Everything is recomputed from the stored data on each run and written
//! back by identity (branches, then slug), so running it twice changes nothing and a later PR that
//! links two branches merges their features.
//!
//! Ticket keys are only recognised for prefixes that appear in capitals somewhere in the data (PR
//! titles, commit subjects, session summaries) at least twice, so `phase-11-ux` or `UTF-8` are not
//! tickets while `fix/ad-1854-…` is.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rusqlite::{params, Connection};
use serde_json::Value;

const TRUNK: [&str; 12] = [
    "main",
    "master",
    "develop",
    "development",
    "dev",
    "staging",
    "stage",
    "production",
    "prod",
    "trunk",
    "head",
    "origin",
];
/// Prefixes that look like ticket keys but never are.
const NOT_TICKETS: [&str; 14] = [
    "UTF", "SHA", "MD", "GPT", "ISO", "RFC", "TLS", "SSL", "AES", "RSA", "HS", "RS", "ES", "PR",
];
const MERGED_QUIET_SECS: i64 = 7 * 86_400;
const STALE_SECS: i64 = 30 * 86_400;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub features: usize,
    pub created: usize,
    pub merged_away: usize,
    pub sessions: usize,
    pub events: usize,
}

pub fn is_trunk(branch: &str) -> bool {
    let b = branch
        .trim()
        .trim_start_matches("refs/heads/")
        .to_lowercase();
    b.is_empty() || TRUNK.contains(&b.as_str()) || b.starts_with("release")
}

fn clean_branch(b: &str) -> Option<String> {
    let b = b.trim().trim_start_matches("refs/heads/");
    let b = b.strip_prefix("origin/").unwrap_or(b);
    (!is_trunk(b)).then(|| b.to_string())
}

/// Every `ABC-123` in `text` whose prefix is a known ticket prefix, upper-cased.
pub fn tickets(text: &str, prefixes: &BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        // A key starts at a word boundary.
        if chars[i].is_ascii_alphabetic() && (i == 0 || !chars[i - 1].is_alphanumeric()) {
            let mut j = i;
            while j < chars.len() && chars[j].is_ascii_alphabetic() {
                j += 1;
            }
            let letters = j - i;
            if (2..=5).contains(&letters) && j < chars.len() && chars[j] == '-' {
                let mut k = j + 1;
                while k < chars.len() && chars[k].is_ascii_digit() {
                    k += 1;
                }
                let digits = k - (j + 1);
                let boundary = k >= chars.len() || !chars[k].is_alphanumeric();
                if (1..=6).contains(&digits) && boundary {
                    let prefix: String = chars[i..j].iter().collect::<String>().to_uppercase();
                    if prefixes.contains(&prefix) {
                        let num: String = chars[j + 1..k].iter().collect();
                        out.push(format!("{prefix}-{num}"));
                    }
                }
                i = k.max(i + 1);
                continue;
            }
            i = j.max(i + 1);
            continue;
        }
        i += 1;
    }
    out.sort();
    out.dedup();
    out
}

/// Prefixes seen in capitals (`AD-1483`) at least twice across `texts`.
fn learn_prefixes<'a>(texts: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for t in texts {
        let chars: Vec<char> = t.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i].is_ascii_uppercase() && (i == 0 || !chars[i - 1].is_alphanumeric()) {
                let mut j = i;
                while j < chars.len() && chars[j].is_ascii_uppercase() {
                    j += 1;
                }
                if (2..=5).contains(&(j - i))
                    && j + 1 < chars.len()
                    && chars[j] == '-'
                    && chars[j + 1].is_ascii_digit()
                {
                    *counts.entry(chars[i..j].iter().collect()).or_default() += 1;
                }
                i = j.max(i + 1);
            } else {
                i += 1;
            }
        }
    }
    counts
        .into_iter()
        .filter(|(p, n)| *n >= 2 && !NOT_TICKETS.contains(&p.as_str()))
        .map(|(p, _)| p)
        .collect()
}

/// An item that belongs to a feature, with the keys that join it to others.
struct Item {
    project_id: i64,
    keys: Vec<String>,
    ts: i64,
    target: Target,
    pr_state: Option<(String, i64)>,
    /// A title this item would give the feature, and how much it is worth (PR > session > nothing).
    title: Option<(u8, String)>,
}

enum Target {
    Session(String),
    Event(i64),
}

struct Dsu {
    parent: Vec<usize>,
}

impl Dsu {
    fn find(&mut self, x: usize) -> usize {
        if self.parent[x] != x {
            let r = self.find(self.parent[x]);
            self.parent[x] = r;
        }
        self.parent[x]
    }
    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.parent[b.max(a)] = a.min(b);
        }
    }
}

pub fn assign(conn: &Connection, now: i64) -> rusqlite::Result<Stats> {
    // Immediate: it reads, then writes. A deferred one fails at once ("database is locked", the busy wait does not apply)
    // when another connection commits in between (found 2026-12-02: 141 failures of `index:sync` in one day).
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    attach_t3_projects(&tx)?;
    let items = gather(&tx)?;
    let mut stats = Stats::default();

    let mut by_project: BTreeMap<i64, Vec<&Item>> = BTreeMap::new();
    for it in items.iter().filter(|i| !i.keys.is_empty()) {
        by_project.entry(it.project_id).or_default().push(it);
    }
    for (project_id, items) in by_project {
        // Union-find over the keys of this project: items sharing any key share a feature.
        let mut index: HashMap<&str, usize> = HashMap::new();
        for it in &items {
            for k in &it.keys {
                let n = index.len();
                index.entry(k.as_str()).or_insert(n);
            }
        }
        let mut dsu = Dsu {
            parent: (0..index.len()).collect(),
        };
        for it in &items {
            let first = index[it.keys[0].as_str()];
            for k in &it.keys[1..] {
                dsu.union(first, index[k.as_str()]);
            }
        }
        let mut groups: BTreeMap<usize, Vec<&Item>> = BTreeMap::new();
        for it in &items {
            let root = dsu.find(index[it.keys[0].as_str()]);
            groups.entry(root).or_default().push(it);
        }
        for group in groups.values() {
            write_feature(&tx, project_id, group, now, &mut stats)?;
        }
    }
    // A session this pass no longer joins to anything (a rule got stricter, or its branch was
    // renamed) goes back to loose, unless the Haiku step filed it (`meta.grouped`).
    let keyed: BTreeSet<&str> = items
        .iter()
        .filter(|i| !i.keys.is_empty())
        .filter_map(|i| match &i.target {
            Target::Session(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let stale: Vec<String> = {
        let mut s = tx.prepare(
            "SELECT id FROM sessions WHERE feature_id IS NOT NULL
               AND json_extract(COALESCE(meta, '{}'), '$.grouped') IS NULL",
        )?;
        let ids = s
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        ids.into_iter()
            .filter(|id| !keyed.contains(id.as_str()))
            .collect()
    };
    for id in &stale {
        tx.execute("UPDATE sessions SET feature_id=NULL WHERE id=?1", [id])?;
    }
    // A feature nothing points at any more (its items moved or were deleted) goes away.
    let gone = tx.execute(
        "DELETE FROM features WHERE NOT EXISTS (SELECT 1 FROM sessions WHERE feature_id = features.id)
           AND NOT EXISTS (SELECT 1 FROM events WHERE feature_id = features.id)",
        [],
    )?;
    stats.features =
        tx.query_row("SELECT count(*) FROM features", [], |r| r.get::<_, i64>(0))? as usize;
    stats.merged_away += gone;
    tx.commit()?;
    Ok(stats)
}

/// T3 threads whose working directory is gone (deleted threads) still name their project; attach it
/// when exactly one project has that name.
fn attach_t3_projects(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE sessions SET project_id = (SELECT p.id FROM projects p WHERE p.name = json_extract(sessions.meta, '$.t3.project'))
         WHERE project_id IS NULL AND json_extract(COALESCE(meta, '{}'), '$.t3.project') IS NOT NULL
           AND (SELECT count(*) FROM projects p WHERE p.name = json_extract(sessions.meta, '$.t3.project')) = 1",
        [],
    )?;
    Ok(())
}

fn gather(conn: &Connection) -> rusqlite::Result<Vec<Item>> {
    // Learn the ticket prefixes first, from every text that may carry a key.
    let mut texts: Vec<String> = Vec::new();
    for sql in [
        "SELECT title FROM prs WHERE title IS NOT NULL",
        "SELECT subject FROM commits WHERE subject IS NOT NULL",
        "SELECT summary FROM sessions WHERE summary IS NOT NULL",
        "SELECT title FROM sessions WHERE title IS NOT NULL",
    ] {
        let mut s = conn.prepare(sql)?;
        texts.extend(
            s.query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?,
        );
    }
    let prefixes = learn_prefixes(texts.iter().map(String::as_str));

    let mut out = Vec::new();
    let mut pr_keys: HashMap<String, Vec<String>> = HashMap::new();
    {
        let mut s = conn.prepare(
            "SELECT r.id, r.project_id, r.branch, r.title, r.state, COALESCE(r.merged_at, 0),
                    COALESCE(r.merged_at, r.updated_at, r.created_at, 0)
             FROM prs r LEFT JOIN projects p ON p.id = r.project_id
             WHERE r.project_id IS NOT NULL AND COALESCE(p.excluded, 0) = 0",
        )?;
        let rows = s.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
            ))
        })?;
        for row in rows {
            let (id, project_id, branch, title, state, merged_at, ts) = row?;
            let mut keys = Vec::new();
            if let Some(b) = branch.as_deref().and_then(clean_branch) {
                keys.extend(tickets(&b, &prefixes).into_iter().map(|t| format!("t:{t}")));
                keys.push(format!("b:{b}"));
            }
            if let Some(t) = &title {
                keys.extend(tickets(t, &prefixes).into_iter().map(|t| format!("t:{t}")));
            }
            let state = if merged_at > 0 {
                "merged".into()
            } else {
                state.unwrap_or_default()
            };
            let pr_state = (state, merged_at.max(ts));
            pr_keys.insert(id.to_lowercase(), keys.clone());
            if !keys.is_empty() {
                // The PR itself needs no row: its events carry it. Its title names the feature.
                out.push(Item {
                    project_id,
                    keys,
                    ts,
                    target: Target::Event(-1),
                    pr_state: Some(pr_state),
                    title: title.map(|t| (3, t)),
                });
            }
        }
    }
    {
        let mut s = conn.prepare(
            "SELECT s.id, s.project_id, s.branch, s.summary, s.title, COALESCE(s.last_at, s.started_at, 0)
             FROM sessions s LEFT JOIN projects p ON p.id = s.project_id
             WHERE s.project_id IS NOT NULL AND COALESCE(p.excluded, 0) = 0",
        )?;
        let rows = s.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?;
        for row in rows {
            let (id, project_id, branch, summary, title, ts) = row?;
            let sum: Value = summary
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(Value::Null);
            let mut keys = Vec::new();
            if let Some(b) = branch.as_deref().and_then(clean_branch) {
                // A session on a feature branch belongs to that branch's work. Tickets it merely
                // mentions are ignored: an audit or a PR review names several and would glue
                // unrelated features together (the A3 labelling found 39 sessions in one).
                keys.extend(tickets(&b, &prefixes).into_iter().map(|t| format!("t:{t}")));
                keys.push(format!("b:{b}"));
            } else {
                // Trunk or no branch: one ticket in the summary names the work; several mean a review
                // or an audit, which the Haiku step files (or leaves loose).
                let named: BTreeSet<String> = sum["tickets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .flat_map(|t| tickets(t, &prefixes))
                    .collect();
                if named.len() == 1 {
                    keys.extend(named.into_iter().map(|t| format!("t:{t}")));
                }
            }
            let name = sum["title"].as_str().map(str::to_string).or(title);
            out.push(Item {
                project_id,
                keys,
                ts,
                target: Target::Session(id),
                pr_state: None,
                title: name.map(|t| (2, t)),
            });
        }
    }
    {
        let mut s = conn.prepare(
            "SELECT e.id, e.kind, e.project_id, e.ts, e.payload FROM events e
             LEFT JOIN projects p ON p.id = e.project_id
             WHERE e.kind IN ('commit','pr_open','pr_update','pr_merge','pr_close','pr_review','pr_comment')
               AND e.project_id IS NOT NULL AND COALESCE(p.excluded, 0) = 0",
        )?;
        let rows = s.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        for row in rows {
            let (id, kind, project_id, ts, payload) = row?;
            let p: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
            let keys = if kind == "commit" {
                let mut keys = Vec::new();
                for b in p["branches"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    if let Some(b) = clean_branch(b) {
                        keys.extend(tickets(&b, &prefixes).into_iter().map(|t| format!("t:{t}")));
                        keys.push(format!("b:{b}"));
                    }
                }
                if let Some(subject) = p["subject"].as_str() {
                    keys.extend(
                        tickets(subject, &prefixes)
                            .into_iter()
                            .map(|t| format!("t:{t}")),
                    );
                }
                keys
            } else {
                p["pr"]
                    .as_str()
                    .and_then(|pr| pr_keys.get(&pr.to_lowercase()))
                    .cloned()
                    .unwrap_or_default()
            };
            out.push(Item {
                project_id,
                keys,
                ts,
                target: Target::Event(id),
                pr_state: None,
                title: None,
            });
        }
    }
    Ok(out)
}

fn write_feature(
    conn: &Connection,
    project_id: i64,
    group: &[&Item],
    now: i64,
    stats: &mut Stats,
) -> rusqlite::Result<()> {
    let mut branches: BTreeSet<String> = BTreeSet::new();
    let mut ticket_keys: BTreeSet<(String, u32)> = BTreeSet::new();
    for it in group {
        for k in &it.keys {
            if let Some(b) = k.strip_prefix("b:") {
                branches.insert(b.to_string());
            } else if let Some(t) = k.strip_prefix("t:") {
                let (p, n) = t.split_once('-').unwrap_or((t, "0"));
                ticket_keys.insert((p.to_string(), n.parse().unwrap_or(0)));
            }
        }
    }
    let slug = match ticket_keys.iter().next() {
        Some((p, n)) => format!("{}-{n}", p.to_lowercase()),
        None => slugify(branches.iter().next().map_or("feature", String::as_str)),
    };
    let first_ts = group
        .iter()
        .map(|i| i.ts)
        .filter(|&t| t > 0)
        .min()
        .unwrap_or(now);
    let last_ts = group.iter().map(|i| i.ts).max().unwrap_or(now);
    let title = group
        .iter()
        .filter_map(|i| i.title.as_ref().map(|(w, t)| (*w, i.ts, t)))
        // PR title first; among equals the earliest item (the one that started the work).
        .max_by_key(|(w, ts, _)| (*w, std::cmp::Reverse(*ts)))
        .map(|(_, _, t)| t.clone())
        .unwrap_or_else(|| match branches.iter().next() {
            Some(b) => humanise(b),
            None => slug.to_uppercase(),
        });
    let merged_pr = group
        .iter()
        .filter_map(|i| i.pr_state.as_ref())
        .any(|(s, _)| s == "merged");
    let branches_json =
        serde_json::to_string(&branches.iter().collect::<Vec<_>>()).unwrap_or_default();

    // Existing features this group already is: one of its branches, or its slug.
    let mut existing: BTreeSet<i64> = BTreeSet::new();
    {
        let mut s = conn.prepare("SELECT id, slug, branches FROM features WHERE project_id=?1")?;
        let rows = s.query_map([project_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?;
        for row in rows {
            let (id, s, b) = row?;
            let theirs: Vec<String> = b
                .as_deref()
                .and_then(|b| serde_json::from_str(b).ok())
                .unwrap_or_default();
            if s == slug || theirs.iter().any(|x| branches.contains(x)) {
                existing.insert(id);
            }
        }
    }
    let status_of = |old: Option<&str>| -> &'static str {
        if old == Some("abandoned") {
            "abandoned"
        } else if merged_pr && now - last_ts > MERGED_QUIET_SECS {
            "merged"
        } else if !merged_pr && now - last_ts > STALE_SECS {
            "stale"
        } else {
            "active"
        }
    };
    let fid = match existing.iter().next().copied() {
        None => {
            conn.execute(
                "INSERT INTO features(project_id, slug, title, status, branches, first_ts, last_ts)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    project_id,
                    slug,
                    title,
                    status_of(None),
                    branches_json,
                    first_ts,
                    last_ts
                ],
            )?;
            stats.created += 1;
            conn.last_insert_rowid()
        }
        Some(keep) => {
            for &other in existing.iter().skip(1) {
                conn.execute(
                    "UPDATE sessions SET feature_id=?1 WHERE feature_id=?2",
                    params![keep, other],
                )?;
                conn.execute(
                    "UPDATE events SET feature_id=?1 WHERE feature_id=?2",
                    params![keep, other],
                )?;
                conn.execute("DELETE FROM features WHERE id=?1", [other])?;
                stats.merged_away += 1;
            }
            let old: Option<String> =
                conn.query_row("SELECT status FROM features WHERE id=?1", [keep], |r| {
                    r.get(0)
                })?;
            // The slug may have to move (a ticket joined the branch); the merged rows are gone, so it is free.
            conn.execute(
                "UPDATE features SET slug=?2, title=?3, status=?4, branches=?5, first_ts=?6, last_ts=?7 WHERE id=?1",
                params![keep, slug, title, status_of(old.as_deref()), branches_json, first_ts, last_ts],
            )?;
            keep
        }
    };
    for it in group {
        match &it.target {
            Target::Session(id) => {
                stats.sessions += conn.execute(
                    "UPDATE sessions SET feature_id=?2 WHERE id=?1 AND COALESCE(feature_id, 0) != ?2",
                    params![id, fid],
                )?;
            }
            Target::Event(id) if *id > 0 => {
                stats.events += conn.execute(
                    "UPDATE events SET feature_id=?2 WHERE id=?1 AND COALESCE(feature_id, 0) != ?2",
                    params![id, fid],
                )?;
            }
            Target::Event(_) => {}
        }
    }
    Ok(())
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(80).collect()
}

/// A readable name from a branch when nothing better exists: `fix/ad-1854-publishing-pro` →
/// `Ad 1854 publishing pro`; a bare ticket key slug (`ad-1854`) is upper-cased instead.
fn humanise(branch: &str) -> String {
    let name = branch.rsplit_once('/').map_or(branch, |(_, n)| n);
    let words = name.replace(['-', '_'], " ");
    let mut c = words.chars();
    c.next().map_or(branch.to_string(), |f| {
        f.to_uppercase().collect::<String>() + c.as_str()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn tickets_are_found_in_any_case_and_only_for_known_prefixes() {
        let known = p(&["AD", "AS"]);
        assert_eq!(tickets("fix/ad-1854-publishing", &known), vec!["AD-1854"]);
        assert_eq!(
            tickets("fix/AD-2166-creator and AS-7, AD-2166", &known),
            vec!["AD-2166", "AS-7"]
        );
        assert!(tickets("phase-11-ux utf-8 sha-256 xad-12 ad-12x", &known).is_empty());
        assert_eq!(tickets("(AD-1483)", &known), vec!["AD-1483"]);
    }

    #[test]
    fn prefixes_are_learned_from_capitals_twice_and_never_from_the_deny_list() {
        let texts = [
            "feat(AD-1) x",
            "AD-2 and UTF-8",
            "once ZZ-1",
            "UTF-8 UTF-8 UTF-16",
            "phase-11",
        ];
        assert_eq!(learn_prefixes(texts.iter().copied()), p(&["AD"]));
    }

    #[test]
    fn trunk_branches_are_recognised() {
        for b in [
            "main",
            "master",
            "develop",
            "staging",
            "HEAD",
            "release/1.2",
            "origin",
            "",
        ] {
            assert!(is_trunk(b), "{b}");
        }
        for b in ["a1-idle", "fix/ad-1", "t3/x", "mainline-fix"] {
            assert!(!is_trunk(b), "{b}");
        }
    }

    #[test]
    fn slugs_and_fallback_titles() {
        assert_eq!(
            slugify("fix/AD-2166-creator_interval"),
            "fix-ad-2166-creator-interval"
        );
        assert_eq!(
            humanise("fix/ad-1854-publishing-pro"),
            "Ad 1854 publishing pro"
        );
        assert_eq!(humanise("phase-11-ux"), "Phase 11 ux");
    }
}
