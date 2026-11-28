//! What Katniss adds on a Katniss whose `hello` lists `ext-ui-4` (the Phase 17 completion contract, all additive to
//! protocol v5): the `timeline` of a Daybook's day, the `metrics` on top of Usage, the Work log's "Pick a day…" date
//! accessory, `ext_view_state {loading}` around slow fetches, and follow-up `suggestions` under an answer, made from its
//! sources without asking a model. A Katniss without `ext-ui-4` never receives any of these shapes.

use std::sync::{Condvar, Mutex as StdMutex};

use super::*;
use crate::panel_blocks as b;

/// How long a fetch may take before the view's loading bar shows.
pub const LOADING_AFTER: Duration = Duration::from_millis(150);

/// The Work log's accessory id (`ext_action {row_id: "accessory", action_id: "day"}`).
pub const DAY_ACCESSORY: &str = "day";

/// The Work log's `date` search accessory: "Pick a day…", showing the picked day (`None`: the chips decide).
pub fn worklog_accessory(day: Option<&str>) -> Value {
    json!({"kind": "date", "id": DAY_ACCESSORY, "label": "Pick a day", "value": day,
           "placeholder": "Pick a day…"})
}

/// What the Work log says while a picked day has nothing logged (`ext_view_state.empty`): the day in words, and the
/// same help as Today's.
pub fn worklog_empty(day: &str, today: &str) -> Value {
    let title = match day_title(day, today).as_str() {
        "Today" => "Nothing logged today".to_string(),
        "Yesterday" => "Nothing logged yesterday".to_string(),
        d => format!("Nothing logged on {d}"),
    };
    let help = CHIP_EMPTY
        .iter()
        .find(|(v, c, ..)| *v == "worklog" && *c == "today")
        .map_or("", |e| e.3);
    json!({"title": title, "subtitle": help})
}

/// The view state of the Work log with a picked day (`Some`): no scope tab selected, the day's own empty text, the
/// accessory showing it; or back on the scope tab `chip` (`None`): its declared empty text, the accessory cleared.
pub fn worklog_day_state(day: Option<&str>, chip: &str, today: &str) -> Value {
    match day {
        Some(d) => json!({"search_accessory": worklog_accessory(Some(d)), "scope": null,
                          "empty": worklog_empty(d, today)}),
        None => json!({"search_accessory": worklog_accessory(None), "scope": chip, "empty": null}),
    }
}

/// Whether a Work log query leaves a picked day for the scope tabs. With a day picked Katniss selects no tab, so a
/// `filter` is the person choosing one: another tab, or the one that was selected before (same text: not a
/// keystroke; an older Katniss keeps sending that tab's id with each keystroke). No `filter` keeps the day.
pub fn leaves_picked_day(
    picked: bool,
    chip: &str,
    text: &str,
    filter: Option<&str>,
    new_text: &str,
) -> bool {
    match filter.filter(|f| !f.is_empty()) {
        Some(f) => picked && (f != chip || text == new_text),
        None => false,
    }
}

/// A picked day as `YYYY-MM-DD`, or why it isn't one. `null` (the picker was cleared) is `Ok(None)`.
pub fn picked_day(value: &Value) -> Result<Option<String>, String> {
    match value {
        Value::Null => Ok(None),
        Value::String(s) if s.trim().is_empty() => Ok(None),
        Value::String(s) => chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
            .map(|d| Some(d.format("%Y-%m-%d").to_string()))
            .map_err(|_| format!("{s:?} isn't a day")),
        other => Err(format!("{other} isn't a day")),
    }
}

/// A coding agent's name as people say it.
pub fn tool_label(tool: &str) -> &str {
    match tool {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "opencode" => "opencode",
        "cursor" => "Cursor",
        "t3" => "T3 Code",
        other => other,
    }
}

/// The `timeline` block of a day from the daemon's `day_timeline`: sessions, meetings, commits and PRs with their
/// local times and Lucide icons. `None` when nothing happened that day (the Daybook's sections are then the whole
/// detail).
pub fn timeline_block(v: &Value) -> Option<Value> {
    let items: Vec<Value> = v["items"]
        .as_array()?
        .iter()
        .map(|it| {
            let s = |k: &str| it[k].as_str().unwrap_or("").to_string();
            let project = s("project");
            let with_project = |first: String| {
                [first, project.clone()]
                    .into_iter()
                    .filter(|x| !x.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ")
            };
            let (title, meta, icon) = match s("kind").as_str() {
                "session" => (
                    s("title"),
                    with_project(tool_label(&s("tool")).to_string()),
                    "terminal",
                ),
                "meeting" => (
                    s("title"),
                    match it["minutes"].as_i64() {
                        Some(m) if m > 0 => format!("Meeting · {m} min"),
                        _ => "Meeting".to_string(),
                    },
                    "mic",
                ),
                "commit" => (
                    s("title"),
                    with_project("Commit".into()),
                    "git-commit-horizontal",
                ),
                "pr" => {
                    let merged = it["event"] == "merged";
                    let what = match it["number"].as_i64() {
                        Some(n) => format!("PR #{n} {}", if merged { "merged" } else { "opened" }),
                        None => format!("PR {}", if merged { "merged" } else { "opened" }),
                    };
                    (
                        s("title"),
                        with_project(what),
                        if merged {
                            "git-merge"
                        } else {
                            "git-pull-request"
                        },
                    )
                }
                _ => (s("title"), project.clone(), "circle-dot"),
            };
            let title = if title.trim().is_empty() {
                "(untitled)".to_string()
            } else {
                title
            };
            b::timeline_item(&s("time"), &title, &meta, icon)
        })
        .collect();
    (!items.is_empty()).then(|| b::timeline(items))
}

/// The question a cited title makes, after redaction: a title that redaction would change is not offered (a question
/// that carries a secret, or a marker in its place, isn't one to ask).
fn safe_title(t: &str) -> Option<String> {
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = t.trim_end_matches(['.', '?', '!', ':', ';', ',']).trim();
    if t.is_empty() {
        return None;
    }
    let r = katniss_core::redact::redact(t);
    if r.changed() {
        return None;
    }
    let mut out = r.text;
    if out.chars().count() > 60 {
        let cut: String = out.chars().take(60).collect();
        let at = cut.rfind(' ').filter(|i| *i > 30).unwrap_or(cut.len());
        out = format!("{}…", cut[..at].trim_end());
    }
    Some(out)
}

/// Up to three follow-up questions for an answer, from the sources it cites (in citation order), with no model call:
/// a feature asks for its status, a meeting for what was decided, a project for this week's work. Deduplicated,
/// never one already asked in the conversation, and none at all without sources.
pub fn suggestions(citations: &[Value], asked: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let asked: Vec<String> = asked.iter().map(|a| a.trim().to_lowercase()).collect();
    let mut offer = |q: String| {
        let k = q.to_lowercase();
        if out.len() < 3 && !out.iter().any(|o| o.to_lowercase() == k) && !asked.contains(&k) {
            out.push(q);
        }
    };
    for c in citations {
        let title = c["title"].as_str().and_then(safe_title);
        match (c["kind"].as_str().unwrap_or(""), title) {
            ("feature", Some(t)) => offer(format!("What's the status of {t}?")),
            ("meeting", Some(t)) => offer(format!("What was decided in {t}?")),
            _ => {}
        }
        if let Some(p) = c["project"].as_str().and_then(safe_title) {
            offer(format!("What did I do on {p} this week?"));
        }
    }
    out
}

/// A loading bar that shows only when the work behind it takes longer than `after`: `on` is called then, and `off`
/// when the guard is dropped (the work ended, failed or panicked) if `on` was. Nothing is sent for quick work.
pub struct Loading {
    state: Arc<(StdMutex<(bool, bool)>, Condvar)>,
    off: Option<Box<dyn FnOnce() + Send>>,
}

impl Loading {
    pub fn start(
        after: Duration,
        on: impl FnOnce() + Send + 'static,
        off: impl FnOnce() + Send + 'static,
    ) -> Self {
        // (done, shown)
        let state = Arc::new((StdMutex::new((false, false)), Condvar::new()));
        let watch = state.clone();
        std::thread::spawn(move || {
            let (m, cv) = &*watch;
            let g = m.lock().unwrap_or_else(|e| e.into_inner());
            let (mut g, _) = cv
                .wait_timeout_while(g, after, |s| !s.0)
                .unwrap_or_else(|e| e.into_inner());
            if !g.0 {
                // Sent while holding the lock: the `off` of a guard dropped meanwhile comes after it.
                on();
                g.1 = true;
            }
        });
        Self {
            state,
            off: Some(Box::new(off)),
        }
    }
}

impl Drop for Loading {
    fn drop(&mut self) {
        let (m, cv) = &*self.state;
        let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
        g.0 = true;
        cv.notify_all();
        if g.1 {
            if let Some(off) = self.off.take() {
                off();
            }
        }
    }
}

impl Ext {
    /// `ext_view_state` for a view (only on a Katniss with `ext-ui-4`).
    pub(super) fn view_state(&self, session: u64, fields: Value) {
        if !self.ui4 {
            return;
        }
        let mut m = fields;
        m["view_session"] = json!(session);
        let _ = self.panel.send("ext_view_state", m);
    }

    /// The view's loading bar while the returned guard lives, if the work takes longer than `LOADING_AFTER`. Several
    /// at once on one view keep it on until the last ends. `None` without `ext-ui-4`.
    pub(super) fn loading(&self, session: Option<u64>) -> Option<Loading> {
        let session = session.filter(|_| self.ui4)?;
        let (count_on, count_off) = (self.loading.clone(), self.loading.clone());
        let (w_on, w_off) = (self.panel.clone(), self.panel.clone());
        let send = move |w: &Writer, on: bool| {
            let _ = w.send(
                "ext_view_state",
                json!({"view_session": session, "loading": on}),
            );
        };
        Some(Loading::start(
            LOADING_AFTER,
            move || {
                let mut g = count_on.lock().unwrap_or_else(|e| e.into_inner());
                let n = g.entry(session).or_insert(0);
                *n += 1;
                if *n == 1 {
                    send(&w_on, true);
                }
            },
            move || {
                let mut g = count_off.lock().unwrap_or_else(|e| e.into_inner());
                let n = g.entry(session).or_insert(1);
                *n = n.saturating_sub(1);
                if *n == 0 {
                    g.remove(&session);
                    send(&w_off, false);
                }
            },
        ))
    }

    /// `ext_action {row_id: "accessory"}`: the Work log's date picker chose a day (or was cleared: back to the chips).
    pub(super) fn accessory_action(self: &Arc<Self>, view: Option<u64>, id: &str, value: &Value) {
        let Some(session) = view else { return };
        if id != DAY_ACCESSORY {
            return;
        }
        let day = match picked_day(value) {
            Ok(d) => d,
            Err(e) => {
                self.toast(&format!("Can't show that day: {e}"));
                return;
            }
        };
        let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let chip = {
            let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
            g.get_mut(&session)
                .filter(|v| v.view == "worklog")
                .map(|v| {
                    v.day = day.clone();
                    v.gen = gen;
                    v.chip.clone()
                })
        };
        let Some(chip) = chip else {
            return;
        };
        // A picked day: no scope tab is selected and the empty text names the day; cleared: back on the tab that
        // was selected, with its own empty text.
        self.view_state(
            session,
            worklog_day_state(day.as_deref(), &chip, &self.today_key()),
        );
        self.push_view(session, gen, false);
    }

    /// The `timeline` of a day, or `None` (nothing that day, or an `katnissd` without `day_timeline`).
    pub(super) fn day_timeline(&self, day: &str) -> Option<Value> {
        self.dcall("day_timeline", json!({"day": day}))
            .ok()
            .and_then(|v| timeline_block(&v))
    }

    /// A Daybook's preview with the timeline of its day first (as blocks; Katniss draws a block preview as sent).
    pub(super) fn with_timeline(&self, day: &str, p: Value) -> Value {
        if !self.ui4 {
            return p;
        }
        let Some(t) = self.day_timeline(day) else {
            return p;
        };
        let mut d = v5::detail_of(&p);
        if let Some(blocks) = d["blocks"].as_array_mut() {
            blocks.insert(0, t);
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn suggestions_come_from_the_cited_sources_deduplicated_and_never_without_them() {
        let cites = vec![
            json!({"n": 1, "kind": "feature", "title": "PayCo mandates", "project": "ledger"}),
            json!({"n": 2, "kind": "session", "title": "Mandate retry flow", "project": "ledger"}),
            json!({"n": 3, "kind": "meeting", "title": "Weekly sync."}),
            json!({"n": 4, "kind": "pr", "title": "Payments", "project": "katniss"}),
        ];
        assert_eq!(
            suggestions(&cites, &[]),
            [
                "What's the status of PayCo mandates?",
                "What did I do on ledger this week?",
                "What was decided in Weekly sync?",
            ],
            "three at most, the project once, in citation order"
        );
        assert!(
            suggestions(&[], &[]).is_empty(),
            "no sources, no suggestions"
        );
        // A question already asked in the conversation isn't offered again; the next one takes its place.
        assert_eq!(
            suggestions(&cites, &["what's the status of payco mandates?".into()])[0],
            "What did I do on ledger this week?"
        );
        // A session or a commit alone gives only its project.
        assert_eq!(
            suggestions(
                &[json!({"kind": "commit", "title": "x", "project": "katniss"})],
                &[]
            ),
            ["What did I do on katniss this week?"]
        );
        // Same twice: the same list (choosing `suggest:I` finds the same question).
        assert_eq!(suggestions(&cites, &[]), suggestions(&cites, &[]));
    }

    #[test]
    fn a_suggestion_never_carries_a_secret_and_a_long_title_is_cut_at_a_word() {
        let leaky = json!({"kind": "feature", "title": "Rotate ghp_abcdefghijklmnopqrstuvwxyz0123456789 token"});
        assert!(suggestions(&[leaky], &[]).is_empty());
        let long = json!({"kind": "meeting", "title": "Quarterly planning with the payments team about mandates and refunds and more"});
        let s = &suggestions(&[long], &[])[0];
        assert!(
            s.starts_with("What was decided in Quarterly planning"),
            "{s}"
        );
        assert!(s.ends_with("…?") && s.chars().count() < 90, "{s}");
    }

    #[test]
    fn a_days_timeline_has_times_icons_and_what_each_thing_is() {
        let v = json!({"day": "2026-11-24", "items": [
            {"kind": "session", "time": "09:30", "title": "Mandate *retry* flow", "tool": "claude", "project": "ledger"},
            {"kind": "meeting", "time": "11:00", "title": "Weekly sync", "minutes": 32},
            {"kind": "commit", "time": "12:05", "title": "Retry mandates", "project": "ledger"},
            {"kind": "pr", "time": "13:00", "title": "Mandate retries", "number": 7, "event": "opened", "project": "ledger"},
            {"kind": "pr", "time": "18:10", "title": "Mandate retries", "number": 7, "event": "merged", "project": "ledger"}]});
        let t = timeline_block(&v).unwrap();
        assert_eq!(t["type"], "timeline");
        let items = t["items"].as_array().unwrap();
        assert_eq!(
            items[0],
            json!({"time": "09:30", "title": "Mandate \\*retry\\* flow", "meta": "Claude Code · ledger", "icon": "terminal"})
        );
        assert_eq!(items[1]["meta"], "Meeting · 32 min");
        assert_eq!(items[1]["icon"], "mic");
        assert_eq!(items[2]["icon"], "git-commit-horizontal");
        assert_eq!(items[3]["meta"], "PR #7 opened · ledger");
        assert_eq!(items[4]["icon"], "git-merge");
        assert!(timeline_block(&json!({"items": []})).is_none());
        assert!(timeline_block(&json!({})).is_none());
    }

    #[test]
    fn the_day_picker_takes_a_day_or_null_and_refuses_anything_else() {
        assert_eq!(
            picked_day(&json!("2026-11-17")),
            Ok(Some("2026-11-17".into()))
        );
        assert_eq!(picked_day(&Value::Null), Ok(None));
        assert_eq!(picked_day(&json!("")), Ok(None));
        assert!(picked_day(&json!("17 Nov")).is_err());
        assert!(picked_day(&json!(20261117)).is_err());
        assert_eq!(
            worklog_accessory(Some("2026-11-17")),
            json!({"kind": "date", "id": "day", "label": "Pick a day", "value": "2026-11-17", "placeholder": "Pick a day…"})
        );
        assert_eq!(worklog_accessory(None)["value"], Value::Null);
    }

    #[test]
    fn a_picked_day_selects_no_scope_and_names_the_day_in_the_empty_text() {
        let today = "2026-11-26";
        assert_eq!(
            worklog_day_state(Some("2026-11-24"), "today", today),
            json!({"search_accessory": {"kind": "date", "id": "day", "label": "Pick a day", "value": "2026-11-24",
                                        "placeholder": "Pick a day…"},
                   "scope": null,
                   "empty": {"title": "Nothing logged on Tue 24 Nov",
                             "subtitle": "Start the timer on a todo (Ctrl+T in Todos) or log time by hand (Ctrl+L)."}})
        );
        assert_eq!(
            worklog_empty("2026-11-25", today)["title"],
            "Nothing logged yesterday"
        );
        assert_eq!(
            worklog_empty("2026-11-26", today)["title"],
            "Nothing logged today"
        );
        assert_eq!(
            worklog_empty("2026-11-02", today)["title"],
            "Nothing logged on Mon 2 Nov"
        );
        assert_eq!(
            worklog_empty("2025-11-02", today)["title"],
            "Nothing logged on Sun 2 Nov 2025"
        );
        // Back on a scope tab: that tab, the declared empty text, the accessory cleared.
        assert_eq!(
            worklog_day_state(None, "week", today),
            json!({"search_accessory": {"kind": "date", "id": "day", "label": "Pick a day", "value": null,
                                        "placeholder": "Pick a day…"},
                   "scope": "week", "empty": null})
        );
    }

    #[test]
    fn a_scope_tab_chosen_leaves_the_picked_day_and_typing_does_not() {
        // (picked, chip, text, filter, new text)
        let cases = [
            ((true, "today", "", Some("week"), ""), true, "another tab"),
            (
                (true, "today", "", Some("today"), ""),
                true,
                "the same tab again (no tab was selected)",
            ),
            (
                (true, "today", "", Some(""), "inv"),
                false,
                "typing with no tab selected",
            ),
            (
                (true, "today", "", None, "inv"),
                false,
                "typing, no filter at all",
            ),
            (
                (true, "today", "", Some("today"), "inv"),
                false,
                "typing on an older Katniss that resends the tab",
            ),
            (
                (false, "today", "", Some("week"), ""),
                false,
                "no day picked",
            ),
        ];
        for ((picked, chip, text, filter, new_text), want, what) in cases {
            assert_eq!(
                leaves_picked_day(picked, chip, text, filter, new_text),
                want,
                "{what}"
            );
        }
    }

    #[test]
    fn the_loading_bar_shows_only_for_slow_work_and_always_goes_away() {
        let run = |work: Duration| {
            let (on, off) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            let (o1, o2) = (on.clone(), off.clone());
            {
                let _l = Loading::start(
                    Duration::from_millis(40),
                    move || {
                        o1.fetch_add(1, Ordering::SeqCst);
                    },
                    move || {
                        o2.fetch_add(1, Ordering::SeqCst);
                    },
                );
                std::thread::sleep(work);
            }
            // The watcher has ended either way.
            std::thread::sleep(Duration::from_millis(20));
            (on.load(Ordering::SeqCst), off.load(Ordering::SeqCst))
        };
        assert_eq!(
            run(Duration::from_millis(0)),
            (0, 0),
            "quick work sends nothing"
        );
        assert_eq!(
            run(Duration::from_millis(150)),
            (1, 1),
            "slow work: on, then off"
        );
        // A failure (a panic, even) still turns it off.
        let (on, off) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (o1, o2) = (on.clone(), off.clone());
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _l = Loading::start(
                Duration::from_millis(10),
                move || {
                    o1.fetch_add(1, Ordering::SeqCst);
                },
                move || {
                    o2.fetch_add(1, Ordering::SeqCst);
                },
            );
            std::thread::sleep(Duration::from_millis(80));
            panic!("the daemon went away");
        }));
        assert!(r.is_err());
        assert_eq!(
            (on.load(Ordering::SeqCst), off.load(Ordering::SeqCst)),
            (1, 1)
        );
    }
}
