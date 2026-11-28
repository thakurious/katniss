//! What Katniss draws for the integrations (A12): the Jira, Slack and Gmail cards in Settings, the list of what can be
//! followed, the mail composer and the "waiting to send" list. Pure functions over the daemon's JSON; the actions
//! that change things are in `panel_ext`. Row ids: `ig|<integration>` a card, `ip|<integration>|<kind>|<ref>` a
//! pickable item, `mc|new` and `mc|r|<mail id>` the composer, `pa|<action id>` a pending action.

use serde_json::{json, Value};

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

pub fn name_of(integration: &str) -> &'static str {
    match integration {
        "jira" => "Jira",
        "slack" => "Slack",
        _ => "Gmail",
    }
}

/// `14 min ago`, `just now`, `3 h ago`, `2 d ago`.
pub fn ago(ts: i64, now: i64) -> String {
    let s = (now - ts).max(0);
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86_400),
    }
}

fn what_is_missing(card: &Value) -> Option<&'static str> {
    let setup = &card["setup"];
    match str_of(card, "integration") {
        "jira" if setup["credentials"] == json!(false) => {
            Some("no credentials file (jira-mcp configure)")
        }
        "slack" if setup["server"] == json!(false) => Some("slack-mcp isn't where Settings says"),
        "gmail" if setup["client_file"] == json!(false) => Some("no Google client file yet"),
        "gmail" if setup["signed_in"] == json!(false) => {
            Some("not signed in: press ↵ on this card")
        }
        _ => None,
    }
}

/// A connected service's row: its name, how its reading goes inline, and at most two tags: its state (On green, Off
/// neutral, Needs setup warn, Problem red), then what waits for you there (changes to send), else how much it follows.
pub fn card_row(card: &Value, now: i64) -> Value {
    let which = str_of(card, "integration");
    let enabled = card["enabled"] == json!(true);
    let mut chips = Vec::new();
    let subtitle = if let Some(why) = what_is_missing(card).filter(|_| enabled || which == "gmail")
    {
        chips.push(json!({"text": "Needs setup", "tone": "warn"}));
        why.to_string()
    } else if let Some(e) = card["error"].as_str() {
        chips.push(json!({"text": "Problem", "tone": "danger"}));
        e.chars().take(120).collect()
    } else if let Some(t) = card["last_ok"].as_i64() {
        format!("last read {}", ago(t, now))
    } else if enabled {
        "waiting for the first read".into()
    } else {
        "off: nothing is read".into()
    };
    if chips.is_empty() {
        chips.push(json!({"text": if enabled { "On" } else { "Off" }, "tone": if enabled { "ok" } else { "muted" }}));
    }
    let picked = card["selected"].as_array().map_or(0, Vec::len);
    let pending = card["pending"].as_i64().unwrap_or(0);
    let waiting = card["waiting_for_model"].as_i64().unwrap_or(0);
    if pending > 0 {
        chips.push(json!({"text": format!("{pending} waiting"), "tone": "accent"}));
    } else if which != "jira" && enabled {
        chips.push(json!({"text": if picked == 0 { "Nothing followed".to_string() } else { format!("{picked} followed") }, "tone": "muted"}));
    } else if waiting > 0 {
        chips.push(json!({"text": format!("{waiting} to understand"), "tone": "muted"}));
    }
    let mut actions = vec![json!({"id": "sync", "label": "Read now", "keys": "enter"})];
    if which == "gmail" {
        actions.insert(
            0,
            json!({"id": "connect", "label": "Sign in to Google (read mail)", "keys": "enter"}),
        );
        actions[1] = json!({"id": "sync", "label": "Read now", "keys": "ctrl+r"});
        actions.push(json!({"id": "connect-compose", "label": "Sign in again, allowing compose", "keys": "ctrl+g"}));
    }
    actions.push(
        json!({"id": "purge", "label": "Forget what was read", "keys": "ctrl+delete",
        "style": "destructive", "confirm": purge_confirm(which)}),
    );
    json!({"id": format!("ig|{which}"), "title": name_of(which), "subtitle": subtitle, "icon": "settings",
           "group": "Connected services", "accessories": chips, "actions": actions})
}

/// The question Katniss asks before "Forget what was read" (`integration_purge`): what goes, in that service's words.
pub fn purge_confirm(which: &str) -> Value {
    let (title, message) = match which {
        "jira" => (
            "Forget what Katniss read from Jira?",
            "The Jira issues Katniss stored are deleted. Nothing changes in Jira, and your todos and work log stay.",
        ),
        "slack" => (
            "Forget what Katniss read from Slack?",
            "The Slack messages Katniss stored and the conversations you follow are deleted. Nothing changes in Slack, and your todos stay.",
        ),
        _ => (
            "Forget what Katniss read from Gmail?",
            "The mail Katniss stored and the labels you follow are deleted. Nothing changes in Gmail, and your todos stay.",
        ),
    };
    json!({"title": title, "message": message, "confirm_label": "Forget"})
}

pub fn card_preview(card: &Value, now: i64) -> Value {
    let which = str_of(card, "integration");
    let mut props = vec![
        json!({"label": "State", "value": if card["enabled"] == json!(true) { "on" } else { "off" }}),
    ];
    if let Some(t) = card["last_ok"].as_i64() {
        props.push(json!({"label": "Last read", "value": ago(t, now)}));
    }
    if let Some(e) = card["error"].as_str() {
        props.push(json!({"label": "Problem", "value": e, "tone": "warn"}));
    }
    if let Some(why) = what_is_missing(card) {
        props.push(json!({"label": "Setup", "value": why, "tone": "warn"}));
    }
    props.push(json!({"label": "Sending", "value": if card["write"] == json!(true) { "allowed, always after your ↵" } else { "off" }}));
    let mut md = match which {
        "jira" => "Issues from your JQL become todos and your worklogs come into the work log. Worklogs, moves to Done and comments are sent only after you press ↵ on a preview, and only if write-back is on.".to_string(),
        "slack" => "Follows only the channels and people you pick (the **Follow** chip), through your own slack-mcp with its write tools switched off. Nothing outside the list is stored.".to_string(),
        _ => "Reads only the labels you pick (the **Follow** chip). Marketing and automated mail is recognised from its headers and never read by a model. Important mail gets a notification and a line in the Daybook.".to_string(),
    };
    let picked: Vec<String> = card["selected"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| format!("- {}", str_of(s, "label")))
        .collect();
    if !picked.is_empty() {
        md.push_str(&format!("\n\n**Following**\n{}", picked.join("\n")));
    }
    json!({"type": "markdown", "title": name_of(which), "properties": props, "markdown": md})
}

/// One pickable conversation or label, ticked when it is followed.
pub fn pick_row(integration: &str, opt: &Value, followed: &[String]) -> Value {
    let (kind, reference) = (str_of(opt, "kind"), str_of(opt, "ref"));
    let on = followed.iter().any(|f| f == &format!("{kind}|{reference}"));
    json!({"id": format!("ip|{integration}|{kind}|{reference}"), "title": str_of(opt, "label"),
           "subtitle": match (integration, str_of(opt, "conversation")) {
               ("slack", "im") => "a person: your DM with them".to_string(),
               ("slack", "mpim") => "a group conversation".to_string(),
               ("slack", "private") => "a private channel".to_string(),
               ("slack", _) => "a channel".to_string(),
               _ => "a label".to_string(),
           },
           "icon": if on { "checkcircle" } else { "circle" }, "group": name_of(integration),
           "accessories": if on { json!([{"text": "Following", "tone": "ok"}]) } else { json!([]) },
           "actions": [{"id": "toggle", "label": if on { "Stop following" } else { "Follow" }, "keys": "enter"}]})
}

pub fn pick_preview(integration: &str, opt: &Value, on: bool) -> Value {
    let what = if integration == "gmail" {
        "Only mail with this label is read; marketing and automated mail is dropped before any model sees it."
    } else {
        "Its new messages are read every few minutes (the first read goes back a few days) and listed in the Daybook with links. Nothing else in Slack is stored."
    };
    json!({"type": "markdown", "title": str_of(opt, "label"),
           "properties": [{"label": "Following", "value": if on { "yes" } else { "no" }, "tone": if on { "ok" } else { "muted" }}],
           "markdown": format!("{what}\n\nPress **↵** to {}.", if on { "stop following it" } else { "follow it" })})
}

// ---- pending actions ------------------------------------------------------------------------------------------

/// Something waiting to be sent: its words, where it goes inline, and at most two tags: "Not sent" (warn, or
/// "Couldn't send" after a failed try), then which agent asked for it.
pub fn pending_row(a: &Value) -> Value {
    let id = a["action"].as_i64().unwrap_or(0);
    let mut chips = vec![if a["error"].is_string() {
        json!({"text": "Couldn't send", "tone": "warn"})
    } else {
        json!({"text": "Not sent", "tone": "warn"})
    }];
    if let Some(agent) = a["created_by"]
        .as_str()
        .and_then(|c| c.strip_prefix("agent:"))
    {
        chips.push(json!({"text": format!("Asked by {agent}"), "tone": "blue"}));
    }
    let kind = str_of(a, "kind");
    let send_label = if kind == "close_todo" {
        "Close the todo"
    } else {
        "Send"
    };
    json!({"id": format!("pa|{id}"), "title": str_of(a, "title"),
           "subtitle": a["error"].as_str().map_or_else(|| name_of(str_of(a, "integration")).to_string(), |e| format!("{}: {e}", name_of(str_of(a, "integration")))),
           "icon": "inbox", "group": "Waiting to send", "accessories": chips,
           "actions": [{"id": "send", "label": send_label, "keys": "enter"},
                       {"id": "discard", "label": "Discard", "keys": "ctrl+delete", "style": "destructive"}]})
}

pub fn pending_preview(a: &Value) -> Value {
    let mut props = vec![
        json!({"label": "Goes to", "value": name_of(str_of(a, "integration"))}),
        json!({"label": "Made by", "value": str_of(a, "created_by")}),
    ];
    if let Some(e) = a["error"].as_str() {
        props.push(json!({"label": "Last try", "value": e, "tone": "warn"}));
    }
    json!({"type": "markdown", "title": str_of(a, "title"), "properties": props,
           "markdown": format!("{}\n\nThis is exactly what will be sent. **↵** sends it, **Ctrl+Delete** throws it away.", crate::panel_ext::tidy_markdown(str_of(a, "preview")))})
}

// ---- the composer --------------------------------------------------------------------------------------------

pub fn compose_row(mail_enabled: bool) -> Value {
    json!({"id": "mc|new", "title": "Write a new mail", "icon": "text", "group": "Write",
           "subtitle": if mail_enabled { "to anyone; you see exactly what will be sent before it goes" } else { "switch on \"Gmail: compose and send\" in Agents and integrations first" },
           "actions": []})
}

pub fn mail_row(m: &Value, now: i64) -> Value {
    let who = if str_of(m, "from_name").is_empty() {
        str_of(m, "from")
    } else {
        str_of(m, "from_name")
    };
    // The preview is the mail itself; ↵ shows the reply form in its place.
    let mut actions =
        vec![json!({"id": "reply", "label": "Reply…", "keys": "enter", "opens": "form"})];
    if !str_of(m, "url").is_empty() {
        actions.push(json!({"id": "open-gmail", "label": "Open in Gmail", "keys": "ctrl+1"}));
    }
    let mut row = json!({"id": format!("mc|r|{}", str_of(m, "id")), "title": str_of(m, "subject"),
           "subtitle": who, "icon": "inbox", "group": "Reply to",
           "accessories": [{"text": ago(m["ts"].as_i64().unwrap_or(0), now), "tone": "muted"}],
           "keywords": [str_of(m, "from"), str_of(m, "verdict")],
           "actions": actions});
    // An important mail's dot in place of the icon.
    if str_of(m, "verdict") == "important" {
        row["glyph"] = json!({"kind": "dot", "tone": "accent"});
    }
    row
}

/// The composer as a form. `reply` is the mail being answered (None for a new mail): its id is never a field, it is
/// the form's row (`mc|r|<id>`) and is read back from there on submit.
pub fn compose_form(reply: Option<&Value>, people: &[Value]) -> Value {
    let recent: Vec<&str> = people
        .iter()
        .filter_map(|p| p["address"].as_str())
        .take(3)
        .collect();
    let subject = reply.map_or(String::new(), |m| {
        let s = str_of(m, "subject");
        if s.to_lowercase().starts_with("re:") {
            s.to_string()
        } else {
            format!("Re: {s}")
        }
    });
    let title = reply.map_or("New mail".to_string(), |m| {
        let who = if str_of(m, "from_name").is_empty() {
            str_of(m, "from")
        } else {
            str_of(m, "from_name")
        };
        format!("Reply to {who}")
    });
    let mut to = json!({"id": "to", "label": "To", "kind": "text", "required": true,
                        "value": reply.map_or("", |m| str_of(m, "from"))});
    if !recent.is_empty() {
        to["help"] = json!(format!("Recent: {}", recent.join(", ")));
    }
    json!({"type": "form", "title": title,
           "description": "Nothing is sent until you press \u{21b5} on the preview.", "fields": [
        to,
        {"id": "cc", "label": "Cc", "kind": "text", "value": "", "optional": true},
        {"id": "subject", "label": "Subject", "kind": "text", "required": true, "value": subject},
        {"id": "body", "label": "Message", "kind": "multiline", "required": true, "value": ""},
        {"id": "mode", "label": "When you press \u{21b5} on the preview", "kind": "choice", "value": "send",
         "options": [{"id": "send", "label": "Send it"}, {"id": "draft", "label": "Save as a draft"}]}
    ], "submit": {"id": "compose-preview", "label": "Show the preview", "keys": "ctrl+enter"}})
}

/// `2026-11-25 14:05` (the daemon's local time) as the date rules say it: "Today 14:05", "Mon 14:05", "2 Nov 14:05".
pub fn mail_time(local: &str, today: &str) -> String {
    match local.split_once(' ') {
        Some((day, time)) => format!("{} {time}", crate::panel_ext::short_day(day, today)),
        None => crate::panel_ext::short_day(local, today),
    }
}

fn who(m: &Value) -> String {
    match (str_of(m, "from_name"), str_of(m, "from")) {
        ("", a) => a.to_string(),
        (n, "") => n.to_string(),
        (n, a) => format!("{n} <{a}>"),
    }
}

/// One mail as a `mail` block: header and body (blocks).
fn mail_block(m: &Value, today: &str) -> Value {
    let to: Vec<String> = str_of(m, "to")
        .split(',')
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty())
        .collect();
    let body = m["body"]
        .as_str()
        .filter(|b| !b.trim().is_empty())
        .unwrap_or(str_of(m, "snippet"));
    json!({"type": "mail", "from": who(m), "to": to, "cc": [], "subject": str_of(m, "subject"),
           "date": mail_time(str_of(m, "time"), today),
           "blocks": crate::panel_blocks::from_markdown(&crate::panel_ext::tidy_markdown(body))})
}

/// The preview of a mail to answer: the mail itself (From, To, Date, its body). `thread` is `mail_thread`'s answer,
/// oldest first; with protocol v5 the mail is a `mail` block and the thread's earlier messages are `mail` blocks above
/// it marked `collapsed`.
pub fn mail_preview(thread: &[Value], id: &str, today: &str, v5: bool) -> Value {
    let Some(at) = thread.iter().position(|m| m["id"] == id) else {
        return json!({"type": "markdown", "markdown": "This mail isn't stored any more."});
    };
    let m = &thread[at];
    let body = m["body"]
        .as_str()
        .filter(|b| !b.trim().is_empty())
        .unwrap_or(str_of(m, "snippet"));
    let mut props = vec![
        json!({"label": "From", "value": who(m)}),
        json!({"label": "To", "value": str_of(m, "to")}),
        json!({"label": "Date", "value": mail_time(str_of(m, "time"), today)}),
    ];
    if at > 0 {
        props.push(
            json!({"label": "Thread", "value": format!("{} earlier in this conversation", at)}),
        );
    }
    let mut p = json!({"type": "markdown", "title": str_of(m, "subject"), "properties": props,
                       "markdown": crate::panel_ext::tidy_markdown(body)});
    if v5 {
        let mut blocks: Vec<Value> = thread[..at]
            .iter()
            .map(|e| {
                let mut b = mail_block(e, today);
                b["collapsed"] = json!(true);
                b
            })
            .collect();
        blocks.push(mail_block(m, today));
        p["blocks"] = json!(blocks);
        // The mail block is the header: From, To and Date aren't said twice.
        p.as_object_mut().map(|o| o.remove("properties"));
    }
    p
}

/// What a Jira action waiting to be sent changes, as `diff` rows (`label`, `old`, `new`); `None` for other actions.
pub fn pending_diff(a: &Value) -> Option<Vec<Value>> {
    use katniss_connect::jira_edit::{label_of, show, EDITABLE};
    let p = &a["payload"];
    match str_of(a, "kind") {
        "jira_update" => Some(
            EDITABLE
                .iter()
                .filter_map(|f| {
                    let new = p["changes"].get(*f)?;
                    Some(json!({"label": label_of(f), "old": show(f, &p["before"][*f]), "new": show(f, new)}))
                })
                .collect(),
        ),
        "transition" => {
            let to = p["to_name"]
                .as_str()
                .map(str::to_string)
                .or_else(|| (p["to_category"] == "done").then(|| "Done".to_string()))?;
            let mut row = json!({"label": "Status", "new": to});
            if let Some(f) = p["from"].as_str() {
                row["old"] = json!(f);
            }
            Some(vec![row])
        }
        _ => None,
    }
}

/// The blocks of a pending action's preview with protocol v5: a Jira change as a `diff`, anything else as its text,
/// then the line saying what ↵ does.
pub fn pending_blocks(a: &Value) -> Vec<Value> {
    use crate::panel_blocks as b;
    let mut out = match pending_diff(a).filter(|d| !d.is_empty()) {
        Some(rows) => vec![json!({"type": "diff", "rows": rows})],
        None => b::from_markdown(&crate::panel_ext::tidy_markdown(str_of(a, "preview"))),
    };
    out.push(b::paragraph(
        "↵ sends exactly this. Ctrl+Delete throws it away.",
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mail_to_answer_previews_as_the_mail_with_its_thread_folded_above() {
        let thread = [
            json!({"id": "g0", "thread": "t", "time": "2026-11-23 09:00", "from": "me@x.com", "to": "a@b.c",
                   "subject": "Plan", "body": "First?"}),
            json!({"id": "g1", "thread": "t", "time": "2026-11-25 14:05", "from": "a@b.c", "from_name": "Jazer",
                   "to": "me@x.com, c@d.e", "subject": "Re: Plan", "body": "Yes.\n\nShip **Friday**."}),
        ];
        let p = mail_preview(&thread, "g1", "2026-11-25", false);
        assert_eq!(p["title"], "Re: Plan");
        assert_eq!(p["properties"][2]["value"], "Today 14:05");
        assert_eq!(
            p["properties"][3]["value"],
            "1 earlier in this conversation"
        );
        assert!(
            p["blocks"].is_null(),
            "an older Katniss parses the Markdown itself"
        );
        let p = mail_preview(&thread, "g1", "2026-11-25", true);
        let blocks = p["blocks"].as_array().unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["collapsed"], true);
        assert_eq!(blocks[0]["date"], "Mon 09:00");
        assert_eq!(
            (
                blocks[1]["from"].clone(),
                blocks[1]["to"].clone(),
                blocks[1]["subject"].clone()
            ),
            (
                json!("Jazer <a@b.c>"),
                json!(["me@x.com", "c@d.e"]),
                json!("Re: Plan")
            )
        );
        assert_eq!(blocks[1]["blocks"][1]["html"], "Ship <b>Friday</b>.");
        assert!(p["properties"].is_null());
        assert_eq!(
            mail_preview(&thread, "gone", "2026-11-25", true)["type"],
            "markdown"
        );
        // ↵ replies (the form shows in the preview), Ctrl+1 opens Gmail.
        let r = mail_row(
            &json!({"id": "g1", "subject": "s", "from": "a@b.c", "ts": 0, "url": "https://mail"}),
            0,
        );
        assert_eq!(r["actions"][0]["id"], "reply");
        assert_eq!(r["actions"][1]["keys"], "ctrl+1");
    }

    #[test]
    fn a_jira_change_waiting_to_send_is_a_diff_then_the_hint() {
        let edit = json!({"kind": "jira_update", "integration": "jira",
            "payload": {"key": "AD-1", "changes": {"story_points": 3, "summary": "New"}, "before": {"story_points": 5, "summary": "Old"}}});
        let b = pending_blocks(&edit);
        assert_eq!(
            b[0],
            json!({"type": "diff", "rows": [{"label": "Summary", "old": "Old", "new": "New"},
                                            {"label": "Story points", "old": "5", "new": "3"}]})
        );
        assert_eq!(
            b[1]["html"],
            "↵ sends exactly this. Ctrl+Delete throws it away."
        );
        let mv = json!({"kind": "transition", "payload": {"key": "AD-1", "to_name": "Done", "from": "In Progress"}});
        assert_eq!(
            pending_diff(&mv).unwrap(),
            vec![json!({"label": "Status", "new": "Done", "old": "In Progress"})]
        );
        let comment = json!({"kind": "comment", "preview": "**Comment on AD-1**\n\nLooks good"});
        assert_eq!(
            pending_blocks(&comment)[0]["html"],
            "<b>Comment on AD-1</b>"
        );
    }

    fn card(which: &str) -> Value {
        json!({"integration": which, "enabled": true, "write": false, "last_ok": 940, "error": null, "pending": 2,
               "selected": [{"kind": "channel", "ref": "C1", "label": "#dev"}], "waiting_for_model": 3,
               "setup": {"credentials": true, "server": true, "client_file": true, "signed_in": true}})
    }

    #[test]
    fn a_card_says_what_it_is_doing_and_what_is_missing() {
        let r = card_row(&card("slack"), 1000);
        assert_eq!(r["id"], "ig|slack");
        assert_eq!(r["subtitle"], "last read 1 min ago");
        let chips: Vec<&str> = r["accessories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["text"].as_str().unwrap())
            .collect();
        // Two tags, the most important first: its state, then what waits for you there.
        assert_eq!(chips, ["On", "2 waiting"]);
        let mut calm = card("slack");
        calm["pending"] = json!(0);
        assert_eq!(
            card_row(&calm, 1000)["accessories"],
            json!([{"text": "On", "tone": "ok"}, {"text": "1 followed", "tone": "muted"}])
        );
        let mut g = card("gmail");
        g["setup"]["signed_in"] = json!(false);
        let r = card_row(&g, 1000);
        assert!(r["subtitle"].as_str().unwrap().contains("not signed in"));
        assert_eq!(
            r["actions"][0]["id"], "connect",
            "signing in is the first thing to do"
        );
        let mut e = card("jira");
        e["error"] = json!("Jira refused the sign-in: bad token");
        assert_eq!(
            card_row(&e, 1000)["accessories"][0],
            json!({"text": "Problem", "tone": "danger"})
        );
        assert_eq!(
            card_row(&g, 1000)["accessories"][0],
            json!({"text": "Needs setup", "tone": "warn"})
        );
        let off = json!({"integration": "slack", "enabled": false, "selected": [], "setup": {"server": false}});
        assert_eq!(card_row(&off, 5)["subtitle"], "off: nothing is read");
    }

    #[test]
    fn picks_toggle_and_say_whether_they_are_followed() {
        let opt =
            json!({"kind": "channel", "ref": "C1", "label": "#dev", "conversation": "public"});
        let off = pick_row("slack", &opt, &[]);
        assert_eq!(off["actions"][0]["label"], "Follow");
        assert_eq!(off["id"], "ip|slack|channel|C1");
        let on = pick_row("slack", &opt, &["channel|C1".to_string()]);
        assert_eq!(on["actions"][0]["label"], "Stop following");
        assert_eq!(on["accessories"][0]["text"], "Following");
    }

    #[test]
    fn a_pending_action_shows_the_exact_text_and_who_asked() {
        let a = json!({"action": 7, "integration": "gmail", "kind": "mail_send", "title": "Mail to p@x.com: Hi",
                       "preview": "**To:** p@x.com\n\nhello", "created_by": "agent:claude", "error": null});
        let r = pending_row(&a);
        assert_eq!(r["id"], "pa|7");
        assert_eq!(
            r["accessories"],
            json!([{"text": "Not sent", "tone": "warn"}, {"text": "Asked by claude", "tone": "blue"}])
        );
        assert_eq!(r["subtitle"], "Gmail");
        assert_eq!(r["actions"][0]["keys"], "enter");
        assert!(pending_preview(&a)["markdown"]
            .as_str()
            .unwrap()
            .contains("hello"));
        let failed = json!({"action": 8, "integration": "jira", "kind": "close_todo", "title": "t", "preview": "p", "created_by": "katniss", "error": "x"});
        assert_eq!(
            pending_row(&failed)["actions"][0]["label"],
            "Close the todo"
        );
        assert!(pending_row(&failed)["subtitle"]
            .as_str()
            .unwrap()
            .starts_with("Jira: x"));
        assert_eq!(
            pending_row(&failed)["accessories"][0]["text"],
            "Couldn't send"
        );
    }

    #[test]
    fn the_composer_prefills_a_reply_and_offers_known_people() {
        let m = json!({"id": "g1", "from": "p@acme.com", "from_name": "Pia", "subject": "Contract", "ts": 1, "verdict": "important"});
        let f = compose_form(Some(&m), &[json!({"address": "r@c.io", "name": "Remy"})]);
        let fields = f["fields"].as_array().unwrap();
        let v = |id: &str| fields.iter().find(|x| x["id"] == id).unwrap()["value"].clone();
        assert_eq!(
            (v("to"), v("subject")),
            (json!("p@acme.com"), json!("Re: Contract"))
        );
        // The mail id is the form's row, never a field to see or edit.
        assert!(!fields.iter().any(|x| x["id"] == "reply_to"));
        assert!(!f.to_string().contains("g1"), "{f}");
        assert_eq!(f["title"], "Reply to Pia");
        assert_eq!(
            f["description"],
            "Nothing is sent until you press \u{21b5} on the preview."
        );
        assert_eq!(fields[0]["label"], "To");
        let people: Vec<Value> = ["a@x.io", "b@x.io", "c@x.io", "d@x.io"]
            .iter()
            .map(|a| json!({"address": a}))
            .collect();
        let many = compose_form(None, &people);
        assert_eq!(many["fields"][0]["help"], "Recent: a@x.io, b@x.io, c@x.io");
        let mode = &many["fields"][4];
        assert_eq!(mode["label"], "When you press \u{21b5} on the preview");
        assert_eq!(
            mode["options"],
            json!([{"id": "send", "label": "Send it"}, {"id": "draft", "label": "Save as a draft"}])
        );
        assert_eq!(many["title"], "New mail");
        assert_eq!(f["submit"]["id"], "compose-preview");
        let new = compose_form(None, &[]);
        assert_eq!(new["fields"][0]["value"], "");
        let r = mail_row(&m, 61);
        assert_eq!(r["subtitle"], "Pia");
        assert_eq!(
            r["accessories"],
            json!([{"text": "1 min ago", "tone": "muted"}])
        );
        assert_eq!(
            r["glyph"],
            json!({"kind": "dot", "tone": "accent"}),
            "important"
        );
        let plain = json!({"id": "g2", "from": "a@b.c", "subject": "s", "ts": 1});
        assert!(mail_row(&plain, 61).get("glyph").is_none());
    }
}
