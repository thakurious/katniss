//! The integrations inside the extension (A12): the Jira, Slack and Gmail cards and what to follow in Settings, the
//! mail composer and the list of actions waiting for ↵. Nothing here sends anything by itself: every outside write
//! is a pending action that the person sends with ↵ on its exact text.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Instant;

use super::*;
use crate::trowel_connect as ui;

type Cache = Mutex<HashMap<String, (Instant, Value)>>;

/// Slack's conversation list takes seconds to fetch: it is kept for a minute so typing in the filter stays quick.
fn options_cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(Mutex::default)
}

const OPTIONS_TTL: Duration = Duration::from_secs(60);

impl Ext {
    fn status(&self) -> anyhow::Result<Value> {
        self.dcall("integrations_status", json!({}))
    }

    /// The three cards, filtered by the typed text.
    pub(super) fn integration_cards(&self, text: &str) -> anyhow::Result<Vec<Value>> {
        let needle = text.trim().to_lowercase();
        let s = self.status()?;
        Ok(s["integrations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| {
                needle.is_empty()
                    || ui::name_of(c["integration"].as_str().unwrap_or(""))
                        .to_lowercase()
                        .contains(&needle)
            })
            .map(|c| ui::card_row(c, now_secs()))
            .collect())
    }

    /// What can be followed: Slack's conversations and Gmail's labels, for the integrations that are on.
    pub(super) fn follow_rows(&self, text: &str) -> anyhow::Result<ViewOut> {
        let s = self.status()?;
        let needle = text.trim().to_lowercase();
        let mut rows = Vec::new();
        let mut notes = Vec::new();
        for card in s["integrations"].as_array().into_iter().flatten() {
            let which = card["integration"].as_str().unwrap_or("");
            if which == "jira" || card["enabled"] != json!(true) {
                continue;
            }
            let followed: Vec<String> = card["selected"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| {
                    format!(
                        "{}|{}",
                        x["kind"].as_str().unwrap_or(""),
                        x["ref"].as_str().unwrap_or("")
                    )
                })
                .collect();
            match self.options_of(which) {
                Ok(opts) => {
                    let mut mine: Vec<Value> = opts
                        .iter()
                        .filter(|o| {
                            needle.is_empty()
                                || o["label"]
                                    .as_str()
                                    .unwrap_or("")
                                    .to_lowercase()
                                    .contains(&needle)
                        })
                        .map(|o| ui::pick_row(which, o, &followed))
                        .collect();
                    // What is followed first.
                    mine.sort_by_key(|r| r["icon"] != json!("checkcircle"));
                    rows.extend(mine);
                }
                Err(e) => notes.push(format!("{}: {e}", ui::name_of(which))),
            }
        }
        let status = if rows.is_empty() && notes.is_empty() {
            "Turn Slack or Gmail on under Integrations first; then pick what Almanac may read here"
                .to_string()
        } else if notes.is_empty() {
            format!("{} to pick from · ↵ follows or stops following · only what you follow is ever read", rows.len())
        } else {
            notes.join(" · ")
        };
        Ok((rows, status, None))
    }

    fn options_of(&self, which: &str) -> anyhow::Result<Vec<Value>> {
        {
            let c = options_cache().lock().unwrap_or_else(|e| e.into_inner());
            if let Some((at, v)) = c.get(which).filter(|(at, _)| at.elapsed() < OPTIONS_TTL) {
                let _ = at;
                return Ok(v.as_array().cloned().unwrap_or_default());
            }
        }
        // Its own connection: asking Slack takes seconds and the shared one serves every other view.
        let v = Client::connect(&self.socket).and_then(|mut c| {
            c.call_slow(
                "integration_options",
                json!({"integration": which}),
                Duration::from_secs(60),
            )
        })?;
        let opts = v["options"].clone();
        options_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(which.to_string(), (Instant::now(), opts.clone()));
        Ok(opts.as_array().cloned().unwrap_or_default())
    }

    /// The mail view: write (a new mail, or a reply to recent mail) or the actions waiting to be sent.
    pub(super) fn mail_view_rows(&self, text: &str, chip: &str) -> anyhow::Result<ViewOut> {
        let needle = text.trim().to_lowercase();
        if chip == "waiting" {
            let v = self.dcall("pending_list", json!({}))?;
            let rows: Vec<Value> = v["actions"]
                .as_array()
                .into_iter()
                .flatten()
                // Posts wait in the Posts view, with their own preview.
                .filter(|a| a["integration"] != "social")
                .filter(|a| {
                    needle.is_empty()
                        || a["title"]
                            .as_str()
                            .unwrap_or("")
                            .to_lowercase()
                            .contains(&needle)
                })
                .map(ui::pending_row)
                .collect();
            let n = rows.len();
            return Ok((rows, format!("{n} waiting · ↵ sends exactly what the preview shows · Ctrl+Delete throws it away"), None));
        }
        let list = self.dcall("mail_list", json!({"limit": 30}))?;
        let mut rows = vec![ui::compose_row(true)];
        rows.extend(
            list["mails"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|m| {
                    needle.is_empty()
                        || m["subject"]
                            .as_str()
                            .unwrap_or("")
                            .to_lowercase()
                            .contains(&needle)
                        || m["from"]
                            .as_str()
                            .unwrap_or("")
                            .to_lowercase()
                            .contains(&needle)
                })
                .map(|m| ui::mail_row(m, now_secs())),
        );
        let n = rows.len() - 1;
        Ok((rows, format!("write a mail or pick one of {n} recent mails to answer · you see the whole message before anything is sent"), None))
    }

    /// The preview of a row of the integration views, or `None` when it isn't one.
    pub(super) fn connect_preview(&self, row_id: &str, view: Option<u64>) -> Option<Value> {
        if let Some(which) = row_id.strip_prefix("ig|") {
            return Some(match self.status() {
                Ok(s) => s["integrations"]
                    .as_array()
                    .and_then(|a| a.iter().find(|c| c["integration"] == which))
                    .map_or_else(
                        || json!({"type": "markdown", "markdown": "Unknown integration."}),
                        |c| ui::card_preview(c, now_secs()),
                    ),
                Err(e) => {
                    json!({"type": "markdown", "markdown": format!("Can't read the integrations: {e}")})
                }
            });
        }
        if let Some(rest) = row_id.strip_prefix("ip|") {
            let mut p = rest.splitn(3, '|');
            let (which, kind, reference) = (p.next()?, p.next()?, p.next()?);
            let opts = self.options_of(which).unwrap_or_default();
            let opt = opts
                .iter()
                .find(|o| o["ref"] == reference && o["kind"] == kind)
                .cloned()
                .unwrap_or(json!({"label": reference}));
            let on = self.status().ok().is_some_and(|s| {
                s["integrations"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|c| c["integration"] == which)
                    .any(|c| {
                        c["selected"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .any(|x| x["ref"] == reference && x["kind"] == kind)
                    })
            });
            return Some(ui::pick_preview(which, &opt, on));
        }
        if let Some(id) = row_id.strip_prefix("pa|") {
            let id: i64 = id.parse().ok()?;
            return Some(match self.dcall("pending_list", json!({})) {
                Ok(v) => v["actions"]
                    .as_array()
                    .and_then(|a| a.iter().find(|x| x["action"] == id))
                    .map_or_else(|| json!({"type": "markdown", "markdown": "This one is gone: it was sent or thrown away."}), |a| {
                        let mut p = ui::pending_preview(a);
                        // Protocol v5: a Jira change as a before/after diff, then what ↵ does.
                        if self.v5 {
                            p["blocks"] = json!(ui::pending_blocks(a));
                        }
                        p
                    }),
                Err(e) => json!({"type": "markdown", "markdown": format!("Can't read what is waiting: {e}")}),
            });
        }
        let composing = view.and_then(|n| {
            self.views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&n)
                .and_then(|v| v.composing.clone())
        });
        if let Some(id) = row_id
            .strip_prefix("mc|r|")
            .filter(|id| composing.as_deref() != Some(*id))
        {
            // The mail itself until ↵ asks for the reply form.
            let thread = self
                .dcall("mail_list", json!({"limit": 30}))
                .ok()
                .and_then(|l| {
                    l["mails"]
                        .as_array()?
                        .iter()
                        .find(|m| m["id"] == id)
                        .and_then(|m| m["thread"].as_str().map(str::to_string))
                })
                .and_then(|t| self.dcall("mail_thread", json!({"thread": t})).ok());
            return Some(match thread {
                Some(t) => ui::mail_preview(
                    t["thread"].as_array().map_or(&[][..], |a| a.as_slice()),
                    id,
                    &self.today_key(),
                    self.v5,
                ),
                None => json!({"type": "markdown", "markdown": "This mail isn't stored any more."}),
            });
        }
        if row_id == "mc|new" || row_id.starts_with("mc|r|") {
            let people = self.dcall("mail_list", json!({"limit": 30})).ok();
            let ppl: Vec<Value> = people
                .as_ref()
                .and_then(|v| v["people"].as_array().cloned())
                .unwrap_or_default();
            let reply = row_id.strip_prefix("mc|r|").and_then(|id| {
                people.as_ref()?["mails"]
                    .as_array()?
                    .iter()
                    .find(|m| m["id"] == id)
                    .cloned()
            });
            return Some(ui::compose_form(reply.as_ref(), &ppl));
        }
        None
    }

    /// Re-sends the open views of these kinds.
    pub(super) fn refresh_views_of(self: &Arc<Self>, which: &[&str], chip: Option<&str>) {
        let sessions: Vec<(u64, u64)> = {
            let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
            g.iter_mut()
                .filter(|(_, v)| which.contains(&v.view.as_str()))
                .map(|(n, v)| {
                    let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    v.gen = gen;
                    if let Some(c) = chip.filter(|_| v.view == "mail") {
                        v.chip = c.to_string();
                        v.composing = None;
                    }
                    (*n, gen)
                })
                .collect()
        };
        for (n, gen) in sessions {
            let me = self.clone();
            std::thread::spawn(move || me.push_view(n, gen, false));
        }
    }

    /// Actions on the rows above. Returns false when the row isn't one of them.
    pub(super) fn connect_action(
        self: &Arc<Self>,
        row_id: &str,
        action: &str,
        form: &Value,
        view: Option<u64>,
    ) -> bool {
        if let Some(which) = row_id.strip_prefix("ig|") {
            match action {
                "sync" => match self.dcall("integration_sync", json!({"integration": which})) {
                    Ok(_) => self.toast(&format!("Reading {} now", ui::name_of(which))),
                    Err(e) => self.toast(&format!("Can't: {e}")),
                },
                "connect" | "connect-compose" => {
                    match self.dcall(
                        "gmail_connect",
                        json!({"compose": action == "connect-compose"}),
                    ) {
                        Ok(_) => self.toast("Your browser opens Google's sign-in"),
                        Err(e) => self.toast(&format!("Can't sign in: {e}")),
                    }
                }
                "purge" => match self.dcall("integration_purge", json!({"integration": which})) {
                    Ok(v) => self.toast(&format!(
                        "Forgot {} stored items and what you followed; your todos stay",
                        v["removed"].as_i64().unwrap_or(0)
                    )),
                    Err(e) => self.toast(&format!("Can't: {e}")),
                },
                _ => {}
            }
            self.refresh_views_of(&["settings"], None);
            return true;
        }
        if let Some(rest) = row_id.strip_prefix("ip|") {
            let mut p = rest.splitn(3, '|');
            let (Some(which), Some(kind), Some(reference)) = (p.next(), p.next(), p.next()) else {
                return true;
            };
            if action == "toggle" {
                let opts = self.options_of(which).unwrap_or_default();
                let label = opts
                    .iter()
                    .find(|o| o["ref"] == reference && o["kind"] == kind)
                    .and_then(|o| o["label"].as_str())
                    .unwrap_or(reference)
                    .to_string();
                let on = !self.status().ok().is_some_and(|s| {
                    s["integrations"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|c| c["integration"] == which)
                        .any(|c| {
                            c["selected"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .any(|x| x["ref"] == reference && x["kind"] == kind)
                        })
                });
                match self.dcall("integration_select", json!({"integration": which, "kind": kind, "ref": reference, "label": label, "on": on})) {
                    Ok(_) => self.toast(&if on { format!("Following {label}") } else { format!("Stopped following {label}") }),
                    Err(e) => self.toast(&format!("Can't: {e}")),
                }
                self.refresh_views_of(&["settings"], None);
            }
            return true;
        }
        if let Some(id) = row_id.strip_prefix("pa|") {
            let Ok(id) = id.parse::<i64>() else {
                return true;
            };
            let r = match action {
                "send" => {
                    self.toast("Sending…");
                    let _loading = self.loading(view);
                    // Sending takes the network's time: its own connection keeps the other views moving.
                    Client::connect(&self.socket).and_then(|mut c| {
                        c.call_slow(
                            "pending_confirm",
                            json!({"action": id}),
                            Duration::from_secs(60),
                        )
                    })
                }
                "discard" => self.dcall("pending_discard", json!({"action": id})),
                _ => return true,
            };
            match r {
                Ok(v) if v["error"].is_string() => {
                    self.toast(&format!("Not sent: {}", v["error"].as_str().unwrap_or("")))
                }
                Ok(_) => self.toast(if action == "send" {
                    "Done"
                } else {
                    "Thrown away"
                }),
                Err(e) => self.toast(&format!("Can't: {e}")),
            }
            self.refresh_views_of(&["mail", "inbox", "settings"], None);
            return true;
        }
        if let Some(id) = row_id.strip_prefix("mc|r|") {
            match action {
                "reply" => {
                    // The reply form takes the mail's place in the preview of this view.
                    let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let session = view.filter(|n| {
                        let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
                        g.get_mut(n).is_some_and(|v| {
                            v.composing = Some(id.to_string());
                            v.gen = gen;
                            true
                        })
                    });
                    if let Some(n) = session {
                        self.push_view(n, gen, false);
                    }
                    return true;
                }
                "open-gmail" => {
                    let url = self
                        .dcall("mail_list", json!({"limit": 30}))
                        .ok()
                        .and_then(|l| {
                            l["mails"]
                                .as_array()?
                                .iter()
                                .find(|m| m["id"] == id)
                                .and_then(|m| {
                                    m["url"]
                                        .as_str()
                                        .filter(|u| !u.is_empty())
                                        .map(str::to_string)
                                })
                        });
                    match url {
                        Some(u) => self.open_url(&u),
                        None => self.toast("No Gmail link for this mail"),
                    }
                    return true;
                }
                _ => {}
            }
        }
        if row_id == "mc|new" || row_id.starts_with("mc|r|") {
            if action == "compose-preview" {
                let get = |k: &str| Self::form_value(form, k).unwrap_or_default();
                // The body keeps its line breaks and its spaces.
                let body = form["body"].as_str().unwrap_or("").to_string();
                match self.dcall(
                    "mail_compose",
                    json!({"to": get("to"), "cc": get("cc"), "subject": get("subject"), "body": body,
                           "reply_to": row_id.strip_prefix("mc|r|").unwrap_or(""), "mode": get("mode")}),
                ) {
                    Ok(_) => {
                        self.toast("Here is exactly what will go out: ↵ sends it");
                        self.refresh_views_of(&["mail", "inbox"], Some("waiting"));
                    }
                    Err(e) => self.toast(&format!("Not ready: {e}")),
                }
            }
            return true;
        }
        false
    }
}

// ---- Jira tasks -------------------------------------------------------------------------------------------------

use crate::trowel_jira as jira_ui;

/// What Jira offers an issue's forms (`jira_options`: the statuses it can move to, the priorities), by issue key. Asking
/// is two live Jira calls (seconds), so a form never waits for it: it is drawn at once from what is kept here or from
/// the stored issue, and redrawn when Jira has answered.
fn jira_options_cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(Mutex::default)
}

/// The keys being asked about right now (one question per key at a time).
fn jira_options_asking() -> &'static Mutex<std::collections::HashSet<String>> {
    static C: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    C.get_or_init(Mutex::default)
}

const JIRA_OPTIONS_TTL: Duration = Duration::from_secs(300);

impl Ext {
    /// What Jira offered for `key` within the last few minutes, if anything; else the priorities of any issue (they
    /// are the same for every issue).
    fn jira_options_kept(&self, key: &str) -> (Option<Value>, Option<Value>) {
        let c = jira_options_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let fresh = |v: &&(Instant, Value)| v.0.elapsed() < JIRA_OPTIONS_TTL;
        let mine = c.get(key).filter(fresh).map(|(_, v)| v.clone());
        let priorities = c
            .values()
            .filter(fresh)
            .find(|(_, v)| v["priorities"].as_array().is_some_and(|a| !a.is_empty()))
            .map(|(_, v)| v["priorities"].clone());
        (mine, priorities)
    }

    /// Asks Jira (on its own connection, off the view's thread) what `key`'s forms may offer, keeps it, and re-sends
    /// the Todos and Jira views so Trowel asks for the open form again.
    fn ask_jira_options(self: &Arc<Self>, key: &str) {
        if !jira_options_asking()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_string())
        {
            return;
        }
        let (me, key) = (self.clone(), key.to_string());
        std::thread::spawn(move || {
            // Jira takes seconds: the Todos and Jira views show their loading bar until it has answered (or failed).
            let sessions: Vec<u64> = me
                .views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .filter(|(_, v)| matches!(v.view.as_str(), "todos" | "jira"))
                .map(|(n, _)| *n)
                .collect();
            let loading: Vec<_> = sessions.iter().map(|n| me.loading(Some(*n))).collect();
            let r = Client::connect(&me.socket).and_then(|mut c| {
                c.call_slow("jira_options", json!({"key": key}), Duration::from_secs(30))
            });
            drop(loading);
            jira_options_asking()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&key);
            if let Ok(v) = r {
                jira_options_cache()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(key.clone(), (Instant::now(), v));
                let open = me
                    .views
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .values()
                    .any(|v| {
                        v.setting
                            .as_deref()
                            .is_some_and(|s| s.starts_with("jira|") || s.starts_with("jirm|"))
                    });
                if open {
                    me.refresh_views_of(&["todos", "jira"], None);
                }
            }
        });
    }

    fn forget_jira_options(key: &str) {
        jira_options_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
    }
    /// The Jira sprint view: your tasks in the active sprints, a section per sprint, filtered by the chip and the typed words.
    pub(super) fn jira_view_rows(&self, text: &str, chip: &str) -> anyhow::Result<ViewOut> {
        let needle = text.trim().to_lowercase();
        if chip == "waiting" {
            let v = self.dcall("pending_list", json!({}))?;
            let rows: Vec<Value> = v["actions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|a| a["integration"] == "jira")
                .filter(|a| {
                    needle.is_empty()
                        || a["title"]
                            .as_str()
                            .unwrap_or("")
                            .to_lowercase()
                            .contains(&needle)
                })
                .map(ui::pending_row)
                .collect();
            let n = rows.len();
            return Ok((rows, format!("{n} waiting · \u{21b5} sends exactly what the preview shows · Ctrl+Delete throws it away"), None));
        }
        let issues = self.dcall("jira_issues", json!({"limit": 200}))?;
        let todos = self.dcall("todo_list", json!({"status": "all", "limit": 500}))?;
        let today = self.today().format("%Y-%m-%d").to_string();
        let mut rows = Vec::new();
        for i in issues["issues"].as_array().into_iter().flatten() {
            let key = i["key"].as_str().unwrap_or("");
            let category = i["status_category"].as_str().unwrap_or("");
            let wanted = match chip {
                "todo" => category == "new",
                "doing" => category == "indeterminate",
                "done" => category == "done",
                _ => true,
            };
            let hay = format!(
                "{key} {} {} {} {} {} {}",
                i["summary"].as_str().unwrap_or(""),
                i["status"].as_str().unwrap_or(""),
                i["sprint"]["name"].as_str().unwrap_or(""),
                i["priority"].as_str().unwrap_or(""),
                i["type"].as_str().unwrap_or(""),
                i["labels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" ")
            )
            .to_lowercase();
            if !wanted || !(needle.is_empty() || needle.split_whitespace().all(|w| hay.contains(w)))
            {
                continue;
            }
            let Some(t) = todos["todos"]
                .as_array()
                .and_then(|a| a.iter().find(|t| t["jira"] == key))
            else {
                continue;
            };
            let group = i["sprint"]["name"]
                .as_str()
                .map_or("Not in a sprint".to_string(), |n| {
                    jira_ui::sprint_heading(
                        n,
                        i["sprint"]["start"].as_str(),
                        i["sprint"]["end"].as_str(),
                    )
                });
            let row = jira_ui::issue_row(i, t, &today, &group, now_secs());
            rows.push(row);
        }
        let n = rows.len();
        Ok((
            rows,
            format!("{n} tasks in your active sprints · Ctrl+K lists what a task can do"),
            None,
        ))
    }

    fn jira_key_of(&self, todo: i64) -> Option<String> {
        self.dcall("todo_get", json!({"todo": todo}))
            .ok()
            .and_then(|v| v["todo"]["jira"].as_str().map(str::to_string))
    }

    /// The form that is open on a Jira todo's preview (edit, move or comment), if any.
    pub(super) fn jira_form_preview(
        self: &Arc<Self>,
        todo: i64,
        view: Option<u64>,
    ) -> Option<Value> {
        let mode = view.and_then(|n| {
            self.views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&n)
                .and_then(|v| v.setting.clone())
        })?;
        let (kind, id) = mode.split_once('|')?;
        if id.parse::<i64>().ok()? != todo || !["jira", "jirm", "jirc"].contains(&kind) {
            return None;
        }
        let key = self.jira_key_of(todo)?;
        let md = |m: String| json!({"type": "markdown", "markdown": m});
        Some(match kind {
            "jirc" => jira_ui::comment_form(&key),
            k => match self.dcall("jira_issue", json!({"key": key})) {
                Ok(issue) => {
                    // The stored issue at once; what Jira allows from its status when Jira has said (it is asked now
                    // if it wasn't lately, and the form is drawn again then).
                    let (kept, priorities) = self.jira_options_kept(&key);
                    let opts = kept.clone().unwrap_or_else(|| {
                        self.ask_jira_options(&key);
                        json!({"priorities": priorities.unwrap_or(json!([]))})
                    });
                    let mut form = if k == "jira" {
                        jira_ui::edit_form(&issue, &opts)
                    } else {
                        jira_ui::move_form(&issue, &opts)
                    };
                    if kept.is_none() {
                        form["note"] = json!("Asking Jira which statuses it allows from here…");
                        form["description"] = form["note"].clone();
                    }
                    form
                }
                Err(e) => md(format!("Can't read {key}: {e}")),
            },
        })
    }

    fn set_jira_form(self: &Arc<Self>, view: Option<u64>, mode: Option<String>) {
        {
            let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
            for (n, v) in g.iter_mut() {
                if view.is_none_or(|only| only == *n) && matches!(v.view.as_str(), "todos" | "jira")
                {
                    v.setting = mode.clone();
                }
            }
        }
        self.refresh_views_of(&["todos", "jira"], None);
    }

    /// The actions only Jira tasks have. `false` when this isn't one of them.
    pub(super) fn jira_action(
        self: &Arc<Self>,
        row_id: &str,
        action: &str,
        view: Option<u64>,
        form: &Value,
    ) -> bool {
        let Some(todo) = row_id
            .strip_prefix("t|")
            .and_then(|i| i.parse::<i64>().ok())
        else {
            return false;
        };
        let Some(key) = self.jira_key_of(todo) else {
            return false;
        };
        match action {
            "jira-edit" | "jira-move" => {
                // Jira is asked now, while Trowel draws the form from the stored issue.
                if self.jira_options_kept(&key).0.is_none() {
                    self.ask_jira_options(&key);
                }
                let kind = if action == "jira-edit" {
                    "jira"
                } else {
                    "jirm"
                };
                self.set_jira_form(view, Some(format!("{kind}|{todo}")));
            }
            "jira-comment" => self.set_jira_form(view, Some(format!("jirc|{todo}"))),
            "jira-open" => {
                if let Ok(v) = self.dcall("jira_issue", json!({"key": key})) {
                    if let Some(u) = v["issue"]["url"].as_str() {
                        self.open_url(u);
                    }
                }
            }
            "jira-save" => {
                let issue = match self.dcall("jira_issue", json!({"key": key})) {
                    Ok(i) => i,
                    Err(e) => {
                        self.toast(&format!("Can't read {key}: {e}"));
                        return true;
                    }
                };
                let (changes, status) = jira_ui::changes_from(&issue, form);
                if changes.is_empty() && status.is_none() {
                    self.toast("Nothing changed");
                    return true;
                }
                let mut said = Vec::new();
                if !changes.is_empty() {
                    let mut p = changes;
                    p.insert("key".into(), json!(key));
                    match self.dcall("jira_issue_edit", Value::Object(p)) {
                        Ok(_) => said.push("the changes"),
                        Err(e) => {
                            self.toast(&format!("Not ready: {e}"));
                            return true;
                        }
                    }
                }
                if let Some(to) = status {
                    Self::forget_jira_options(&key);
                    match self.dcall("jira_move", json!({"key": key, "to": to})) {
                        Ok(_) => said.push("the move"),
                        Err(e) => {
                            self.toast(&format!("Not ready: {e}"));
                            return true;
                        }
                    }
                }
                self.toast(&format!(
                    "{} for {key} wait for your \u{21b5}: see Waiting to send",
                    said.join(" and ")
                ));
                self.set_jira_form(None, None);
            }
            "jira-move-save" => {
                let Some(to) = Self::form_value(form, "to").filter(|t| !t.is_empty()) else {
                    self.toast("Choose a status");
                    return true;
                };
                Self::forget_jira_options(&key);
                match self.dcall("jira_move", json!({"key": key, "to": to})) {
                    Ok(_) => {
                        self.toast(&format!(
                            "Moving {key} to {to} waits for your \u{21b5}: see Waiting to send"
                        ));
                        self.set_jira_form(None, None);
                    }
                    Err(e) => self.toast(&format!("Not ready: {e}")),
                }
            }
            "jira-comment-save" => {
                let text = form["text"].as_str().unwrap_or("").to_string();
                match self.dcall("jira_comment", json!({"key": key, "text": text})) {
                    Ok(_) => {
                        self.toast(&format!(
                            "The comment on {key} waits for your \u{21b5}: see Waiting to send"
                        ));
                        self.set_jira_form(None, None);
                    }
                    Err(e) => self.toast(&format!("Not ready: {e}")),
                }
            }
            _ => return false,
        }
        true
    }
}
