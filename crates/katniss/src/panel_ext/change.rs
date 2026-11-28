//! **Change with AI** in Katniss (design system: Katniss views › Change with AI). `Shift ↵` on an item pushes the
//! `change` view (`detail` layout) for `{kind, id}`; its search field is the request box. ↵ with text proposes (one
//! `act_plan` call, drawn as a turn: the request, Thinking, the reply, the changes as a `diff`); ↵ on an empty field
//! makes the latest proposal (`act_apply`), Ctrl R proposes the last request again, Ctrl Delete throws it away.
//! Nothing here knows what a todo is: a new kind of item needs only its daemon adapter and the `Shift ↵` on its rows.

use super::*;
use crate::panel_blocks as b;

#[derive(Clone, Debug)]
enum State {
    Running {
        stream: String,
    },
    Proposed {
        plan: Option<u64>,
        reply: String,
        changes: Vec<Value>,
        refused: Vec<String>,
        status: String,
    },
    Failed(String),
    Made {
        changes: Vec<Value>,
        made: Vec<String>,
        sent: usize,
        failed: Vec<String>,
    },
    Discarded {
        changes: Vec<Value>,
    },
}

#[derive(Clone, Debug)]
struct Turn {
    request: String,
    state: State,
}

#[derive(Clone, Debug, Default)]
struct Conv {
    kind: String,
    id: String,
    /// The daemon's `act_info` (what it can do and reads), read once.
    info: Option<Value>,
    /// Why the item can't be shown (it is gone).
    gone: Option<String>,
    /// The title as the item's own row and detail show it (a todo's words without its Jira key prefix).
    title: Option<String>,
    /// Tags under the title (the Jira key, the project), from the item itself.
    tags: Vec<Value>,
    turns: Vec<Turn>,
}

fn convs() -> &'static Mutex<HashMap<u64, Conv>> {
    static C: std::sync::OnceLock<Mutex<HashMap<u64, Conv>>> = std::sync::OnceLock::new();
    C.get_or_init(Mutex::default)
}

/// The view closed.
pub fn forget(session: u64) {
    convs()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&session);
}

/// The row action that opens it (`Shift ↵`, the selection's tertiary action, the same key on every view).
pub fn row_action(kind: &str, id: &str) -> Value {
    json!({"id": "ai", "label": "Change with AI…", "keys": "shift+enter", "icon": "sparkles",
           "push": {"view_id": "change", "params": {"kind": kind, "id": id}}})
}

/// The item's kind in sentences ("This todo changed since"). Every kind so far reads as its own name.
fn noun(kind: &str) -> &str {
    kind
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn diff(changes: &[Value]) -> Value {
    let rows: Vec<Value> = changes
        .iter()
        .map(|c| {
            let mut r = json!({"label": c["label"], "new": c["new"]});
            if let Some(o) = c["old"].as_str() {
                r["old"] = json!(o);
            }
            r
        })
        .collect();
    json!({"type": "diff", "rows": rows})
}

fn outside(changes: &[Value]) -> usize {
    changes.iter().filter(|c| c["outside"] == true).count()
}

/// "↵ makes these 3 changes · 2 are sent to Jira · Ctrl Delete throws them away".
fn hint(changes: &[Value]) -> String {
    let n = changes.len();
    let mut parts = vec![if n == 1 {
        "↵ makes this change".to_string()
    } else {
        format!("↵ makes these {n} changes")
    }];
    match outside(changes) {
        0 => {}
        1 if n == 1 => parts.push("it is sent to Jira".into()),
        1 => parts.push("1 is sent to Jira".into()),
        k => parts.push(format!("{k} are sent to Jira")),
    }
    parts.push(
        if n == 1 {
            "Ctrl Delete throws it away"
        } else {
            "Ctrl Delete throws them away"
        }
        .into(),
    );
    parts.join(" · ")
}

/// The proposal ↵ makes: the last turn's, when it has changes.
fn live(c: &Conv) -> Option<(u64, usize)> {
    match c.turns.last().map(|t| &t.state) {
        Some(State::Proposed {
            plan: Some(p),
            changes,
            ..
        }) if !changes.is_empty() => Some((*p, changes.len())),
        _ => None,
    }
}

/// The blocks before the first request: what it does, can change and reads, and any warning.
fn intro(info: &Value) -> Vec<Value> {
    let mut out = vec![b::callout(
        "info",
        None,
        "Say what should change. Claude proposes it here, and nothing changes until you press ↵. One request is one call on your Claude subscription.",
    )];
    let list = |k: &str| -> Vec<String> {
        info[k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(b::escape_md)
            .collect()
    };
    out.push(b::heading_block(3, "It can"));
    out.push(b::list(&list("can"), false));
    out.push(b::heading_block(3, "It reads"));
    out.push(b::list(&list("reads"), false));
    for n in list("notes") {
        out.push(b::callout("warning", None, &n));
    }
    if info["ready"] == false {
        out.push(b::callout(
            "warning",
            None,
            "The model is off: turn on Background understanding in Agents and integrations first.",
        ));
    }
    out
}

/// The conversation as blocks; the turn being proposed is a stream (Thinking) after them. Returns the preview and the
/// status line.
fn render(c: &Conv, text: &str) -> (Value, String, Vec<Value>) {
    let mut blocks: Vec<Value> = Vec::new();
    let title = c
        .title
        .clone()
        .or_else(|| {
            c.info
                .as_ref()
                .and_then(|i| i["title"].as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "Change with AI".to_string());
    if let Some(g) = &c.gone {
        blocks.push(b::callout(
            "neutral",
            Some(&format!("This {} is gone", noun(&c.kind))),
            g,
        ));
        let p = json!({"type": "markdown", "title": title, "markdown": b::plain(&blocks), "blocks": blocks});
        return (p, String::new(), Vec::new());
    }
    if c.turns.is_empty() {
        if let Some(i) = &c.info {
            blocks.extend(intro(i));
        }
    }
    let last = c.turns.len().saturating_sub(1);
    let mut status = String::new();
    for (n, t) in c.turns.iter().enumerate() {
        if let (true, State::Running { stream }) = (n == last, &t.state) {
            let mut p = json!({"type": "text", "stream_id": stream, "initial": "", "question": t.request,
                               "blocks_before": blocks, "title": title});
            if !c.tags.is_empty() {
                p["tags"] = json!(c.tags);
            }
            return (p, "Proposing…".into(), actions(c, text));
        }
        blocks.push(b::turn(&t.request));
        match &t.state {
            State::Running { .. } => {}
            State::Proposed {
                reply,
                changes,
                refused,
                status: st,
                ..
            } => {
                if changes.is_empty() {
                    let why = if reply.is_empty() {
                        "Nothing to change."
                    } else {
                        reply
                    };
                    blocks.push(b::callout("neutral", None, &b::escape_md(why)));
                } else {
                    if !reply.is_empty() {
                        blocks.push(b::paragraph(&b::escape_md(reply)));
                    }
                    blocks.push(diff(changes));
                }
                if !refused.is_empty() {
                    let items: Vec<String> = refused.iter().map(|r| b::escape_md(r)).collect();
                    blocks.push(b::callout(
                        "warning",
                        Some("Not proposed"),
                        &items.join(" · "),
                    ));
                }
                if n == last {
                    if !changes.is_empty() {
                        blocks.push(b::paragraph(&hint(changes)));
                    }
                    status = st.clone();
                } else if !changes.is_empty() {
                    blocks.push(b::paragraph("Replaced by the next request"));
                }
            }
            State::Failed(e) => {
                blocks.push(b::callout(
                    "danger",
                    None,
                    &format!(
                        "Couldn't propose: {}. Ctrl R proposes again.",
                        b::escape_md(e)
                    ),
                ));
                if n == last {
                    status = format!("Couldn't propose: {e}");
                }
            }
            State::Made {
                changes,
                made,
                sent,
                failed,
            } => {
                // The diff already says what changed: one line says it was made (the detail says each thing once).
                blocks.push(diff(changes));
                let mut line = if failed.is_empty() {
                    "Made".to_string()
                } else {
                    format!("Made {}", plural(made.len(), "change", "changes"))
                };
                if *sent > 0 {
                    line.push_str(&format!(" · {sent} sent to Jira"));
                }
                blocks.push(b::paragraph(&line));
                for f in failed {
                    blocks.push(b::callout(
                        "danger",
                        None,
                        &format!(
                            "Not sent to Jira: {}. It waits in Jira › Waiting to send.",
                            b::escape_md(f)
                        ),
                    ));
                }
                if n == last {
                    status = format!("Made {}", plural(made.len(), "change", "changes"));
                }
            }
            State::Discarded { changes } => {
                blocks.push(diff(changes));
                blocks.push(b::paragraph("Thrown away: nothing was changed"));
            }
        }
    }
    let mut p = json!({"type": "markdown", "title": title, "markdown": b::plain(&blocks), "blocks": blocks});
    if !c.tags.is_empty() {
        p["tags"] = json!(c.tags);
    }
    (p, status, actions(c, text))
}

/// The view's actions: ↵ proposes while the field has text and makes the proposal when it is empty (the action bar
/// says which).
fn actions(c: &Conv, text: &str) -> Vec<Value> {
    let mut a = Vec::new();
    match (text.trim().is_empty(), live(c)) {
        (true, Some((_, n))) => a.push(json!({"id": "apply", "keys": "enter", "icon": "check",
            "label": if n == 1 { "Make this change".to_string() } else { format!("Make these {n} changes") }})),
        _ => a.push(json!({"id": "propose", "label": "Propose", "keys": "enter", "icon": "sparkles"})),
    }
    if !c.turns.is_empty() {
        a.push(json!({"id": "again", "label": "Propose again", "keys": "ctrl+r"}));
    }
    if live(c).is_some() {
        a.push(json!({"id": "copy", "label": "Copy the changes as text"}));
        a.push(json!({"id": "discard", "label": "Throw the changes away", "keys": "ctrl+delete", "style": "destructive"}));
    }
    a
}

/// `Time · Today: + 1 h 30 min`, one line per change.
fn as_text(changes: &[Value]) -> String {
    changes
        .iter()
        .map(|c| match c["old"].as_str() {
            Some(o) => format!(
                "{}: {o} → {}",
                c["label"].as_str().unwrap_or(""),
                c["new"].as_str().unwrap_or("")
            ),
            None => format!(
                "{}: {}",
                c["label"].as_str().unwrap_or(""),
                c["new"].as_str().unwrap_or("")
            ),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// "3 changes in 4.1 s · claude sonnet".
fn proposed_status(v: &Value) -> String {
    let n = v["changes"].as_array().map_or(0, Vec::len);
    let mut s = if n == 0 {
        "Nothing to change".to_string()
    } else {
        plural(n, "change", "changes")
    };
    if let Some(ms) = v["elapsed_ms"].as_u64() {
        s.push_str(&format!(" in {:.1} s", ms as f64 / 1000.0));
    }
    let who = [v["provider"].as_str(), v["model"].as_str()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    if !who.is_empty() {
        s.push_str(&format!(" · {who}"));
    }
    s
}

/// A daemon error in words: without the code the client puts after it ("… (bad_request)").
fn reason(e: &anyhow::Error) -> String {
    let m = e.to_string();
    match m.rsplit_once(" (") {
        Some((words, code))
            if code.strip_suffix(')').is_some_and(|c| {
                !c.is_empty() && c.chars().all(|x| x.is_ascii_lowercase() || x == '_')
            }) =>
        {
            words.to_string()
        }
        _ => m,
    }
}

impl Ext {
    /// A call on its own connection: a proposal takes seconds and must not hold the shared one other views use.
    fn act_call(&self, op: &str, params: Value) -> anyhow::Result<Value> {
        Client::connect(&self.socket)?.call(op, params)
    }

    fn conv(&self, session: u64) -> Option<Conv> {
        convs()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .cloned()
    }

    fn with_conv(&self, session: u64, f: impl FnOnce(&mut Conv)) {
        if let Some(c) = convs()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&session)
        {
            f(c);
        }
    }

    fn field_text(&self, session: u64) -> String {
        self.views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .map(|v| v.text.clone())
            .unwrap_or_default()
    }

    /// Draws the view (`clear`: empty the field, a request was just taken).
    fn change_draw(&self, session: u64, clear: bool) {
        let Some(c) = self.conv(session) else { return };
        if clear {
            // Katniss empties its field without sending the empty query back: what ↵ does next is decided from this.
            if let Some(v) = self
                .views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(&session)
            {
                v.text.clear();
            }
        }
        let text = if clear {
            String::new()
        } else {
            self.field_text(session)
        };
        let (preview, status, actions) = render(&c, &text);
        let running = match c.turns.last().map(|t| &t.state) {
            Some(State::Running { stream }) => Some(stream.clone()),
            _ => None,
        };
        self.send_detail(session, preview, actions, &status, clear);
        if let Some(stream) = running {
            let reading = c
                .info
                .as_ref()
                .and_then(|i| i["reading"].as_str())
                .unwrap_or("Reading the item")
                .to_string();
            let _ = self
                .panel
                .send("ext_text", json!({"stream_id": stream, "status": reading}));
        }
    }

    /// `ext_view_open` / `ext_view_query` of the view: the first time, what the item allows (no model call).
    pub(super) fn change_view(self: &Arc<Self>, session: u64, params: &Value) {
        let kind = params["kind"].as_str().unwrap_or("todo").to_string();
        let id = match &params["id"] {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        let fresh = {
            let mut g = convs().lock().unwrap_or_else(|e| e.into_inner());
            let fresh = !g.contains_key(&session);
            if fresh {
                g.insert(
                    session,
                    Conv {
                        kind: kind.clone(),
                        id: id.clone(),
                        ..Conv::default()
                    },
                );
            }
            fresh
        };
        if fresh {
            let _loading = self.loading(Some(session));
            match self.dcall("act_info", json!({"kind": kind, "item": id})) {
                Ok(info) => {
                    let (title, tags) = self.change_head(&kind, &id);
                    self.with_conv(session, |c| {
                        c.info = Some(info);
                        c.title = title;
                        c.tags = tags;
                    });
                }
                Err(e) => {
                    let why = reason(&e);
                    self.with_conv(session, |c| {
                        c.gone = Some(if why.contains("gone") || why.contains("no todo") {
                            "It was finished elsewhere, merged or forgotten.".to_string()
                        } else {
                            why
                        });
                    });
                }
            }
        }
        self.change_draw(session, false);
    }

    /// The head the item's own detail has: a todo's title as its row shows it (the Jira key is a tag, never part of the
    /// title), then the Jira key and project as tags.
    fn change_head(&self, kind: &str, id: &str) -> (Option<String>, Vec<Value>) {
        if kind != "todo" {
            return (None, Vec::new());
        }
        let Ok(v) = self.dcall("todo_get", json!({"todo": id.parse::<i64>().unwrap_or(0)})) else {
            return (None, Vec::new());
        };
        (
            Some(crate::panel_todos::title_of(&v["todo"])),
            todo_tags(&v["todo"]),
        )
    }
}

/// A todo's tags under the title: its Jira key, then its project.
fn todo_tags(t: &Value) -> Vec<Value> {
    let mut tags = Vec::new();
    if let Some(k) = t["jira"].as_str() {
        tags.push(json!({"text": k, "tone": "blue"}));
    }
    if let Some(p) = t["project"].as_str().filter(|p| !p.is_empty()) {
        tags.push(json!({"text": p, "tone": "muted"}));
    }
    tags
}

impl Ext {
    pub(super) fn change_action(self: &Arc<Self>, session: u64, action: &str, query: &str) {
        let Some(c) = self.conv(session) else { return };
        if c.gone.is_some() {
            return;
        }
        // ↵ is decided by the field, not by the label Katniss had: text in the field always proposes, so a request
        // typed fast never makes the proposal before it.
        let action = match (action, query.trim().is_empty()) {
            ("apply" | "propose", false) => "propose",
            ("propose", true) if live(&c).is_some() => "propose-empty",
            (a, _) => a,
        };
        match action {
            "propose" => self.change_propose(session, query.trim().to_string()),
            "propose-empty" => self
                .toast("Type what should change, then press ↵ (an empty field makes the proposal)"),
            "again" => match c.turns.last() {
                Some(t) if !matches!(t.state, State::Running { .. }) => {
                    self.change_propose(session, t.request.clone())
                }
                Some(_) => self.toast("Still proposing"),
                None => self.toast("Type what should change, then press ↵"),
            },
            "apply" => self.change_apply(session, &c),
            "discard" => {
                let Some((plan, _)) = live(&c) else {
                    self.toast("Nothing waits to be made");
                    return;
                };
                let _ = self.act_call("act_discard", json!({"plan": plan}));
                self.with_conv(session, |c| {
                    if let Some(t) = c.turns.last_mut() {
                        if let State::Proposed { changes, .. } = &t.state {
                            t.state = State::Discarded {
                                changes: changes.clone(),
                            };
                        }
                    }
                });
                self.toast("Changes thrown away");
                self.change_draw(session, false);
            }
            "copy" => match c.turns.last().map(|t| &t.state) {
                Some(State::Proposed { changes, .. })
                    if !changes.is_empty() && self.copy(&as_text(changes)) =>
                {
                    self.toast("Changes copied");
                }
                _ => self.toast("Nothing to copy yet"),
            },
            _ => {}
        }
    }

    fn change_propose(self: &Arc<Self>, session: u64, request: String) {
        if request.is_empty() {
            self.toast("Type what should change, then press ↵");
            return;
        }
        let Some(c) = self.conv(session) else { return };
        if matches!(
            c.turns.last().map(|t| &t.state),
            Some(State::Running { .. })
        ) {
            self.toast("Still proposing: wait for it, then refine");
            return;
        }
        // The earlier requests of this conversation, so a new one can refine them.
        let history: Vec<Value> = c
            .turns
            .iter()
            .filter_map(|t| match &t.state {
                State::Proposed { reply, .. } => {
                    Some(json!({"request": t.request, "reply": reply}))
                }
                _ => None,
            })
            .collect();
        let stream = format!("change-{session}-{}", c.turns.len());
        self.with_conv(session, |c| {
            c.turns.push(Turn {
                request: request.clone(),
                state: State::Running { stream },
            });
        });
        self.change_draw(session, true);
        let me = self.clone();
        std::thread::spawn(move || {
            let r = me.act_call(
                "act_plan",
                json!({"kind": c.kind, "item": c.id, "request": request, "history": history}),
            );
            let state = match r {
                Ok(v) => State::Proposed {
                    plan: v["plan"].as_u64(),
                    reply: v["reply"].as_str().unwrap_or("").to_string(),
                    changes: v["changes"].as_array().cloned().unwrap_or_default(),
                    refused: v["refused"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                    status: proposed_status(&v),
                },
                Err(e) => State::Failed(reason(&e)),
            };
            me.with_conv(session, |c| {
                if let Some(t) = c.turns.last_mut() {
                    t.state = state;
                }
            });
            me.change_draw(session, false);
        });
    }

    fn change_apply(self: &Arc<Self>, session: u64, c: &Conv) {
        let Some((plan, n)) = live(c) else {
            self.toast("Type what should change, then press ↵");
            return;
        };
        let toast_id = format!("change-{session}");
        self.toast_with(
            &toast_id,
            "progress",
            &if n == 1 {
                "Making 1 change…".to_string()
            } else {
                format!("Making {n} changes…")
            },
            None,
            120_000,
        );
        match self.act_call(
            "act_apply",
            json!({"plan": plan, "kind": c.kind, "item": c.id}),
        ) {
            Ok(v) => {
                let strings = |k: &str| -> Vec<String> {
                    v[k].as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                };
                let (made, failed) = (strings("made"), strings("failed"));
                let sent = v["sent"].as_u64().unwrap_or(0) as usize;
                let mut text = format!("{} made", plural(made.len(), "change", "changes"));
                if sent > 0 {
                    text.push_str(&format!(" · {sent} sent to Jira"));
                }
                if failed.is_empty() {
                    self.toast_with(&toast_id, "success", &text, None, 5000);
                } else {
                    text.push_str(&format!(" · {} not sent", failed.len()));
                    self.toast_with(&toast_id, "failure", &text, None, 8000);
                }
                self.with_conv(session, |c| {
                    if let Some(t) = c.turns.last_mut() {
                        if let State::Proposed { changes, .. } = &t.state {
                            t.state = State::Made {
                                changes: changes.clone(),
                                made,
                                sent,
                                failed,
                            };
                        }
                    }
                });
                self.change_draw(session, false);
                self.refresh_todo_views(None);
            }
            Err(e) => {
                let why = reason(&e);
                let text = if why.contains("changed since") {
                    format!(
                        "This {} changed since · Ctrl R proposes again",
                        noun(&c.kind)
                    )
                } else {
                    format!("Nothing was made: {why}")
                };
                self.toast_with(&toast_id, "failure", &text, None, 8000);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conv_with(state: State) -> Conv {
        Conv {
            kind: "todo".into(),
            id: "7".into(),
            info: Some(
                json!({"title": "Pacing report", "can": ["Time entries"], "reads": ["This todo"], "notes": []}),
            ),
            turns: vec![Turn {
                request: "log 1h30 today".into(),
                state,
            }],
            ..Conv::default()
        }
    }

    fn changes() -> Vec<Value> {
        vec![
            json!({"label": "Time · Today", "new": "+ 1 h 30 min", "outside": false}),
            json!({"label": "Jira · Status", "old": "In Progress", "new": "On Staging", "outside": true}),
        ]
    }

    #[test]
    fn a_proposal_is_a_turn_with_its_diff_and_enter_makes_it_only_with_an_empty_field() {
        let c = conv_with(State::Proposed {
            plan: Some(9),
            reply: "Logs it and moves it.".into(),
            changes: changes(),
            refused: vec!["Link: ffff isn't among the commits Katniss offered".into()],
            status: "2 changes in 3.1 s · claude sonnet".into(),
        });
        let (p, status, actions) = render(&c, "");
        let types: Vec<&str> = p["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["type"].as_str().unwrap())
            .collect();
        assert_eq!(
            types,
            ["turn", "paragraph", "diff", "callout", "paragraph"],
            "{p}"
        );
        assert_eq!(
            p["blocks"][2]["rows"][1],
            json!({"label": "Jira · Status", "old": "In Progress", "new": "On Staging"})
        );
        assert!(p["blocks"][4]["html"]
            .as_str()
            .unwrap()
            .contains("↵ makes these 2 changes · 1 is sent to Jira"));
        assert_eq!(status, "2 changes in 3.1 s · claude sonnet");
        assert_eq!(
            (actions[0]["id"].as_str(), actions[0]["label"].as_str()),
            (Some("apply"), Some("Make these 2 changes"))
        );
        // Text in the field: ↵ proposes it.
        let (_, _, typing) = render(&c, "also link a1b2c3d");
        assert_eq!(typing[0]["id"], "propose");
        assert!(actions
            .iter()
            .any(|a| a["id"] == "discard" && a["keys"] == "ctrl+delete"));
    }

    #[test]
    fn before_the_first_request_it_says_what_it_can_do_and_while_proposing_it_thinks() {
        let mut c = conv_with(State::Failed("x".into()));
        c.turns.clear();
        let (p, status, actions) = render(&c, "");
        assert_eq!(p["blocks"][0]["type"], "callout");
        assert!(p["blocks"][0]["html"]
            .as_str()
            .unwrap()
            .contains("nothing changes until you press ↵"));
        assert_eq!(status, "");
        assert_eq!(actions.len(), 1, "only Propose: {actions:?}");
        let running = conv_with(State::Running {
            stream: "change-1-0".into(),
        });
        let (p, status, _) = render(&running, "");
        assert_eq!(
            (p["type"].as_str(), p["stream_id"].as_str()),
            (Some("text"), Some("change-1-0"))
        );
        assert_eq!(p["question"], "log 1h30 today");
        assert_eq!(status, "Proposing…");
        assert!(live(&running).is_none(), "nothing to make while it thinks");
    }

    #[test]
    fn a_made_or_thrown_away_proposal_cant_be_made_again_and_says_what_happened() {
        let made = conv_with(State::Made {
            changes: changes(),
            made: vec!["Time · Today: + 1 h 30 min".into()],
            sent: 0,
            failed: vec!["Jira · Status: Jira answered 500".into()],
        });
        assert!(live(&made).is_none());
        let (p, status, actions) = render(&made, "");
        let types: Vec<&str> = p["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["type"].as_str().unwrap())
            .collect();
        assert_eq!(
            types,
            ["turn", "diff", "paragraph", "callout"],
            "what was made isn't listed twice: {p}"
        );
        assert_eq!(p["blocks"][2]["html"], "Made 1 change");
        assert_eq!(p["blocks"][3]["tone"], "danger");
        assert_eq!(status, "Made 1 change");
        assert_eq!(actions[0]["id"], "propose");
        let gone = Conv {
            gone: Some("It was finished elsewhere, merged or forgotten.".into()),
            ..conv_with(State::Failed("x".into()))
        };
        let (p, _, actions) = render(&gone, "");
        assert!(actions.is_empty());
        assert!(p["blocks"][0]["title"]
            .as_str()
            .unwrap()
            .contains("This todo is gone"));
    }

    #[test]
    fn a_jira_todos_key_is_a_tag_and_never_part_of_the_title() {
        let t = json!({"text": "TD-74 No invoice reminder when user has already paid", "jira": "TD-74", "project": "billing"});
        assert_eq!(
            crate::panel_todos::title_of(&t),
            "No invoice reminder when user has already paid"
        );
        assert_eq!(
            todo_tags(&t),
            [
                json!({"text": "TD-74", "tone": "blue"}),
                json!({"text": "billing", "tone": "muted"})
            ]
        );
        let c = Conv {
            title: Some(crate::panel_todos::title_of(&t)),
            tags: todo_tags(&t),
            ..conv_with(State::Failed("x".into()))
        };
        let (p, _, _) = render(&c, "");
        assert_eq!(p["title"], "No invoice reminder when user has already paid");
        assert_eq!(p["tags"][0]["text"], "TD-74");
    }

    #[test]
    fn a_daemon_error_reads_without_its_code() {
        assert_eq!(
            reason(&anyhow::anyhow!(
                "this todo changed since: propose again (bad_request)"
            )),
            "this todo changed since: propose again"
        );
        assert_eq!(
            reason(&anyhow::anyhow!("Jira (the site) is down")),
            "Jira (the site) is down"
        );
    }

    #[test]
    fn the_hint_counts_what_goes_to_jira() {
        assert_eq!(
            hint(&changes()[..1]),
            "↵ makes this change · Ctrl Delete throws it away"
        );
        assert_eq!(
            hint(&changes()[1..]),
            "↵ makes this change · it is sent to Jira · Ctrl Delete throws it away"
        );
        assert_eq!(
            as_text(&changes()),
            "Time · Today: + 1 h 30 min\nJira · Status: In Progress → On Staging"
        );
        assert_eq!(
            proposed_status(
                &json!({"changes": [1, 2, 3], "elapsed_ms": 4100, "provider": "claude", "model": "sonnet"})
            ),
            "3 changes in 4.1 s · claude sonnet"
        );
    }
}
