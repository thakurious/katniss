//! Which of T3's tools Katniss uses, and for what (PLAN A19.1, "tools follow T3"). Every tool T3 offers an outside
//! client is placed here: in the Katniss capabilities that call it (with the argument fields those calls send), or
//! excluded with the reason. [`review`] compares this with a live `tools/list`: a tool T3 added since is news for the
//! Inbox ("T3 has a new ability: …"), not a silent gap; a field Katniss sends that the live schema no longer has, or a
//! newly required field Katniss doesn't send, is reported, and the calls keep working while their fields are there.
//!
//! The names were read from T3's source (`apps/server/src/mcp/toolkits/*/tools.ts` at `d1a1ede5`, those not marked
//! `hiddenFromOutsideClients`) and the schemas from the live server's tools (0.1.14-nightly.20261127.5332), 2026-11-29.
//! The recorded list is `tests/fixtures/t3_tools.json`; re-record it from the live server after a sign-in (spike T1).

use serde_json::Value;

/// Where one of T3's tools stands for Katniss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Katniss calls it: from these capabilities, sending these argument fields.
    Used {
        caps: &'static [&'static str],
        fields: &'static [&'static str],
    },
    /// Not used, and why.
    Excluded(&'static str),
}

const fn used(caps: &'static [&'static str], fields: &'static [&'static str]) -> Place {
    Place::Used { caps, fields }
}

const SETTINGS: &str = "T3's own settings, used in T3's window";

/// Every tool T3 gives an outside client, in T3's toolkit order.
pub const PLACES: &[(&str, Place)] = &[
    // ---- threads
    ("t3_thread_list", used(&["t3_overview", "t3_threads", "reconcile"], &["allProjects", "projectId", "statuses", "settled", "snoozed", "titleContains", "limit", "cursor", "environmentId"])),
    ("t3_thread_search", used(&["t3_threads", "resolve"], &["query", "projectId", "limit", "environmentId"])),
    ("t3_thread_read", used(&["t3_thread", "reconcile"], &["threadId", "view", "limit", "maxCharsPerItem", "environmentId"])),
    ("t3_thread_launch", used(&["t3_start"], &["projectId", "title", "message", "modelSelection", "runtimeMode", "interactionMode", "workspaceStrategy", "outputSchema", "attachments", "clientRequestId", "environmentId"])),
    ("t3_thread_send", used(&["t3_send"], &["threadId", "message", "mode", "freshContext", "outputSchema", "clientRequestId", "environmentId"])),
    ("t3_thread_wait", Place::Excluded("Katniss follows runs through T3's live event stream (API-NOTES §7), never by blocking a call (A19.2)")),
    ("t3_thread_interrupt", used(&["t3_stop"], &["threadId", "reason", "clientRequestId", "environmentId"])),
    ("t3_thread_update", used(&["t3_rename"], &["threadId", "action", "title", "clientRequestId", "environmentId"])),
    ("t3_thread_organize", used(&["t3_organize"], &["threadId", "action", "snoozedUntil", "environmentId"])),
    ("t3_thread_configure", used(&["t3_configure", "t3_thread"], &["threadId", "modelSelection", "environmentId"])),
    ("t3_thread_transfer", Place::Excluded("moving a thread between machines is for when the person links another environment (A19.1)")),
    ("t3_thread_send_attachments", used(&["t3_send"], &["threadId", "attachments", "message"])),
    ("t3_queue", used(&["t3_queue", "t3_queue_change"], &["threadId", "action", "queuedRunId", "text", "beforeRunId", "targetRunId", "limit", "cursor", "environmentId"])),
    ("t3_pending_request", used(&["t3_thread", "t3_answer"], &["threadId", "action", "requestId", "answers", "environmentId"])),
    ("t3_attachment_prepare_upload", used(&["t3_start", "t3_send"], &["upload"])),
    ("t3_attachment_discard", used(&["t3_start", "t3_send"], &["attachmentId"])),
    // ---- projects and worktrees
    ("t3_project_list", used(&["t3_projects", "resolve"], &["limit", "cursor", "environmentId"])),
    ("t3_project_read", used(&["t3_projects"], &["projectId", "environmentId"])),
    ("t3_project_create", used(&["t3_project_add"], &["title", "workspaceRoot", "defaultModelSelection", "environmentId"])),
    ("t3_project_update", used(&["t3_project_change"], &["projectId", "title", "defaultModelSelection", "environmentId"])),
    ("t3_project_delete", used(&["t3_project_remove"], &["projectId", "force", "environmentId"])),
    ("t3_project_clone", used(&["t3_project_add"], &["destinationPath", "repository", "remoteUrl", "environmentId"])),
    ("t3_worktree_list", used(&["t3_thread"], &["threadId", "environmentId"])),
    // ---- models
    ("orchestrator_capabilities", used(&["t3_models", "t3_start", "t3_configure"], &["search", "environmentId"])),
    // ---- pull requests
    ("list_thread_pull_requests", used(&["t3_pr"], &["threadId", "states", "environmentId"])),
    ("pull_request_read", used(&["t3_pr", "t3_pr_merge"], &["number", "repository", "include", "environmentId"])),
    ("pull_request_list", Place::Excluded("lists one thread's repository only; Katniss's own PR memory (list_prs) covers every repository")),
    ("pull_request_create", Place::Excluded("works only from inside the thread; \"open a PR for it\" asks the thread through t3_send")),
    ("pull_request_update", Place::Excluded("editing a PR's text is asked of the thread that owns it, through t3_send")),
    ("pull_request_merge", used(&["t3_pr_merge"], &["number", "repository", "expectedHeadSha", "method", "environmentId"])),
    ("pull_request_review", Place::Excluded("a review is the person's own judgement; Katniss reads reviews, never writes one")),
    ("pull_request_respond", used(&["t3_pr_reply"], &["number", "repository", "body", "reviewThreadId", "resolved", "environmentId"])),
    ("ci_logs", used(&["t3_pr"], &["number", "repository", "check", "tailLines", "environmentId"])),
    ("ci_rerun", used(&["t3_ci_rerun"], &["number", "repository", "check", "environmentId"])),
    ("watch_pull_request", used(&["t3_pr_watch"], &["threadId", "number", "repository", "url", "until", "environmentId"])),
    ("unwatch_pull_request", used(&["t3_pr_watch"], &["threadId", "number", "repository", "url", "environmentId"])),
    ("link_pull_request", Place::Excluded("T3 links a thread's PRs itself when the thread opens them")),
    ("link_pull_requests", Place::Excluded("T3 links a thread's PRs itself when the thread opens them")),
    ("unlink_pull_request", Place::Excluded("T3 links a thread's PRs itself when the thread opens them")),
    ("unlink_pull_requests", Place::Excluded("T3 links a thread's PRs itself when the thread opens them")),
    ("read_pull_request_guide", Place::Excluded("guides are for the coding agents writing PRs, not for Katniss")),
    ("write_pull_request_guides", Place::Excluded("guides are for the coding agents writing PRs, not for Katniss")),
    // ---- issues
    ("link_issue", used(&["t3_issue_link"], &["threadId", "key", "url", "projectId"])),
    ("unlink_issue", used(&["t3_issue_link"], &["threadId", "key", "url", "projectId"])),
    ("list_thread_issues", used(&["t3_thread"], &["threadId"])),
    ("list_issues", Place::Excluded("Katniss's Jira capabilities read issues (A17.2)")),
    ("read_issue", Place::Excluded("Katniss's Jira capabilities read issues (A17.2)")),
    ("create_issue", Place::Excluded("Katniss's Jira capabilities create issues, as one combined preview (A17.2)")),
    ("comment_on_issue", Place::Excluded("Katniss's Jira capabilities comment, as a preview (A17.2)")),
    ("set_issue_state", Place::Excluded("Katniss's Jira capabilities move issues, as a preview (A17.2)")),
    // ---- T3's own features and settings
    ("schedule_task", Place::Excluded("T3's scheduled tasks are T3's feature; Katniss's own tasks watch and act (A18.6); may become a capability later")),
    ("list_scheduled_tasks", Place::Excluded("T3's scheduled tasks are T3's feature; may become a capability later")),
    ("delete_scheduled_task", Place::Excluded("T3's scheduled tasks are T3's feature; may become a capability later")),
    ("run_scheduled_task_now", Place::Excluded("T3's scheduled tasks are T3's feature; may become a capability later")),
    ("t3_workflow", Place::Excluded("workflows come later, with the human (A19.3)")),
    ("t3_workflow_stop", Place::Excluded("workflows come later, with the human (A19.3)")),
    ("t3_environment_read", Place::Excluded("linked machines are off until the human links one (A19.1)")),
    ("t3_environment_links", Place::Excluded("linked machines are off until the human links one (A19.1)")),
    ("t3_environment_link", Place::Excluded(SETTINGS)),
    ("t3_environment_unlink", Place::Excluded(SETTINGS)),
    ("t3_environment_preferences_update", Place::Excluded(SETTINGS)),
    ("t3_mcp_servers_read", Place::Excluded(SETTINGS)),
    ("t3_mcp_server_update", Place::Excluded(SETTINGS)),
    ("t3_theme_read", Place::Excluded(SETTINGS)),
    ("t3_theme_set", Place::Excluded(SETTINGS)),
    ("t3_feedback", Place::Excluded("feedback to T3's makers is the person's, sent from T3 (A19.10)")),
    ("t3_preview_list", Place::Excluded("browser previews belong to the threads that open them")),
    ("t3_preview_close", Place::Excluded("browser previews belong to the threads that open them")),
    ("tool_search", Place::Excluded("T3's way to load deferred tools; Katniss reads the whole list at connect")),
    ("tool_call", Place::Excluded("T3's way to call deferred tools; Katniss calls each tool by name")),
];

pub fn place(tool: &str) -> Option<Place> {
    PLACES.iter().find(|(n, _)| *n == tool).map(|(_, p)| *p)
}

/// What a live `tools/list` says against [`PLACES`].
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Review {
    /// Tools T3 offers that Katniss hasn't placed: Inbox news.
    pub new: Vec<String>,
    /// Tools Katniss uses that T3 no longer offers.
    pub gone: Vec<String>,
    /// `tool: why` for a used tool whose schema no longer takes what Katniss sends.
    pub changed: Vec<String>,
}

impl Review {
    pub fn is_clean(&self) -> bool {
        self.new.is_empty() && self.gone.is_empty() && self.changed.is_empty()
    }
}

/// Compares a `tools/list` result (`{"tools": [{name, inputSchema}, …]}`) with [`PLACES`].
pub fn review(list: &Value) -> Review {
    let tools: Vec<&Value> = list["tools"]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let mut r = Review::default();
    for t in &tools {
        let Some(name) = t["name"].as_str() else {
            continue;
        };
        match place(name) {
            None => r.new.push(name.to_string()),
            Some(Place::Excluded(_)) => {}
            Some(Place::Used { fields, .. }) => {
                let schema = &t["inputSchema"];
                let props = schema["properties"].as_object();
                // A schema without properties tells nothing: trusted.
                if let Some(props) = props {
                    for f in fields {
                        // `environmentId` comes and goes with linked environments; Katniss sends it only when set.
                        if *f != "environmentId" && !props.contains_key(*f) {
                            r.changed.push(format!("{name}: no longer takes {f}"));
                        }
                    }
                }
                for req in schema["required"].as_array().into_iter().flatten() {
                    if let Some(req) = req.as_str() {
                        if !fields.contains(&req) {
                            r.changed.push(format!("{name}: now needs {req}"));
                        }
                    }
                }
            }
        }
    }
    let live: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for (name, p) in PLACES {
        if matches!(p, Place::Used { .. }) && !live.contains(name) {
            r.gone.push((*name).to_string());
        }
    }
    r
}

/// The Katniss capabilities that reach T3 through some tool (for the registry's coverage test).
pub fn capabilities() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = PLACES
        .iter()
        .filter_map(|(_, p)| match p {
            Place::Used { caps, .. } => Some(caps.iter().copied()),
            Place::Excluded(_) => None,
        })
        .flatten()
        .filter(|c| c.starts_with("t3_"))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn recorded() -> Value {
        serde_json::from_str(include_str!("../tests/fixtures/t3_tools.json")).unwrap()
    }

    #[test]
    fn every_tool_t3_offers_is_placed_and_the_recorded_list_is_clean() {
        let r = review(&recorded());
        assert!(r.is_clean(), "{r:?}");
        let mut names: Vec<&str> = PLACES.iter().map(|(n, _)| *n).collect();
        let n = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(n, names.len(), "each tool placed once");
        for (name, p) in PLACES {
            if let Place::Excluded(why) = p {
                assert!(why.len() > 10, "{name} needs a reason");
            }
        }
    }

    #[test]
    fn hidden_thread_only_tools_are_never_placed() {
        // T3 refuses these from outside (`hiddenFromOutsideClients`): placing one would mean relying on it.
        for t in [
            "delegate_task",
            "create_threads",
            "request_secret",
            "html_render",
            "preview_open",
            "device_list",
            "t3_worktree_handoff",
            "t3_worktree_status",
            "t3_submit_output",
            "send_to_user",
            "task_status",
            "task_cancel",
        ] {
            assert!(place(t).is_none(), "{t}");
        }
    }

    #[test]
    fn a_new_tool_a_gone_tool_and_a_changed_schema_are_reported() {
        let mut list = recorded();
        let tools = list["tools"].as_array_mut().unwrap();
        tools.retain(|t| t["name"] != "t3_thread_interrupt");
        tools.push(json!({"name": "t3_thread_fork", "inputSchema": {"type": "object"}}));
        for t in tools.iter_mut() {
            if t["name"] == "t3_thread_send" {
                t["inputSchema"]["properties"]
                    .as_object_mut()
                    .unwrap()
                    .remove("mode");
                t["inputSchema"]["required"] = json!(["threadId", "message", "priority"]);
            }
        }
        let r = review(&list);
        assert_eq!(r.new, vec!["t3_thread_fork"]);
        assert_eq!(r.gone, vec!["t3_thread_interrupt"]);
        assert_eq!(
            r.changed,
            vec![
                "t3_thread_send: no longer takes mode",
                "t3_thread_send: now needs priority"
            ]
        );
    }
}
