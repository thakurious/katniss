//! The undo of what she changed (A17.1, `docs/VOICE.md` V6): a local change she made runs at once and is shown with
//! Undo for 30 seconds. The undo is worked out when the change runs on her connection: what the op takes back, and for a
//! status the value it had before (read just before the change).
//!
//! Recipes: `todo_status` puts the old status back; `todo_add` drops the new todo (not an existing one it found);
//! `time_start` and `time_add` delete the entry they made; the panel's `timer_start` cancels the timer. Other local
//! changes are said as done without an Undo (their capability names how to undo them by asking her).

use katniss_core::capabilities::Target;
use serde_json::{json, Map, Value};

use crate::state::Daemon;

/// How long the Undo is offered.
pub const WINDOW_SECS: u64 = 30;

#[derive(Debug, Clone, PartialEq)]
pub struct Undo {
    pub target: Target,
    pub op: String,
    pub params: Value,
    /// What it undoes, as she would say it ("the todo back to open").
    pub label: String,
}

/// What must be read before `op` runs for its undo to be known.
pub fn before(d: &Daemon, target: Target, op: &str, p: &Map<String, Value>) -> Option<Value> {
    match (target, op) {
        (Target::Katniss, "todo_status") => {
            let id = p.get("todo").and_then(Value::as_i64)?;
            let t = katniss_core::todos::get(&d.db(), id).ok()?;
            Some(json!(t.status))
        }
        _ => None,
    }
}

/// The undo of a change that ran: `reply` is the op's answer, `before` what [`before`] read.
pub fn recipe(
    target: Target,
    op: &str,
    p: &Map<String, Value>,
    reply: &Value,
    before: Option<&Value>,
) -> Option<Undo> {
    let undo = |target, op: &str, params, label: &str| {
        Some(Undo {
            target,
            op: op.into(),
            params,
            label: label.into(),
        })
    };
    match (target, op) {
        (Target::Katniss, "todo_status") => {
            let was = before?.as_str()?;
            let id = p.get("todo").and_then(Value::as_i64)?;
            let now = p.get("status").and_then(Value::as_str)?;
            if was == now {
                return None;
            }
            undo(
                target,
                "todo_status",
                json!({"todo": id, "status": was}),
                &format!("the todo back to {was}"),
            )
        }
        (Target::Katniss, "task_watch") if reply["created"] == json!(true) => {
            let id = reply["task"].as_i64()?;
            undo(
                target,
                "task_cancel",
                json!({"task": id}),
                "the watch dropped",
            )
        }
        (Target::Katniss, "task_cancel") if reply["state"] == "cancelled" => {
            let id = reply["task"].as_i64()?;
            undo(
                target,
                "task_cancel",
                json!({"task": id, "restore": true}),
                "the watch back on",
            )
        }
        (Target::Katniss, "task_snooze") => {
            let id = reply["task"].as_i64()?;
            undo(
                target,
                "task_snooze",
                json!({"task": id, "until": "now"}),
                "the snooze lifted",
            )
        }
        (Target::Katniss, "quiet_set") => {
            let id = reply["quiet"].as_i64()?;
            undo(
                target,
                "quiet_set",
                json!({"clear": id}),
                "the quiet rule removed",
            )
        }
        (Target::Katniss, "draft_start") => {
            let id = reply["task"].as_i64()?;
            undo(
                target,
                "task_cancel",
                json!({"task": id}),
                "the draft dropped",
            )
        }
        (Target::Katniss, "draft_change") => {
            let id = reply["task"].as_i64()?;
            let was = reply["before"].as_str()?;
            undo(
                target,
                "draft_change",
                json!({"task": id, "op": "set", "text": was}),
                "the draft as it was",
            )
        }
        (Target::Katniss, "todo_add") => {
            if reply["created"] == json!(false) {
                return None; // it found the same open todo: nothing new to take back
            }
            let id = reply["todo"]["todo"].as_i64()?;
            undo(
                target,
                "todo_status",
                json!({"todo": id, "status": "dropped"}),
                "the new todo dropped",
            )
        }
        (Target::Katniss, "time_start" | "time_add") => {
            let id = reply["entry"]["entry"].as_i64()?;
            undo(
                target,
                "time_delete",
                json!({"entry": id}),
                "the time entry deleted",
            )
        }
        (Target::Panel, "timer_start") => {
            let id = reply["timer_id"]
                .as_i64()
                .or_else(|| reply["timer"]["id"].as_i64())
                .or_else(|| reply["id"].as_i64())?;
            undo(
                target,
                "timer_cancel",
                json!({"timer_id": id}),
                "the timer cancelled",
            )
        }
        // The director's local changes (A22.5) say their own inverse, one of these ops.
        (
            Target::Katniss,
            "remember" | "forget" | "machine_set" | "topic_rename" | "skill_save" | "skill_remove"
            | "learn",
        ) => {
            let u = &reply["undo"];
            let inverse = u["op"].as_str().filter(|o| {
                matches!(
                    *o,
                    "remember"
                        | "forget"
                        | "machine_set"
                        | "topic_rename"
                        | "skill_save"
                        | "skill_remove"
                        | "learn"
                )
            })?;
            undo(
                target,
                inverse,
                u["params"].clone(),
                u["label"].as_str().unwrap_or("the change taken back"),
            )
        }
        // T3's local changes (A19.3) read what they change and say their own inverse in the reply.
        (Target::Katniss, op) if op.starts_with("t3_") => {
            let u = &reply["undo"];
            let inverse = u["op"].as_str().filter(|o| o.starts_with("t3_"))?;
            undo(
                target,
                inverse,
                u["params"].clone(),
                u["label"].as_str().unwrap_or("the change taken back"),
            )
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn each_recipe_takes_back_exactly_what_ran() {
        let u = recipe(
            Target::Katniss,
            "todo_status",
            &m(json!({"todo": 7, "status": "done"})),
            &json!({}),
            Some(&json!("suggested")),
        )
        .unwrap();
        assert_eq!(
            (u.op.as_str(), u.params.clone()),
            ("todo_status", json!({"todo": 7, "status": "suggested"}))
        );
        assert_eq!(
            recipe(
                Target::Katniss,
                "todo_status",
                &m(json!({"todo": 7, "status": "done"})),
                &json!({}),
                Some(&json!("done"))
            ),
            None,
            "no change, no undo"
        );
        let added = json!({"todo": {"todo": 12}, "created": true});
        assert_eq!(
            recipe(
                Target::Katniss,
                "todo_add",
                &m(json!({"text": "x"})),
                &added,
                None
            )
            .unwrap()
            .params,
            json!({"todo": 12, "status": "dropped"})
        );
        let found = json!({"todo": {"todo": 12}, "created": false});
        assert_eq!(
            recipe(Target::Katniss, "todo_add", &m(json!({})), &found, None),
            None,
            "an existing todo is not dropped"
        );
        let entry = json!({"entry": {"entry": 40}});
        assert_eq!(
            recipe(Target::Katniss, "time_add", &m(json!({})), &entry, None)
                .unwrap()
                .op,
            "time_delete"
        );
        assert_eq!(
            recipe(
                Target::Panel,
                "timer_start",
                &m(json!({})),
                &json!({"timer_id": 3}),
                None
            )
            .unwrap()
            .params,
            json!({"timer_id": 3})
        );
        assert_eq!(
            recipe(Target::Katniss, "time_stop", &m(json!({})), &entry, None),
            None
        );
    }
}
