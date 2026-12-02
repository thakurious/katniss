//! What the integrations (Jira, Slack, Gmail; A12) share in the database: the selection the human made, where each
//! source was read up to, and the pending actions: every write to an outside service is stored here as the exact
//! text that will be sent, and leaves only when the human confirms it (`confirm`). An agent (through Katniss's
//! MCP, later) can create a pending action and nothing else.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::redact::redact;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("no pending action {0}")]
    NotFound(i64),
    #[error(transparent)]
    Db(#[from] rusqlite::Error),
}

// ---- selections -------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    pub kind: String,
    pub reference: String,
    pub label: String,
    pub extra: Option<String>,
}

pub fn select(
    conn: &Connection,
    integration: &str,
    kind: &str,
    reference: &str,
    label: &str,
    extra: Option<&str>,
    now: i64,
) -> Result<(), Error> {
    if reference.trim().is_empty() {
        return Err(Error::Invalid("nothing to select".into()));
    }
    conn.execute(
        "INSERT INTO selections(integration, kind, ref, label, extra, created_at) VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(integration, kind, ref) DO UPDATE SET label=?4, extra=COALESCE(?5, extra)",
        params![integration, kind, reference, label, extra, now],
    )?;
    Ok(())
}

pub fn unselect(
    conn: &Connection,
    integration: &str,
    kind: &str,
    reference: &str,
) -> Result<bool, Error> {
    Ok(conn.execute(
        "DELETE FROM selections WHERE integration=?1 AND kind=?2 AND ref=?3",
        params![integration, kind, reference],
    )? > 0)
}

pub fn selected(conn: &Connection, integration: &str) -> Result<Vec<Selection>, Error> {
    let mut s = conn.prepare(
        "SELECT kind, ref, COALESCE(label, ref), extra FROM selections WHERE integration=?1 ORDER BY kind, label, ref",
    )?;
    let rows = s.query_map([integration], |r| {
        Ok(Selection {
            kind: r.get(0)?,
            reference: r.get(1)?,
            label: r.get(2)?,
            extra: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

// ---- sync marks -------------------------------------------------------------------------------------------

pub fn mark(
    conn: &Connection,
    integration: &str,
    reference: &str,
) -> Result<Option<String>, Error> {
    Ok(conn
        .query_row(
            "SELECT mark FROM sync_marks WHERE integration=?1 AND ref=?2",
            params![integration, reference],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

pub fn set_mark(
    conn: &Connection,
    integration: &str,
    reference: &str,
    mark: &str,
    now: i64,
) -> Result<(), Error> {
    conn.execute(
        "INSERT INTO sync_marks(integration, ref, mark, ok_at, error) VALUES(?1,?2,?3,?4,NULL)
         ON CONFLICT(integration, ref) DO UPDATE SET mark=?3, ok_at=?4, error=NULL",
        params![integration, reference, mark, now],
    )?;
    Ok(())
}

pub fn set_error(
    conn: &Connection,
    integration: &str,
    reference: &str,
    error: &str,
) -> Result<(), Error> {
    conn.execute(
        "INSERT INTO sync_marks(integration, ref, error) VALUES(?1,?2,?3)
         ON CONFLICT(integration, ref) DO UPDATE SET error=?3",
        params![integration, reference, error],
    )?;
    Ok(())
}

/// The newest `ok_at` of an integration's marks and its latest error, for the Settings card.
pub fn health(
    conn: &Connection,
    integration: &str,
) -> Result<(Option<i64>, Option<String>), Error> {
    let ok = conn.query_row(
        "SELECT max(ok_at) FROM sync_marks WHERE integration=?1",
        [integration],
        |r| r.get::<_, Option<i64>>(0),
    )?;
    let err = conn
        .query_row(
            "SELECT error FROM sync_marks WHERE integration=?1 AND error IS NOT NULL ORDER BY rowid DESC LIMIT 1",
            [integration],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    Ok((ok, err))
}

// ---- pending actions --------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub id: i64,
    pub integration: String,
    pub kind: String,
    pub title: String,
    pub preview: String,
    pub payload: Value,
    pub state: String,
    pub error: Option<String>,
    pub created_by: String,
    pub todo_id: Option<i64>,
    pub created_at: i64,
}

impl Pending {
    pub fn to_json(&self) -> Value {
        json!({"action": self.id, "integration": self.integration, "kind": self.kind, "title": self.title,
               "preview": self.preview, "payload": self.payload, "state": self.state, "error": self.error,
               "created_by": self.created_by, "todo": self.todo_id, "created_at": self.created_at})
    }
}

const COLS: &str =
    "id, integration, kind, title, preview, payload, state, error, created_by, todo_id, created_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Pending> {
    let payload: String = r.get(5)?;
    Ok(Pending {
        id: r.get(0)?,
        integration: r.get(1)?,
        kind: r.get(2)?,
        title: r.get(3)?,
        preview: r.get(4)?,
        payload: serde_json::from_str(&payload).unwrap_or(Value::Null),
        state: r.get(6)?,
        error: r.get(7)?,
        created_by: r.get(8)?,
        todo_id: r.get(9)?,
        created_at: r.get(10)?,
    })
}

pub struct NewPending<'a> {
    pub integration: &'a str,
    pub kind: &'a str,
    pub title: &'a str,
    /// Exactly what will be sent, as the human reads it (Markdown).
    pub preview: &'a str,
    pub payload: Value,
    pub created_by: &'a str,
    pub todo_id: Option<i64>,
    /// A rule's own key, so the same proposal is made once ("log 1h 30m on AD-12 for 2026-11-25").
    pub dedupe: Option<&'a str>,
}

/// Stores a proposed write. Returns the new action's id, or the id of the identical one that is still pending (or
/// was already sent): the same proposal is never made twice.
pub fn propose(conn: &Connection, n: &NewPending<'_>, now: i64) -> Result<(i64, bool), Error> {
    if let Some(d) = n.dedupe {
        if let Some(id) = conn
            .query_row("SELECT id FROM pending_actions WHERE dedupe=?1", [d], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
        {
            return Ok((id, false));
        }
    }
    conn.execute(
        "INSERT INTO pending_actions(integration, kind, title, preview, payload, created_by, todo_id, dedupe, created_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            n.integration,
            n.kind,
            redact(n.title).text,
            n.preview,
            n.payload.to_string(),
            n.created_by,
            n.todo_id,
            n.dedupe,
            now
        ],
    )?;
    Ok((conn.last_insert_rowid(), true))
}

/// Rewrites a waiting action in place (a second edit of the same issue merges into the first), and its Inbox row.
pub fn replace_pending(
    conn: &Connection,
    id: i64,
    title: &str,
    preview: &str,
    payload: &Value,
) -> Result<(), Error> {
    let n = conn.execute(
        "UPDATE pending_actions SET title=?2, preview=?3, payload_original=COALESCE(payload_original, payload), payload=?4, error=NULL
         WHERE id=?1 AND state='pending'",
        params![id, redact(title).text, preview, payload.to_string()],
    )?;
    if n == 0 {
        return Err(Error::Invalid("this action isn't waiting any more".into()));
    }
    conn.execute(
        "UPDATE inbox SET title=?2, body=?3 WHERE key=?1",
        params![format!("action:{id}"), redact(title).text, preview],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, id: i64) -> Result<Pending, Error> {
    conn.query_row(
        &format!("SELECT {COLS} FROM pending_actions WHERE id=?1"),
        [id],
        row,
    )
    .optional()?
    .ok_or(Error::NotFound(id))
}

pub fn list(conn: &Connection, state: &str) -> Result<Vec<Pending>, Error> {
    let mut s = conn.prepare(&format!(
        "SELECT {COLS} FROM pending_actions WHERE state=?1 ORDER BY id DESC LIMIT 200"
    ))?;
    let rows = s.query_map([state], row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// What a confirmed action is allowed to do: only `Confirmed` values are accepted by the code that writes to an
/// outside service, and `confirm` is the one place that makes one.
#[derive(Debug)]
#[non_exhaustive]
pub struct Confirmed {
    pub action: Pending,
}

/// The human pressed ↵: the action is claimed (`pending` → `sending`, so two presses send once) and handed to the
/// caller, which sends it and then calls `finish`.
pub fn confirm(conn: &Connection, id: i64) -> Result<Confirmed, Error> {
    let changed = conn.execute(
        "UPDATE pending_actions SET state='sending' WHERE id=?1 AND state='pending'",
        [id],
    )?;
    let action = get(conn, id)?;
    if changed == 0 {
        return Err(Error::Invalid(format!(
            "this action is already {} and can't be sent again",
            action.state
        )));
    }
    Ok(Confirmed { action })
}

/// Records how sending went: `Ok(result)` → `sent`, `Err(why)` → back to `pending` with the reason, so the human
/// can press ↵ again (nothing was sent) or discard it.
pub fn finish(
    conn: &Connection,
    c: Confirmed,
    outcome: Result<Value, String>,
    now: i64,
) -> Result<(), Error> {
    match outcome {
        Ok(result) => {
            let n = conn.execute(
                "UPDATE pending_actions SET state='sent', error=NULL, resolved_at=?2, result=?3 WHERE id=?1",
                params![c.action.id, now, result.to_string()],
            )?;
            // What the person did with the preview (sent as it was, or edited first) is what she learns from (D73).
            let _ = crate::learn::on_pending_resolved(conn, c.action.id, true, now);
            n
        }
        Err(why) => conn.execute(
            "UPDATE pending_actions SET state='pending', error=?2 WHERE id=?1",
            params![c.action.id, why],
        )?,
    };
    Ok(())
}

/// The person threw the preview away: the ledger learns it (D73).
pub fn discard(conn: &Connection, id: i64, now: i64) -> Result<(), Error> {
    discard_quiet(conn, id, now)?;
    let _ = crate::learn::on_pending_resolved(conn, id, false, now);
    Ok(())
}

/// Ends a waiting preview without it counting as a decision (an edit that cancelled itself out, a merge).
pub fn discard_quiet(conn: &Connection, id: i64, now: i64) -> Result<(), Error> {
    let n = conn.execute(
        "UPDATE pending_actions SET state='discarded', resolved_at=?2 WHERE id=?1 AND state='pending'",
        params![id, now],
    )?;
    if n == 0 {
        get(conn, id)?;
        return Err(Error::Invalid("this action isn't waiting any more".into()));
    }
    Ok(())
}

/// An Inbox item that needs no decision beyond reading it (a revoked token, a service that can't be reached). The
/// same `key` is one item: it is made again only after the human dismissed the last one.
pub fn warn(conn: &Connection, key: &str, title: &str, body: &str, now: i64) -> Result<(), Error> {
    conn.execute(
        "INSERT INTO inbox(kind, key, title, body, actions, state, created_at) VALUES('integration', ?1, ?2, ?3, '[\"dismiss\"]', 'open', ?4)
         ON CONFLICT(key) DO UPDATE SET title=?2, body=?3, state='open', created_at=?4, resolved_at=NULL
         WHERE state <> 'open'",
        params![key, redact(title).text, redact(body).text, now],
    )?;
    Ok(())
}

/// A pending action's Inbox row, so the human meets it where everything else waits: `send` or `discard`.
pub fn mirror_to_inbox(conn: &Connection, action: &Pending, now: i64) -> Result<(), Error> {
    conn.execute(
        "INSERT INTO inbox(kind, key, title, body, actions, state, created_at) VALUES('pending_action', ?1, ?2, ?3, '[\"send\",\"discard\"]', 'open', ?4)
         ON CONFLICT(key) DO NOTHING",
        params![format!("action:{}", action.id), action.title, action.preview, now],
    )?;
    Ok(())
}

pub fn pending_count(conn: &Connection) -> Result<i64, Error> {
    Ok(conn.query_row(
        "SELECT count(*) FROM pending_actions WHERE state='pending'",
        [],
        |r| r.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        crate::db::open_in_memory().unwrap()
    }

    fn new<'a>(dedupe: Option<&'a str>) -> NewPending<'a> {
        NewPending {
            integration: "jira",
            kind: "worklog",
            title: "Log 1 h on AD-1",
            preview: "**AD-1** · 1 h on 2026-11-25",
            payload: json!({"key": "AD-1", "seconds": 3600}),
            created_by: "katniss",
            todo_id: None,
            dedupe,
        }
    }

    #[test]
    fn a_proposal_waits_is_made_once_and_is_sent_once() {
        let c = conn();
        let (id, fresh) = propose(&c, &new(Some("w:AD-1:2026-11-25")), 10).unwrap();
        assert!(fresh);
        assert_eq!(
            propose(&c, &new(Some("w:AD-1:2026-11-25")), 11).unwrap(),
            (id, false)
        );
        assert_eq!(pending_count(&c).unwrap(), 1);
        // Nothing is sent by proposing; confirming claims it, and a second press is refused.
        let first = confirm(&c, id).unwrap();
        assert!(confirm(&c, id).unwrap_err().to_string().contains("already"));
        finish(&c, first, Ok(json!({"id": "9001"})), 20).unwrap();
        assert_eq!(get(&c, id).unwrap().state, "sent");
        assert!(
            confirm(&c, id).is_err(),
            "a sent action can't be sent again"
        );
        // Even a repeated rule doesn't propose the same thing again after it was sent.
        assert_eq!(
            propose(&c, &new(Some("w:AD-1:2026-11-25")), 30).unwrap(),
            (id, false)
        );
    }

    #[test]
    fn a_failed_send_goes_back_to_pending_with_the_reason_and_can_be_discarded() {
        let c = conn();
        let (id, _) = propose(&c, &new(None), 10).unwrap();
        let claimed = confirm(&c, id).unwrap();
        finish(&c, claimed, Err("Jira answered 401".into()), 12).unwrap();
        let p = get(&c, id).unwrap();
        assert_eq!(
            (p.state.as_str(), p.error.as_deref()),
            ("pending", Some("Jira answered 401"))
        );
        discard(&c, id, 13).unwrap();
        assert_eq!(get(&c, id).unwrap().state, "discarded");
        assert!(discard(&c, id, 14).is_err());
    }

    #[test]
    fn selections_and_marks_are_per_integration_and_idempotent() {
        let c = conn();
        select(&c, "slack", "channel", "C1", "#dev", None, 1).unwrap();
        select(&c, "slack", "channel", "C1", "#dev-team", None, 2).unwrap();
        select(&c, "gmail", "label", "INBOX", "Inbox", None, 3).unwrap();
        let s = selected(&c, "slack").unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].label, "#dev-team");
        assert!(unselect(&c, "slack", "channel", "C1").unwrap());
        assert!(selected(&c, "slack").unwrap().is_empty());
        assert_eq!(mark(&c, "slack", "C1").unwrap(), None);
        set_mark(&c, "slack", "C1", "1700000000.000100", 5).unwrap();
        set_error(&c, "slack", "C2", "not in channel").unwrap();
        assert_eq!(
            mark(&c, "slack", "C1").unwrap().as_deref(),
            Some("1700000000.000100")
        );
        assert_eq!(
            health(&c, "slack").unwrap(),
            (Some(5), Some("not in channel".into()))
        );
    }
}
