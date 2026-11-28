//! What an agent's connection may do (A8). `katniss mcp` says `scope: "agent"` in its `hello`; from then on this
//! connection can call only the ops below. It can read everything Katniss stores, change Katniss's own data and ask
//! for previews when `[mcp] allow_writes` is on, and drive recordings when `allow_recording` is on. It can never
//! confirm or discard a pending action, resolve an Inbox item, change a setting, read or change a sign-in, purge, or
//! run jobs, whatever the configuration says. Whoever speaks the socket as the same user could claim another scope:
//! this is the guard for the path agents are given (the MCP), not a defence against the person's own programs.

use katniss_core::config::Config;

use crate::state::Daemon;

#[derive(Debug, PartialEq, Eq)]
pub enum Class {
    Read,
    Write,
    Record,
}

/// The ops an agent connection may call, by class. Everything else is refused.
pub fn class_of(op: &str) -> Option<Class> {
    Some(match op {
        "hello"
        | "status"
        | "projects_list"
        | "days_list"
        | "search"
        | "memory_list"
        | "entity_get"
        | "inbox_list"
        | "todo_list"
        | "todo_get"
        | "meeting_list"
        | "meeting_get"
        | "people_list"
        | "meeting_live"
        | "time_running"
        | "time_day"
        | "pending_list"
        | "integrations_status"
        | "mail_list"
        | "features_list"
        | "day_get"
        | "project_context"
        | "activity"
        | "slack_followed"
        | "slack_search"
        | "slack_thread"
        | "mail_search"
        | "mail_thread"
        | "session_turns"
        | "commits_list"
        | "prs_list"
        | "jira_issues"
        | "jira_issue"
        | "jira_options"
        | "settings_list"
        | "usage"
        | "doctor"
        | "resolve"
        | "remote_tools"
        | "remote_read" => Class::Read,
        "todo_add" | "todo_update" | "todo_status" | "todo_snooze" | "time_start" | "time_stop"
        | "time_add" | "time_update" | "time_delete" | "mail_compose" | "jira_comment"
        | "jira_issue_edit" | "jira_move" | "remote_propose" => Class::Write,
        "meeting_start" | "meeting_stop" | "meeting_mark" | "meeting_resume" => Class::Record,
        _ => return None,
    })
}

/// `Ok` when an agent connection may call `op` now; `Err` is the reason, in words the agent can pass on.
pub fn gate(d: &Daemon, op: &str) -> Result<(), String> {
    let config = katniss_core::settings::load(&d.paths).unwrap_or_else(|_| Config::default());
    check(&config, op)
}

pub fn check(config: &Config, op: &str) -> Result<(), String> {
    match class_of(op) {
        Some(Class::Read) => Ok(()),
        Some(Class::Write) if config.mcp.allow_writes => Ok(()),
        Some(Class::Write) => Err("the person has switched off agent writes (Agents and integrations: \"Agents may change todos, timers and time entries\")".into()),
        Some(Class::Record) if config.mcp.allow_recording => Ok(()),
        Some(Class::Record) => Err("recording a call is the person's to start: they haven't allowed agents to".into()),
        None => Err(format!("agents can't do {op:?}: sending, confirming, settings and sign-ins are only for the person")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_reads_and_asks_but_never_confirms_or_changes_settings() {
        let mut c = Config::default();
        for op in [
            "search",
            "todo_list",
            "slack_search",
            "mail_search",
            "pending_list",
            "settings_list",
            "remote_tools",
            "remote_read",
        ] {
            assert!(check(&c, op).is_ok(), "{op}");
        }
        for op in [
            "todo_add",
            "mail_compose",
            "jira_comment",
            "time_start",
            "remote_propose",
        ] {
            assert!(check(&c, op).is_ok(), "{op} is allowed while writes are on");
        }
        assert!(
            check(&c, "meeting_start").is_err(),
            "recording is off by default"
        );
        for op in [
            "pending_confirm",
            "pending_discard",
            "inbox_resolve",
            "settings_set",
            "integration_purge",
            "integration_select",
            "integration_sync",
            "gmail_connect",
            "agent_test",
            "day_close",
            "backfill_start",
            "jobs_retry",
            "meeting_do",
            "projects_exclude",
            "ask",
            // Change with AI is the person's: it spends their subscription and its ↵ sends to Jira.
            "act_info",
            "act_plan",
            "act_apply",
            "act_discard",
            // Social (A15): agents will only draft (D25); connecting, sending, retrying and deleting are the person's.
            "social_app",
            "social_connect",
            "social_disconnect",
            "social_project_public",
            "post_create",
            "post_edit",
            "post_retry",
            "post_resolve",
            "post_delete",
            // The file names in the person's media folders stay with the person's own screens.
            "social_media",
            "subscribe",
            "no_such_op",
        ] {
            assert!(
                check(&c, op).unwrap_err().contains("only for the person"),
                "{op}"
            );
        }
        c.mcp.allow_writes = false;
        assert!(check(&c, "todo_add").unwrap_err().contains("switched off"));
        assert!(check(&c, "mail_compose").is_err());
        assert!(check(&c, "todo_list").is_ok(), "reading stays");
        c.mcp.allow_recording = true;
        assert!(check(&c, "meeting_start").is_ok());
    }
}
