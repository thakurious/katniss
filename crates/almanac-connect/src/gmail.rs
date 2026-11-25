//! Gmail REST (A12.4). Reads only the labels the human picked; bulk mail (lists, promotions, automated senders) is
//! recognised from its headers and labels with no model and keeps no body. Sending and drafting need a
//! [`Confirmed`] and the `gmail.compose` permission, which is asked for separately.

use std::collections::HashSet;

use almanac_core::integrations::{self as integ, Confirmed, NewPending};
use almanac_core::redact::redact;
use base64::Engine;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::http::{client, encode, exec, with_query, Error};

const WHO: &str = "Gmail";
const INTEGRATION: &str = "gmail";
pub const DEFAULT_API: &str = "https://gmail.googleapis.com/gmail/v1";

pub struct Gmail {
    api: String,
    token: String,
    http: reqwest::blocking::Client,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mail {
    pub id: String,
    pub thread_id: String,
    pub ts: i64,
    pub from_addr: String,
    pub from_name: String,
    pub to: String,
    pub subject: String,
    pub snippet: String,
    pub body: String,
    pub labels: Vec<String>,
    pub bulk: bool,
}

impl Gmail {
    pub fn new(api: &str, access_token: &str) -> Self {
        Self {
            api: api.trim_end_matches('/').to_string(),
            token: access_token.into(),
            http: client(30),
        }
    }

    fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value, Error> {
        exec(
            WHO,
            self.http
                .get(with_query(&format!("{}/users/me/{path}", self.api), query))
                .bearer_auth(&self.token),
        )
    }

    fn post(&self, path: &str, body: &Value) -> Result<Value, Error> {
        exec(
            WHO,
            self.http
                .post(format!("{}/users/me/{path}", self.api))
                .bearer_auth(&self.token)
                .json(body),
        )
    }

    /// My address, to tell my mail from others' and to put in `From`.
    pub fn address(&self) -> Result<String, Error> {
        Ok(self.get("profile", &[])?["emailAddress"]
            .as_str()
            .unwrap_or_default()
            .to_string())
    }

    pub fn labels(&self) -> Result<Vec<Label>, Error> {
        let v = self.get("labels", &[])?;
        Ok(v["labels"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|l| Label {
                id: l["id"].as_str().unwrap_or_default().to_string(),
                name: l["name"].as_str().unwrap_or_default().to_string(),
            })
            .collect())
    }

    /// Ids of the messages in `label` newer than `after` (Unix seconds), at most `max`.
    pub fn list(&self, label: &str, after: i64, max: usize) -> Result<Vec<String>, Error> {
        let mut ids = Vec::new();
        let mut page: Option<String> = None;
        while ids.len() < max {
            let mut q = vec![
                ("labelIds", label.to_string()),
                ("q", format!("after:{after}")),
                ("maxResults", "100".into()),
            ];
            if let Some(p) = &page {
                q.push(("pageToken", p.clone()));
            }
            let v = self.get("messages", &q)?;
            ids.extend(
                v["messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|m| m["id"].as_str().map(String::from)),
            );
            page = v["nextPageToken"].as_str().map(String::from);
            if page.is_none() {
                break;
            }
        }
        ids.truncate(max);
        Ok(ids)
    }

    pub fn message(&self, id: &str) -> Result<Mail, Error> {
        Ok(mail_of(&self.get(
            &format!("messages/{id}"),
            &[("format", "full".into())],
        )?))
    }

    /// A message's `Message-ID` and `References`, for a reply that threads properly.
    fn thread_headers(&self, id: &str) -> Result<(String, String, String), Error> {
        let v = self.get(
            &format!("messages/{id}"),
            &[
                ("format", "metadata".into()),
                ("metadataHeaders", "Message-ID".into()),
                ("metadataHeaders", "References".into()),
                ("metadataHeaders", "Subject".into()),
            ],
        )?;
        let h = |n: &str| header(&v, n);
        Ok((h("Message-ID"), h("References"), h("Subject")))
    }

    // ---- writes: confirmed and with the compose permission ---------------------------------------------------

    pub fn send_raw(
        &self,
        _c: &Confirmed,
        raw: &str,
        thread: Option<&str>,
    ) -> Result<String, Error> {
        let mut body = json!({"raw": raw});
        if let Some(t) = thread {
            body["threadId"] = json!(t);
        }
        Ok(self.post("messages/send", &body)?["id"]
            .as_str()
            .unwrap_or_default()
            .to_string())
    }

    pub fn draft_raw(
        &self,
        _c: &Confirmed,
        raw: &str,
        thread: Option<&str>,
    ) -> Result<String, Error> {
        let mut m = json!({"raw": raw});
        if let Some(t) = thread {
            m["threadId"] = json!(t);
        }
        Ok(self.post("drafts", &json!({"message": m}))?["id"]
            .as_str()
            .unwrap_or_default()
            .to_string())
    }
}

fn header(msg: &Value, name: &str) -> String {
    msg["payload"]["headers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|h| {
            h["name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
        .and_then(|h| h["value"].as_str())
        .unwrap_or_default()
        .to_string()
}

fn has_header(msg: &Value, name: &str) -> bool {
    !header(msg, name).is_empty()
}

/// `"Pia N" <pia@x.com>` → (`pia@x.com`, `Pia N`).
pub fn split_address(s: &str) -> (String, String) {
    match (s.rfind('<'), s.rfind('>')) {
        (Some(a), Some(b)) if a < b => (
            s[a + 1..b].trim().to_lowercase(),
            s[..a].trim().trim_matches('"').trim().to_string(),
        ),
        _ => (s.trim().to_lowercase(), String::new()),
    }
}

fn decode(data: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(data.trim_end_matches('='))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

fn strip_html(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn text_part(p: &Value, want: &str) -> Option<String> {
    if p["mimeType"].as_str() == Some(want) {
        if let Some(d) = p["body"]["data"].as_str() {
            return Some(decode(d));
        }
    }
    p["parts"]
        .as_array()?
        .iter()
        .find_map(|c| text_part(c, want))
}

/// Mail that is not from a person to me: lists, promotions, notifications. Decided from the headers and Gmail's own
/// categories, with no model.
pub fn is_bulk(msg: &Value, labels: &[String], from_addr: &str) -> bool {
    const BULK_LABELS: &[&str] = &[
        "CATEGORY_PROMOTIONS",
        "CATEGORY_SOCIAL",
        "CATEGORY_FORUMS",
        "CATEGORY_UPDATES",
        "SPAM",
    ];
    if labels.iter().any(|l| BULK_LABELS.contains(&l.as_str())) {
        return true;
    }
    if has_header(msg, "List-Unsubscribe")
        || has_header(msg, "List-Id")
        || has_header(msg, "Feedback-ID")
    {
        return true;
    }
    let precedence = header(msg, "Precedence").to_lowercase();
    if ["bulk", "list", "junk"].contains(&precedence.as_str()) {
        return true;
    }
    let auto = header(msg, "Auto-Submitted").to_lowercase();
    if !auto.is_empty() && auto != "no" {
        return true;
    }
    let local = from_addr.split('@').next().unwrap_or("");
    [
        "noreply",
        "no-reply",
        "donotreply",
        "do-not-reply",
        "notifications",
        "mailer-daemon",
    ]
    .iter()
    .any(|p| local == *p || local.starts_with(&format!("{p}+")))
}

pub fn mail_of(v: &Value) -> Mail {
    let (from_addr, from_name) = split_address(&header(v, "From"));
    let labels: Vec<String> = v["labelIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l.as_str().map(String::from))
        .collect();
    let body = text_part(&v["payload"], "text/plain")
        .or_else(|| text_part(&v["payload"], "text/html").map(|h| strip_html(&h)))
        .unwrap_or_default();
    Mail {
        id: v["id"].as_str().unwrap_or_default().to_string(),
        thread_id: v["threadId"].as_str().unwrap_or_default().to_string(),
        ts: v["internalDate"]
            .as_str()
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
            / 1000,
        bulk: is_bulk(v, &labels, &from_addr),
        from_addr,
        from_name,
        to: header(v, "To"),
        subject: header(v, "Subject"),
        snippet: v["snippet"].as_str().unwrap_or_default().to_string(),
        body,
        labels,
    }
}

// ---- the sync -----------------------------------------------------------------------------------------------

#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub labels: usize,
    pub new_mail: usize,
    pub bulk: usize,
}

fn db(e: rusqlite::Error) -> Error {
    Error::Other(e.to_string())
}

fn ie(e: integ::Error) -> Error {
    Error::Other(e.to_string())
}

/// Reads what is new in every selected label. A mail that carries several selected labels is stored once.
pub fn sync(conn: &Connection, g: &Gmail, first_days: u32, now: i64) -> Result<Report, Error> {
    let picks = integ::selected(conn, INTEGRATION).map_err(ie)?;
    let mut rep = Report::default();
    let result: Result<Report, Error> = (|| {
        for p in picks.iter().filter(|p| p.kind == "label") {
            let mark = integ::mark(conn, INTEGRATION, &p.reference)
                .map_err(ie)?
                .and_then(|m| m.parse::<i64>().ok());
            let after = mark.unwrap_or(now - i64::from(first_days) * 86_400);
            let mut newest = mark.unwrap_or(0);
            for id in g.list(&p.reference, after, 300)? {
                let known: bool = conn
                    .query_row("SELECT 1 FROM gmail_messages WHERE id=?1", [&id], |_| {
                        Ok(true)
                    })
                    .optional()
                    .map_err(db)?
                    .is_some();
                if known {
                    continue;
                }
                let m = g.message(&id)?;
                newest = newest.max(m.ts);
                let sent = m.labels.iter().any(|l| l == "SENT");
                // The body is kept only for mail from people to me: bulk mail keeps its headers, sent mail no body.
                let body = (!m.bulk && !sent)
                    .then(|| redact(&m.body.chars().take(6000).collect::<String>()).text);
                conn.execute(
                    "INSERT OR IGNORE INTO gmail_messages(id, thread_id, ts, from_addr, from_name, to_addrs, subject, snippet,
                        body, labels, sent, bulk, url, created_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
                    params![
                        m.id,
                        m.thread_id,
                        m.ts,
                        m.from_addr,
                        redact(&m.from_name).text,
                        redact(&m.to).text,
                        redact(&m.subject).text,
                        (!m.bulk).then(|| redact(&m.snippet).text),
                        body,
                        m.labels.join(","),
                        i64::from(sent),
                        i64::from(m.bulk),
                        format!("https://mail.google.com/mail/u/0/#all/{}", m.thread_id),
                        now
                    ],
                )
                .map_err(db)?;
                rep.new_mail += 1;
                rep.bulk += usize::from(m.bulk);
            }
            integ::set_mark(conn, INTEGRATION, &p.reference, &newest.to_string(), now)
                .map_err(ie)?;
            rep.labels += 1;
        }
        Ok(rep)
    })();
    match &result {
        Err(e) => record_failure(conn, e, now)?,
        Ok(_) => integ::set_mark(conn, INTEGRATION, "sync", &now.to_string(), now).map_err(ie)?,
    }
    result
}

/// A failed read or sign-in: the reason for the Settings card, and an Inbox warning when the sign-in itself was refused.
pub fn record_failure(conn: &Connection, e: &Error, now: i64) -> Result<(), Error> {
    integ::set_error(conn, INTEGRATION, "sync", &e.to_string()).map_err(ie)?;
    if e.is_auth() {
        integ::warn(
            conn,
            "gmail:auth",
            "Gmail refused the sign-in",
            "Sign in again with `almanac gmail connect`. Almanac stops reading Gmail until it works.",
            now,
        )
        .map_err(ie)?;
    }
    Ok(())
}

// ---- composing ----------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub to: String,
    pub cc: String,
    pub subject: String,
    pub body: String,
    /// The Gmail id of the mail this answers: the reply is threaded under it.
    pub reply_to: Option<String>,
    /// `send` or `draft` (leave it in Gmail's Drafts).
    pub mode: String,
}

fn valid_addresses(list: &str) -> bool {
    !list.trim().is_empty()
        && list.split(',').all(|a| {
            let (addr, _) = split_address(a);
            addr.contains('@')
                && !addr.contains(char::is_whitespace)
                && !addr.contains(['\r', '\n'])
        })
}

/// A composed mail is a pending action: the exact message in the preview, sent only on ↵. `created_by` is `trowel` or
/// `agent:<name>`: an agent can ask, never send.
pub fn propose_mail(
    conn: &Connection,
    d: &Draft,
    created_by: &str,
    now: i64,
) -> Result<i64, Error> {
    if !valid_addresses(&d.to) || (!d.cc.trim().is_empty() && !valid_addresses(&d.cc)) {
        return Err(Error::Other(
            "the To and Cc lines need real addresses, separated by commas".into(),
        ));
    }
    if d.subject.contains(['\r', '\n']) {
        return Err(Error::Other("the subject is one line".into()));
    }
    if d.body.trim().is_empty() {
        return Err(Error::Other("the message is empty".into()));
    }
    let mode = if d.mode == "draft" { "draft" } else { "send" };
    let mut preview = format!(
        "**{}**\n\n**To:** {}\n",
        if mode == "draft" {
            "Save a draft in Gmail"
        } else {
            "Send this mail"
        },
        d.to
    );
    if !d.cc.trim().is_empty() {
        preview.push_str(&format!("**Cc:** {}\n", d.cc));
    }
    preview.push_str(&format!("**Subject:** {}\n\n{}", d.subject, d.body));
    if d.reply_to.is_some() {
        preview.push_str("\n\n_(a reply, in the same thread)_");
    }
    let (id, _) = integ::propose(
        conn,
        &NewPending {
            integration: INTEGRATION,
            kind: if mode == "draft" { "mail_draft" } else { "mail_send" },
            title: &format!("{} to {}: {}", if mode == "draft" { "Draft" } else { "Mail" }, d.to, d.subject),
            preview: &preview,
            payload: json!({"to": d.to, "cc": d.cc, "subject": d.subject, "body": d.body, "reply_to": d.reply_to}),
            created_by,
            todo_id: None,
            dedupe: None,
        },
        now,
    )
    .map_err(ie)?;
    let a = integ::get(conn, id).map_err(ie)?;
    integ::mirror_to_inbox(conn, &a, now).map_err(ie)?;
    Ok(id)
}

fn mime_word(s: &str) -> String {
    if s.is_ascii() {
        s.to_string()
    } else {
        format!(
            "=?UTF-8?B?{}?=",
            base64::engine::general_purpose::STANDARD.encode(s)
        )
    }
}

/// The RFC 822 message, base64url as Gmail's `raw`.
pub fn build_raw(
    from: &str,
    p: &Value,
    in_reply_to: Option<(String, String)>,
    subject: &str,
) -> String {
    let s = |k: &str| p[k].as_str().unwrap_or_default();
    let mut m = format!("From: {from}\r\nTo: {}\r\n", s("to"));
    if !s("cc").trim().is_empty() {
        m.push_str(&format!("Cc: {}\r\n", s("cc")));
    }
    m.push_str(&format!("Subject: {}\r\n", mime_word(subject)));
    if let Some((id, refs)) = in_reply_to.filter(|(id, _)| !id.is_empty()) {
        m.push_str(&format!(
            "In-Reply-To: {id}\r\nReferences: {} {id}\r\n",
            refs.trim()
        ));
    }
    m.push_str("MIME-Version: 1.0\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: base64\r\n\r\n");
    let body = base64::engine::general_purpose::STANDARD.encode(s("body").replace('\n', "\r\n"));
    for chunk in body.as_bytes().chunks(76) {
        m.push_str(&String::from_utf8_lossy(chunk));
        m.push_str("\r\n");
    }
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(m)
}

/// Sends or drafts a confirmed mail action.
pub fn send(conn: &Connection, g: &Gmail, c: &Confirmed) -> Result<Value, String> {
    let a = &c.action;
    if !["mail_send", "mail_draft"].contains(&a.kind.as_str()) {
        return Err(format!("Gmail doesn't know the action {:?}", a.kind));
    }
    let from = g.address().map_err(|e| e.to_string())?;
    let mut subject = a.payload["subject"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let mut threading = None;
    let mut thread_id = None;
    if let Some(orig) = a.payload["reply_to"].as_str() {
        let (mid, refs, orig_subject) = g.thread_headers(orig).map_err(|e| e.to_string())?;
        threading = Some((mid, refs));
        if subject.trim().is_empty() {
            subject = if orig_subject.to_lowercase().starts_with("re:") {
                orig_subject
            } else {
                format!("Re: {orig_subject}")
            };
        }
        thread_id = conn
            .query_row(
                "SELECT thread_id FROM gmail_messages WHERE id=?1",
                [orig],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
    }
    let raw = build_raw(&from, &a.payload, threading, &subject);
    let id = if a.kind == "mail_draft" {
        g.draft_raw(c, &raw, thread_id.as_deref())
    } else {
        g.send_raw(c, &raw, thread_id.as_deref())
    }
    .map_err(|e| match e {
        Error::Auth(..) => "Google refused: composing needs one more permission. Run `almanac gmail connect --compose`.".to_string(),
        e => e.to_string(),
    })?;
    Ok(json!({"id": id}))
}

/// Distinct people (address, name) among recent mail, for the address suggestions of the compose form.
pub fn known_people(conn: &Connection, limit: usize) -> Result<Vec<(String, String)>, Error> {
    let mut s = conn
        .prepare(
            "SELECT from_addr, from_name, max(ts) FROM gmail_messages WHERE bulk=0 AND sent=0 AND from_addr <> ''
             GROUP BY from_addr ORDER BY max(ts) DESC LIMIT ?1",
        )
        .map_err(db)?;
    let rows = s
        .query_map([limit as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            ))
        })
        .map_err(db)?;
    let mut seen = HashSet::new();
    Ok(rows
        .filter_map(Result::ok)
        .filter(|(a, _)| seen.insert(a.clone()))
        .collect())
}

pub fn encode_label(id: &str) -> String {
    encode(id)
}
