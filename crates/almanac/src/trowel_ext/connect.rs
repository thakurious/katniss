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
    pub(super) fn connect_preview(&self, row_id: &str) -> Option<Value> {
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
                    .map_or_else(|| json!({"type": "markdown", "markdown": "This one is gone: it was sent or thrown away."}), ui::pending_preview),
                Err(e) => json!({"type": "markdown", "markdown": format!("Can't read what is waiting: {e}")}),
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
    fn refresh_views_of(self: &Arc<Self>, which: &[&str], chip: Option<&str>) {
        let sessions: Vec<(u64, u64)> = {
            let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
            g.iter_mut()
                .filter(|(_, v)| which.contains(&v.view.as_str()))
                .map(|(n, v)| {
                    let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    v.gen = gen;
                    if let Some(c) = chip.filter(|_| v.view == "mail") {
                        v.chip = c.to_string();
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
        if row_id == "mc|new" || row_id.starts_with("mc|r|") {
            if action == "compose-preview" {
                let get = |k: &str| Self::form_value(form, k).unwrap_or_default();
                // The body keeps its line breaks and its spaces.
                let body = form["body"].as_str().unwrap_or("").to_string();
                match self.dcall(
                    "mail_compose",
                    json!({"to": get("to"), "cc": get("cc"), "subject": get("subject"), "body": body,
                           "reply_to": get("reply_to"), "mode": get("mode")}),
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
