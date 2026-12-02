//! Slack (A12.3, A12.3b) through the human's own `slack-mcp`, started by Katniss with `SLACK_MCP_READONLY=1` and
//! allowed to call read tools only. Only the conversations the human picked are read, incrementally by timestamp,
//! and stored redacted with their permalinks.

use std::path::Path;
use std::time::Duration;

use katniss_core::integrations as integ;
use katniss_core::redact::redact;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::http::Error;
use crate::mcp::McpClient;
use crate::slack_files::{self, Files, Item};

const WHO: &str = "Slack";
const INTEGRATION: &str = "slack";

/// The only tools Katniss may call. `slack_post_message`, `slack_dm` and `slack_upload` are deliberately absent.
pub const READ_TOOLS: &[&str] = &[
    "slack_status",
    "slack_find_user",
    "slack_conversations",
    "slack_messages",
    "slack_replies",
    "slack_search",
    "slack_user",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Conversation {
    pub id: String,
    /// `public`, `private`, `mpim` or `im`.
    pub kind: String,
    pub title: String,
    /// The other person of a DM.
    pub user: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Msg {
    pub ts: String,
    pub user: String,
    pub user_name: String,
    pub text: String,
    pub permalink: String,
    pub thread_ts: Option<String>,
    pub reply_count: Option<i64>,
    pub subtype: Option<String>,
}

pub struct Page {
    pub messages: Vec<Msg>,
    pub next_cursor: Option<String>,
}

pub struct Slack {
    mcp: McpClient,
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn msg_of(m: &Value) -> Msg {
    let mut text = s(&m["text"]);
    if let Some(a) = m["attachments"].as_array() {
        for x in a.iter().filter_map(Value::as_str) {
            text.push('\n');
            text.push_str(x);
        }
    }
    Msg {
        ts: s(&m["ts"]),
        user: s(&m["user"]),
        user_name: s(&m["user_name"]),
        text,
        permalink: s(&m["permalink"]),
        thread_ts: m["thread_ts"].as_str().map(String::from),
        reply_count: m["reply_count"].as_i64(),
        subtype: m["subtype"].as_str().map(String::from),
    }
}

impl Slack {
    /// Starts the human's `slack-mcp` (`uv run --directory <dir> slack-mcp-server`) read-only.
    pub fn start(uv_bin: &str, server_dir: &Path) -> Result<Self, Error> {
        let args = vec![
            "run".into(),
            "--directory".into(),
            server_dir.display().to_string(),
            "slack-mcp-server".into(),
        ];
        Self::start_with(uv_bin, &args)
    }

    pub fn start_with(program: &str, args: &[String]) -> Result<Self, Error> {
        Ok(Self {
            mcp: McpClient::spawn(
                WHO,
                program,
                args,
                &[("SLACK_MCP_READONLY", "1")],
                READ_TOOLS,
                Duration::from_secs(90),
            )?,
        })
    }

    /// For the tests: asks the connection to post, which it must refuse.
    #[doc(hidden)]
    pub fn post_for_test(&mut self) -> Result<Value, Error> {
        self.mcp
            .call("slack_post_message", json!({"channel": "C1", "text": "hi"}))
    }

    /// The signed-in user's id and the workspace name. Fails with the reason when Slack Desktop is signed out.
    pub fn status(&mut self) -> Result<(String, String), Error> {
        let v = self.mcp.call("slack_status", json!({}))?;
        Ok((s(&v["user_id"]), s(&v["team"])))
    }

    /// Everything the human could pick from: the conversations they are in, DMs included.
    pub fn conversations(&mut self) -> Result<Vec<Conversation>, Error> {
        let v = self.mcp.call("slack_conversations", json!({}))?;
        Ok(v.as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|c| Conversation {
                id: s(&c["id"]),
                kind: s(&c["kind"]),
                title: c["title"]
                    .as_str()
                    .or(c["name"].as_str())
                    .unwrap_or_default()
                    .to_string(),
                user: c["user"].as_str().map(String::from),
            })
            .collect())
    }

    pub fn messages(
        &mut self,
        channel: &str,
        oldest: &str,
        cursor: Option<&str>,
    ) -> Result<Page, Error> {
        let mut args = json!({"channel": channel, "oldest": oldest, "limit": 200});
        if let Some(c) = cursor {
            args["cursor"] = json!(c);
        }
        let v = self.mcp.call("slack_messages", args)?;
        Ok(Page {
            messages: v["messages"]
                .as_array()
                .map(|a| a.iter().map(msg_of).collect())
                .unwrap_or_default(),
            next_cursor: v["next_cursor"].as_str().map(String::from),
        })
    }

    pub fn replies(
        &mut self,
        channel: &str,
        thread_ts: &str,
        oldest: &str,
    ) -> Result<Vec<Msg>, Error> {
        let v = self.mcp.call(
            "slack_replies",
            json!({"channel": channel, "thread_ts": thread_ts, "oldest": oldest, "limit": 200}),
        )?;
        Ok(v["messages"]
            .as_array()
            .map(|a| a.iter().map(msg_of).collect())
            .unwrap_or_default())
    }
}

// ---- the sync -----------------------------------------------------------------------------------------------

#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub conversations: usize,
    pub new_messages: usize,
    pub failed: usize,
}

fn db(e: rusqlite::Error) -> Error {
    Error::Other(e.to_string())
}

fn ts_secs(ts: &str) -> i64 {
    ts.split('.')
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

/// Reads what is new in every selected conversation (a `channel` selection is a conversation id; a `person`
/// selection is that user's id and means the DM with them). Two runs in a row store the same rows.
pub fn sync(
    conn: &Connection,
    slack: &mut Slack,
    first_days: u32,
    now: i64,
) -> Result<Report, Error> {
    sync_with(conn, slack, None, first_days, now)
}

/// [`sync`], and with `files` the files and rich blocks (tables, lists) of the messages are read too and kept with
/// them (see [`crate::slack_files`]).
pub fn sync_with(
    conn: &Connection,
    slack: &mut Slack,
    files: Option<&Files>,
    first_days: u32,
    now: i64,
) -> Result<Report, Error> {
    let picks = integ::selected(conn, INTEGRATION).map_err(|e| Error::Other(e.to_string()))?;
    let mut rep = Report::default();
    if picks.is_empty() {
        return Ok(rep); // nothing is read until the human has chosen
    }
    let (me, _) = match slack.status() {
        Ok(x) => x,
        Err(e) => {
            integ::set_error(conn, INTEGRATION, "status", &e.to_string())
                .map_err(|x| Error::Other(x.to_string()))?;
            return Err(e);
        }
    };
    integ::set_mark(conn, INTEGRATION, "status", &now.to_string(), now)
        .map_err(|x| Error::Other(x.to_string()))?;
    let all = slack.conversations()?;
    for p in &picks {
        let conv = match p.kind.as_str() {
            "channel" => all.iter().find(|c| c.id == p.reference).cloned(),
            "person" => all
                .iter()
                .find(|c| c.kind == "im" && c.user.as_deref() == Some(&p.reference))
                .cloned(),
            _ => None,
        };
        let Some(conv) = conv else {
            integ::set_error(
                conn,
                INTEGRATION,
                &p.reference,
                "not found among your conversations",
            )
            .map_err(|x| Error::Other(x.to_string()))?;
            rep.failed += 1;
            continue;
        };
        match read_conversation(conn, slack, files, &conv, &me, first_days, now) {
            Ok(n) => {
                rep.conversations += 1;
                rep.new_messages += n;
            }
            Err(e) => {
                integ::set_error(conn, INTEGRATION, &p.reference, &e.to_string())
                    .map_err(|x| Error::Other(x.to_string()))?;
                rep.failed += 1;
            }
        }
    }
    Ok(rep)
}

fn read_conversation(
    conn: &Connection,
    slack: &mut Slack,
    files: Option<&Files>,
    conv: &Conversation,
    me: &str,
    first_days: u32,
    now: i64,
) -> Result<usize, Error> {
    let first = format!("{}", now - i64::from(first_days) * 86_400);
    let mark = integ::mark(conn, INTEGRATION, &conv.id).map_err(|e| Error::Other(e.to_string()))?;
    let oldest = mark.clone().unwrap_or(first);
    let mut main = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = slack.messages(&conv.id, &oldest, cursor.as_deref())?;
        main.extend(page.messages);
        match page.next_cursor {
            Some(c) if main.len() < 2000 => cursor = Some(c),
            _ => break,
        }
    }
    // Threads: parents with replies get their replies read (new ones only).
    let mut parents: Vec<String> = main
        .iter()
        .filter(|m| {
            m.reply_count.unwrap_or(0) > 0 && m.thread_ts.as_deref().is_none_or(|t| t == m.ts)
        })
        .map(|m| m.ts.clone())
        .collect();
    // Replies to an older parent are not in the history window: look again at the threads of the last days.
    {
        let mut st = conn
            .prepare(
                "SELECT ts FROM slack_messages WHERE channel_id=?1 AND reply_count > 0 AND ts_s >= ?2
                 ORDER BY ts_s DESC LIMIT 20",
            )
            .map_err(db)?;
        let rows = st
            .query_map(
                params![conv.id, now - i64::from(first_days) * 86_400],
                |r| r.get::<_, String>(0),
            )
            .map_err(db)?;
        for r in rows {
            let ts = r.map_err(db)?;
            if !parents.contains(&ts) {
                parents.push(ts);
            }
        }
    }
    parents.truncate(40);
    let mut replies = Vec::new();
    for t in &parents {
        replies.extend(slack.replies(&conv.id, t, &oldest)?);
    }
    // The mark follows the channel's own messages only: a reply's time would skip a main message posted between.
    let newest = main.iter().map(|m| m.ts.clone()).chain(mark.clone()).max();
    let mut added = 0;
    // The messages stored for the first time: their files and blocks are read below.
    let mut fresh: Vec<Item> = Vec::new();
    for m in main.iter().chain(&replies) {
        if m.ts.is_empty()
            || m.subtype
                .as_deref()
                .is_some_and(|s| s == "channel_join" || s == "channel_leave")
        {
            continue;
        }
        let known: bool = conn
            .query_row(
                "SELECT 1 FROM slack_messages WHERE channel_id=?1 AND ts=?2",
                params![conv.id, m.ts],
                |_| Ok(true),
            )
            .optional()
            .map_err(db)?
            .is_some();
        conn.execute(
            "INSERT INTO slack_messages(channel_id, ts, ts_s, thread_ts, channel_name, channel_kind, user_id, user_name,
                text, permalink, mine, mentions_me, reply_count, created_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)
             ON CONFLICT(channel_id, ts) DO UPDATE SET reply_count=COALESCE(?13, reply_count)",
            params![
                conv.id,
                m.ts,
                ts_secs(&m.ts),
                m.thread_ts,
                conv.title,
                conv.kind,
                m.user,
                m.user_name,
                redact(&m.text).text,
                m.permalink,
                i64::from(!me.is_empty() && m.user == me),
                i64::from(!me.is_empty() && m.text.contains(&format!("<@{me}>"))),
                m.reply_count,
                now
            ],
        )
        .map_err(db)?;
        added += usize::from(!known);
        if !known {
            fresh.push(Item {
                ts: m.ts.clone(),
                thread_ts: m.thread_ts.clone().filter(|t| *t != m.ts),
            });
        }
    }
    if let Some(files) = files {
        keep_rich(conn, files, conv, fresh, first_days, now);
    }
    let mark_now =
        newest.unwrap_or_else(|| format!("{}.000000", oldest.split('.').next().unwrap_or("0")));
    integ::set_mark(conn, INTEGRATION, &conv.id, &mark_now, now)
        .map_err(|e| Error::Other(e.to_string()))?;
    Ok(added)
}

/// How many stored messages one run reads the files and blocks of.
const RICH_PER_RUN: usize = 100;

/// Reads the files and rich blocks of the new messages (and, once per conversation, of those stored before this existed,
/// from the last `first_days`), and appends what they hold to the stored text under [`slack_files::STORE_MARK`], redacted.
/// A failure (Slack signed out, no helper) never fails the sync: the conversation is read again next time.
fn keep_rich(
    conn: &Connection,
    files: &Files,
    conv: &Conversation,
    mut items: Vec<Item>,
    first_days: u32,
    now: i64,
) {
    let key = format!("rich:{}", conv.id);
    let done = integ::mark(conn, INTEGRATION, &key)
        .ok()
        .flatten()
        .is_some_and(|m| m == "1");
    if !done {
        // Before this existed, or after a failed run: the recent messages that were never looked at.
        let since = now - i64::from(first_days) * 86_400;
        if let Ok(mut st) = conn.prepare(
            "SELECT ts, thread_ts FROM slack_messages
             WHERE channel_id=?1 AND ts_s >= ?2 AND instr(text, ?3) = 0 ORDER BY ts_s DESC LIMIT ?4",
        ) {
            let rows = st.query_map(params![conv.id, since, slack_files::STORE_MARK, RICH_PER_RUN], |r| {
                Ok(Item {
                    ts: r.get(0)?,
                    thread_ts: r.get(1)?,
                })
            });
            for r in rows.into_iter().flatten().flatten() {
                if !items.iter().any(|i| i.ts == r.ts) {
                    items.push(r);
                }
            }
        }
    }
    items.truncate(RICH_PER_RUN);
    if items.is_empty() {
        let _ = integ::set_mark(conn, INTEGRATION, &key, "1", now);
        return;
    }
    let ok = match files.enrich(&conv.id, &items) {
        Ok(found) => {
            for (ts, rich) in &found {
                let Ok(text) = conn.query_row(
                    "SELECT text FROM slack_messages WHERE channel_id=?1 AND ts=?2",
                    params![conv.id, ts],
                    |r| r.get::<_, String>(0),
                ) else {
                    continue;
                };
                if text.contains(slack_files::STORE_MARK) {
                    continue;
                }
                let more = slack_files::render_for_store(&text, rich);
                if !more.is_empty() {
                    let _ = conn.execute(
                        "UPDATE slack_messages SET text=?3 WHERE channel_id=?1 AND ts=?2",
                        params![conv.id, ts, format!("{text}{}", redact(&more).text)],
                    );
                }
            }
            true
        }
        Err(e) => {
            eprintln!(
                "katniss: Slack files and blocks of {} not read: {e}",
                conv.title
            );
            false
        }
    };
    let _ = integ::set_mark(conn, INTEGRATION, &key, if ok { "1" } else { "0" }, now);
}
