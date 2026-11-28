//! Commits and PRs linked to a todo (Change with AI). A link names the commit by its full sha and the PR by its id
//! (`host/owner/repo#n`); the commit or PR itself stays in its own table. Linking twice is one link.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// `commit` or `pr`.
    pub kind: String,
    /// The full sha, or the PR's id.
    pub reference: String,
    /// The commit's subject or the PR's title; `None` when it is no longer in Katniss.
    pub title: Option<String>,
    pub url: Option<String>,
    /// When the commit was made or the PR opened.
    pub ts: Option<i64>,
    pub project: Option<String>,
}

impl Link {
    /// `a1b2c3d` for a commit, `#12` for a PR.
    pub fn short(&self) -> String {
        if self.kind == "commit" {
            self.reference.chars().take(7).collect()
        } else {
            self.reference
                .rsplit_once('#')
                .map_or(self.reference.clone(), |(_, n)| format!("#{n}"))
        }
    }

    pub fn to_json(&self) -> Value {
        json!({"kind": self.kind, "ref": self.reference, "short": self.short(), "title": self.title,
               "url": self.url, "ts": self.ts, "project": self.project})
    }
}

/// The web page of a commit when its project is a GitHub repository (`github.com/owner/repo`).
pub fn commit_url(project_key: &str, sha: &str) -> Option<String> {
    project_key
        .starts_with("github.com/")
        .then(|| format!("https://{project_key}/commit/{sha}"))
}

/// Links `reference` to the todo; false when it was linked already.
pub fn link(
    conn: &Connection,
    todo: i64,
    kind: &str,
    reference: &str,
    now: i64,
) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "INSERT OR IGNORE INTO todo_links(todo_id, kind, ref, created_at) VALUES(?1, ?2, ?3, ?4)",
        params![todo, kind, reference, now],
    )?;
    Ok(n == 1)
}

/// False when it wasn't linked.
pub fn unlink(conn: &Connection, todo: i64, kind: &str, reference: &str) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "DELETE FROM todo_links WHERE todo_id=?1 AND kind=?2 AND ref=?3",
        params![todo, kind, reference],
    )?;
    Ok(n == 1)
}

/// The todo's links, the newest work first.
pub fn for_todo(conn: &Connection, todo: i64) -> rusqlite::Result<Vec<Link>> {
    let mut s =
        conn.prepare("SELECT kind, ref FROM todo_links WHERE todo_id=?1 ORDER BY created_at, ref")?;
    let refs: Vec<(String, String)> = s
        .query_map([todo], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::with_capacity(refs.len());
    for (kind, reference) in refs {
        out.push(resolve(conn, &kind, &reference)?);
    }
    out.sort_by_key(|l| std::cmp::Reverse(l.ts.unwrap_or(0)));
    Ok(out)
}

/// Title, time, project key (commit) or URL (PR), project name.
type Found = (Option<String>, Option<i64>, Option<String>, Option<String>);

/// What Katniss knows about a commit or PR it was told to link.
pub fn resolve(conn: &Connection, kind: &str, reference: &str) -> rusqlite::Result<Link> {
    let found: Option<Found> = if kind == "commit" {
        conn.query_row(
            "SELECT c.subject, c.ts, p.key, p.name FROM commits c LEFT JOIN projects p ON p.id=c.project_id WHERE c.sha=?1",
            [reference],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
    } else {
        conn.query_row(
            "SELECT r.title, r.created_at, r.url, p.name FROM prs r LEFT JOIN projects p ON p.id=r.project_id WHERE r.id=?1",
            [reference],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
    };
    let (title, ts, third, project) = found.unwrap_or((None, None, None, None));
    let url = if kind == "commit" {
        third.as_deref().and_then(|k| commit_url(k, reference))
    } else {
        third
    };
    Ok(Link {
        kind: kind.to_string(),
        reference: reference.to_string(),
        title,
        url,
        ts,
        project,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_made_once_and_reads_back_with_its_commit() {
        let c = crate::db::open_in_memory().unwrap();
        c.execute_batch(
            "INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1, 'github.com/o/ledger', 'ledger', 0, 0);
             INSERT INTO commits(sha, project_id, ts, subject) VALUES('a1b2c3d4e5f6', 1, 50, 'fix: pacing rounding');
             INSERT INTO prs(id, project_id, number, title, url, created_at) VALUES('github.com/o/ledger#12', 1, 12, 'Pacing', 'https://github.com/o/ledger/pull/12', 60);
             INSERT INTO todos(id, text, status, created_at, updated_at) VALUES(7, 'Pacing report', 'open', 0, 0);",
        )
        .unwrap();
        assert!(link(&c, 7, "commit", "a1b2c3d4e5f6", 100).unwrap());
        assert!(
            !link(&c, 7, "commit", "a1b2c3d4e5f6", 101).unwrap(),
            "twice is once"
        );
        assert!(link(&c, 7, "pr", "github.com/o/ledger#12", 102).unwrap());
        let l = for_todo(&c, 7).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].short(), "#12", "the newest work first");
        assert_eq!(l[1].short(), "a1b2c3d");
        assert_eq!(l[1].title.as_deref(), Some("fix: pacing rounding"));
        assert_eq!(
            l[1].url.as_deref(),
            Some("https://github.com/o/ledger/commit/a1b2c3d4e5f6")
        );
        assert!(unlink(&c, 7, "commit", "a1b2c3d4e5f6").unwrap());
        assert!(!unlink(&c, 7, "commit", "a1b2c3d4e5f6").unwrap());
        // A forgotten todo takes its links with it.
        c.execute("DELETE FROM todos WHERE id=7", []).unwrap();
        let n: i64 = c
            .query_row("SELECT count(*) FROM todo_links", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }
}
