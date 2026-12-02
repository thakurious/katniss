//! Full Slack and Jira control (D42): every tool of the human's own `slack-mcp` and `jira-mcp` is something Katniss
//! can do. Katniss starts the server itself and passes the call through; it doesn't reimplement either service, so a
//! tool added to a server later is available here too (and [`class_of`] says how far it reaches).
//!
//! Reads run at once on a *reading* connection whose client may only call read tools. Every other tool is a
//! proposal: [`preview`] renders what it will do, the daemon stores it as a pending action, and only a person's
//! confirmation ([`katniss_core::integrations::Confirmed`]) lets [`send`] start a *writing* connection and call it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::http::Error;
use crate::mcp::McpClient;
use crate::slack_footer as footer;

/// One of the human's MCP servers that Katniss drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Remote {
    Slack,
    Jira,
}

impl Remote {
    pub const ALL: [Remote; 2] = [Remote::Slack, Remote::Jira];

    pub fn name(self) -> &'static str {
        match self {
            Remote::Slack => "slack",
            Remote::Jira => "jira",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Remote::Slack => "Slack",
            Remote::Jira => "Jira",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "slack" => Some(Remote::Slack),
            "jira" => Some(Remote::Jira),
            _ => None,
        }
    }

    /// The tool name prefix every tool of this server has.
    pub fn prefix(self) -> &'static str {
        match self {
            Remote::Slack => "slack_",
            Remote::Jira => "jira_",
        }
    }

    fn who(self) -> &'static str {
        match self {
            Remote::Slack => "Slack",
            Remote::Jira => "Jira",
        }
    }
}

/// How far a tool reaches (A17.2's classes, for these two servers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Reads the service: runs at once.
    Read,
    /// Does something on this machine only (opens the local Jira board): runs at once.
    Local,
    /// Reaches another person or the service: a preview the person confirms.
    Outside,
    /// Deletes or releases: a preview the person confirms, said as such.
    System,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Class::Read => "read",
            Class::Local => "local",
            Class::Outside => "outside",
            Class::System => "system",
        }
    }

    /// Runs without the person's yes.
    pub fn runs_at_once(self) -> bool {
        matches!(self, Class::Read | Class::Local)
    }
}

const SLACK: &[(&str, Class)] = &[
    ("slack_status", Class::Read),
    ("slack_find_user", Class::Read),
    ("slack_list_channels", Class::Read),
    ("slack_conversations", Class::Read),
    ("slack_messages", Class::Read),
    ("slack_replies", Class::Read),
    ("slack_search", Class::Read),
    ("slack_user", Class::Read),
    ("slack_history", Class::Read),
    ("slack_post_message", Class::Outside),
    ("slack_dm", Class::Outside),
    ("slack_upload", Class::Outside),
    // D75: the rest of what the desktop session's token may do (probed 2026-12-02; scheduled messages and the list of the
    // person's own reactions are refused for that token type, so they are not here). Reads first.
    ("slack_get_message", Class::Read),
    ("slack_get_permalink", Class::Read),
    ("slack_get_reactions", Class::Read),
    ("slack_list_pins", Class::Read),
    ("slack_list_saved", Class::Read),
    ("slack_channel_info", Class::Read),
    ("slack_channel_members", Class::Read),
    ("slack_get_profile", Class::Read),
    ("slack_get_presence", Class::Read),
    ("slack_dnd_info", Class::Read),
    ("slack_list_reminders", Class::Read),
    ("slack_list_files", Class::Read),
    ("slack_list_bookmarks", Class::Read),
    ("slack_list_emoji", Class::Read),
    ("slack_list_usergroups", Class::Read),
    ("slack_usergroup_members", Class::Read),
    ("slack_team_info", Class::Read),
    // Changes the person can put back (edit again, react again, unpin, rename back): a preview, at once when they asked (D64).
    ("slack_edit_message", Class::Outside),
    ("slack_add_reaction", Class::Outside),
    ("slack_remove_reaction", Class::Outside),
    ("slack_pin_message", Class::Outside),
    ("slack_unpin_message", Class::Outside),
    ("slack_save_message", Class::Outside),
    ("slack_unsave_message", Class::Outside),
    ("slack_mark_read", Class::Outside),
    ("slack_create_channel", Class::Outside),
    ("slack_join_channel", Class::Outside),
    ("slack_invite_to_channel", Class::Outside),
    ("slack_set_channel_topic", Class::Outside),
    ("slack_set_channel_purpose", Class::Outside),
    ("slack_rename_channel", Class::Outside),
    ("slack_unarchive_channel", Class::Outside),
    ("slack_set_status", Class::Outside),
    ("slack_set_presence", Class::Outside),
    ("slack_snooze", Class::Outside),
    ("slack_end_snooze", Class::Outside),
    ("slack_add_reminder", Class::Outside),
    ("slack_complete_reminder", Class::Outside),
    ("slack_add_bookmark", Class::Outside),
    // What can't be put back, or takes someone out of a place they can't walk back into: always the person's yes, said as such.
    ("slack_delete_message", Class::System),
    ("slack_delete_file", Class::System),
    ("slack_delete_reminder", Class::System),
    ("slack_remove_bookmark", Class::System),
    ("slack_remove_from_channel", Class::System),
    ("slack_leave_channel", Class::System),
    ("slack_archive_channel", Class::System),
];

const JIRA: &[(&str, Class)] = &[
    ("jira_myself", Class::Read),
    ("jira_status", Class::Read),
    ("jira_list_projects", Class::Read),
    ("jira_list_issue_types", Class::Read),
    ("jira_list_statuses", Class::Read),
    ("jira_list_priorities", Class::Read),
    ("jira_search", Class::Read),
    ("jira_my_issues", Class::Read),
    ("jira_get_issue", Class::Read),
    ("jira_list_epics", Class::Read),
    ("jira_get_children", Class::Read),
    ("jira_list_versions", Class::Read),
    ("jira_get_transitions", Class::Read),
    ("jira_list_comments", Class::Read),
    ("jira_list_worklogs", Class::Read),
    ("jira_daily_worklog_budget", Class::Read),
    ("jira_list_sprints", Class::Read),
    ("jira_my_timesheet", Class::Read),
    ("jira_open_board", Class::Local),
    ("jira_create_issue", Class::Outside),
    ("jira_update_issue", Class::Outside),
    ("jira_transition", Class::Outside),
    ("jira_assign", Class::Outside),
    ("jira_add_comment", Class::Outside),
    ("jira_update_comment", Class::Outside),
    ("jira_add_worklog", Class::Outside),
    ("jira_update_worklog", Class::Outside),
    ("jira_set_estimate", Class::Outside),
    ("jira_create_version", Class::Outside),
    ("jira_set_version_driver", Class::Outside),
    ("jira_add_to_sprint", Class::Outside),
    ("jira_add_fix_version", Class::Outside),
    ("jira_link_issues", Class::Outside),
    ("jira_delete_issue", Class::System),
    ("jira_delete_comment", Class::System),
    ("jira_delete_worklog", Class::System),
    ("jira_release_version", Class::System),
];

/// Every tool Katniss has placed, with its class. A tool a server lists that isn't here is treated as `Outside` (it
/// waits for the person) and reported by [`unplaced`], so a new tool is never a silent gap or a silent write.
pub fn known(r: Remote) -> &'static [(&'static str, Class)] {
    match r {
        Remote::Slack => SLACK,
        Remote::Jira => JIRA,
    }
}

/// Tools Katniss has of her own beside a server's (Slack's files: download, read, check), run here and not by the server.
const OWN: &[(&str, Class)] = &[
    (crate::slack_file_tools::DOWNLOAD, Class::Local),
    (crate::slack_file_tools::READ, Class::Read),
    (crate::slack_file_tools::CHECK, Class::Read),
];

pub fn class_of(r: Remote, tool: &str) -> Class {
    let own: &[(&str, Class)] = if r == Remote::Slack { OWN } else { &[] };
    known(r)
        .iter()
        .chain(own.iter())
        .find(|(n, _)| *n == tool)
        .map_or(Class::Outside, |(_, c)| *c)
}

/// The tools a server listed that Katniss hasn't placed.
pub fn unplaced(r: Remote, listed: &[String]) -> Vec<String> {
    listed
        .iter()
        .filter(|t| !known(r).iter().any(|(n, _)| n == t))
        .cloned()
        .collect()
}

fn reads(r: Remote) -> Vec<&'static str> {
    known(r)
        .iter()
        .filter(|(_, c)| c.runs_at_once())
        .map(|(n, _)| *n)
        .collect()
}

/// How to start a server: `program args` (normally `uv run --directory <dir> <name>-server`).
#[derive(Debug, Clone)]
pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
}

impl Launch {
    pub fn uv(uv_bin: &str, server_dir: &Path, server: &str) -> Self {
        Self {
            program: uv_bin.to_string(),
            args: vec![
                "run".into(),
                "--directory".into(),
                server_dir.display().to_string(),
                server.into(),
            ],
        }
    }
}

/// How this machine starts the server, from the configuration.
pub fn launch(
    cfg: &katniss_core::config::Config,
    paths: &katniss_core::paths::Paths,
    r: Remote,
) -> Launch {
    match r {
        Remote::Slack => Launch::uv(
            &cfg.slack.uv_bin,
            &paths.expand(&cfg.slack.server_dir),
            "slack-mcp-server",
        ),
        Remote::Jira => Launch::uv(
            &cfg.jira.uv_bin,
            &paths.expand(&cfg.jira.mcp_dir),
            "jira-mcp-server",
        ),
    }
}

/// Whether the person turned the integration on (nothing is started while it is off).
pub fn enabled(cfg: &katniss_core::config::Config, r: Remote) -> bool {
    match r {
        Remote::Slack => cfg.slack.enabled,
        Remote::Jira => cfg.jira.enabled,
    }
}

/// Whether the person allowed writes to the service (Settings); without it a write isn't even proposed.
pub fn write_back(cfg: &katniss_core::config::Config, r: Remote) -> bool {
    match r {
        Remote::Slack => cfg.slack.write_back,
        Remote::Jira => cfg.jira.write_back,
    }
}

/// The Settings switch to name when writes are off.
pub fn write_switch(r: Remote) -> &'static str {
    match r {
        Remote::Slack => "Slack: offer to post (write-back)",
        Remote::Jira => "Jira: write-back",
    }
}

const TIMEOUT: Duration = Duration::from_secs(60);

/// A connection to one server. `writing` connections are made only by [`send`].
pub struct Conn {
    remote: Remote,
    mcp: McpClient,
}

impl Conn {
    fn start(remote: Remote, launch: &Launch, writing: bool) -> Result<Self, Error> {
        Self::start_with(remote, launch, writing, !writing)
    }

    /// `server_readonly`: Slack's server refuses writes itself too (and then hides its write tools). Jira's has no such
    /// switch, so its guard is the client's allow-list (nothing outside it is sent).
    fn start_with(
        remote: Remote,
        launch: &Launch,
        writing: bool,
        server_readonly: bool,
    ) -> Result<Self, Error> {
        let allowed: Vec<&str> = if writing {
            known(remote).iter().map(|(n, _)| *n).collect()
        } else {
            reads(remote)
        };
        let env: &[(&str, &str)] = match (remote, server_readonly) {
            (Remote::Slack, true) => &[("SLACK_MCP_READONLY", "1")],
            _ => &[],
        };
        Ok(Self {
            remote,
            mcp: McpClient::spawn(
                remote.who(),
                &launch.program,
                &launch.args,
                env,
                &allowed,
                TIMEOUT,
            )?,
        })
    }

    /// A reading connection.
    pub fn reading(remote: Remote, launch: &Launch) -> Result<Self, Error> {
        Self::start(remote, launch, false)
    }

    /// A connection only for listing every tool: the server shows its write tools, and the client still may call
    /// nothing but reads.
    pub fn listing(remote: Remote, launch: &Launch) -> Result<Self, Error> {
        Self::start_with(remote, launch, false, false)
    }

    /// The tools the server lists (name, description, input schema), each with Katniss's class for it. A reading
    /// connection lists every tool of the server (writes included, which it can't call).
    pub fn tools(&mut self) -> Result<Vec<Value>, Error> {
        let listed = self.mcp.tool_defs()?;
        Ok(listed
            .into_iter()
            .filter(|t| {
                t["name"]
                    .as_str()
                    .is_some_and(|n| n.starts_with(self.remote.prefix()))
            })
            .map(|t| {
                let name = t["name"].as_str().unwrap_or_default().to_string();
                let class = class_of(self.remote, &name);
                json!({"name": name, "description": t["description"], "inputSchema": t["inputSchema"],
                       "class": class.name(), "placed": known(self.remote).iter().any(|(n, _)| *n == name)})
            })
            .collect())
    }

    /// Runs a read (or local) tool. Anything else is refused before a byte is sent.
    pub fn read(&mut self, tool: &str, args: &Map<String, Value>) -> Result<Value, Error> {
        if !class_of(self.remote, tool).runs_at_once() {
            return Err(Error::Other(format!(
                "{tool} changes {}: it is a preview the person confirms, not a read",
                self.remote.label()
            )));
        }
        answer(
            self.remote,
            self.mcp.call(tool, Value::Object(args.clone()))?,
        )
    }
}

/// `jira-mcp` answers a failure as `{"error": …}` (with `status_code` and `body` for an HTTP error).
fn answer(remote: Remote, v: Value) -> Result<Value, Error> {
    if let Some(o) = v.as_object() {
        let only_error = o.contains_key("error")
            && o.keys()
                .all(|k| matches!(k.as_str(), "error" | "status_code" | "body" | "ok"));
        if only_error {
            let msg = o["error"].as_str().unwrap_or("failed");
            let code = o.get("status_code").and_then(Value::as_i64);
            return Err(Error::Other(match code {
                Some(c) => format!("{}: {msg} (HTTP {c})", remote.who()),
                None => format!("{}: {msg}", remote.who()),
            }));
        }
    }
    Ok(v)
}

/// Files a Slack upload or DM would send, checked before a preview is made: secret files are never read (§1.6).
pub fn check_files(remote: Remote, args: &Map<String, Value>) -> Result<Vec<PathBuf>, String> {
    if remote != Remote::Slack {
        return Ok(Vec::new());
    }
    let Some(list) = args.get("files").and_then(Value::as_str) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for f in list.split(',').map(str::trim).filter(|f| !f.is_empty()) {
        if katniss_core::redact::is_secret_file(f) {
            return Err(format!(
                "{f} looks like a secret file: Katniss never sends those"
            ));
        }
        out.push(PathBuf::from(f));
    }
    Ok(out)
}

fn s<'a>(a: &'a Map<String, Value>, k: &str) -> &'a str {
    a.get(k).and_then(Value::as_str).unwrap_or("")
}

fn quote(text: &str) -> String {
    text.lines()
        .map(|l| format!("> {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a write will do, for the person to read: a title (one line) and the body (Markdown), exactly what is sent.
pub fn preview(remote: Remote, tool: &str, args: &Map<String, Value>) -> (String, String) {
    let k = s(args, "issue_key");
    let title = match tool {
        "slack_post_message" if !s(args, "thread_ts").is_empty() => {
            format!("Reply in a thread in {}", s(args, "channel"))
        }
        "slack_post_message" => format!("Post in {}", s(args, "channel")),
        "slack_dm" => format!("Message {}", s(args, "user")),
        "slack_upload" => format!("Upload files to {}", s(args, "channel")),
        "slack_edit_message" => format!("Edit a message in {}", s(args, "channel")),
        "slack_delete_message" => format!("Delete a message in {}", s(args, "channel")),
        "slack_add_reaction" => format!(
            "React :{}: in {}",
            s(args, "name").trim_matches(':'),
            s(args, "channel")
        ),
        "slack_remove_reaction" => format!(
            "Take :{}: off a message in {}",
            s(args, "name").trim_matches(':'),
            s(args, "channel")
        ),
        "slack_pin_message" => format!("Pin a message in {}", s(args, "channel")),
        "slack_unpin_message" => format!("Unpin a message in {}", s(args, "channel")),
        "slack_save_message" => "Save a message for later".to_string(),
        "slack_unsave_message" => "Take a message out of your saved items".to_string(),
        "slack_mark_read" => format!("Mark {} as read", s(args, "channel")),
        "slack_create_channel" => format!(
            "Create the {} channel {}",
            if args.get("is_private").and_then(Value::as_bool) == Some(true) {
                "private"
            } else {
                "public"
            },
            s(args, "name")
        ),
        "slack_join_channel" => format!("Join {}", s(args, "channel")),
        "slack_leave_channel" => format!("Leave {}", s(args, "channel")),
        "slack_invite_to_channel" => {
            format!("Add {} to {}", s(args, "users"), s(args, "channel"))
        }
        "slack_remove_from_channel" => {
            format!("Remove {} from {}", s(args, "user"), s(args, "channel"))
        }
        "slack_set_channel_topic" => format!("Set the topic of {}", s(args, "channel")),
        "slack_set_channel_purpose" => format!("Set the purpose of {}", s(args, "channel")),
        "slack_rename_channel" => format!("Rename {} to {}", s(args, "channel"), s(args, "name")),
        "slack_archive_channel" => format!("Archive {}", s(args, "channel")),
        "slack_unarchive_channel" => format!("Bring back {}", s(args, "channel")),
        "slack_set_status" if s(args, "text").is_empty() => "Clear your Slack status".to_string(),
        "slack_set_status" => format!("Set your Slack status: {}", s(args, "text")),
        "slack_set_presence" => format!("Set yourself {} in Slack", s(args, "presence")),
        "slack_snooze" => format!("Snooze Slack for {} minutes", s(args, "minutes")),
        "slack_end_snooze" => "End your Slack snooze".to_string(),
        "slack_add_reminder" => format!("Slack reminder: {}", s(args, "text")),
        "slack_complete_reminder" => "Mark a Slack reminder done".to_string(),
        "slack_delete_reminder" => "Delete a Slack reminder".to_string(),
        "slack_delete_file" => "Delete a file from Slack".to_string(),
        "slack_add_bookmark" => format!("Bookmark {} in {}", s(args, "title"), s(args, "channel")),
        "slack_remove_bookmark" => format!("Remove a bookmark from {}", s(args, "channel")),
        "jira_create_issue" => format!(
            "Create a {} in {}: {}",
            match s(args, "issue_type") {
                "" => "task",
                t => t,
            }
            .to_lowercase(),
            s(args, "project_key"),
            s(args, "summary")
        ),
        "jira_update_issue" => format!("Change {k}"),
        "jira_transition" => format!("Move {k} to {}", s(args, "transition")),
        "jira_assign" => format!(
            "Assign {k} to {}",
            match s(args, "assignee") {
                "" => "nobody",
                a => a,
            }
        ),
        "jira_add_comment" => format!("Comment on {k}"),
        "jira_update_comment" => format!("Edit a comment on {k}"),
        "jira_delete_comment" => format!("Delete a comment on {k}"),
        "jira_add_worklog" => format!("Log {} on {k}", s(args, "time_spent")),
        "jira_update_worklog" => format!("Change a worklog on {k}"),
        "jira_delete_worklog" => format!("Delete a worklog on {k}"),
        "jira_set_estimate" => format!("Change the estimate of {k}"),
        "jira_delete_issue" => format!("Delete {k} for good"),
        "jira_add_to_sprint" => format!(
            "Add {} to {}",
            match args.get("issue_keys") {
                Some(Value::Array(a)) => a
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                Some(Value::String(v)) => v.clone(),
                _ => String::new(),
            },
            s(args, "sprint")
        ),
        "jira_link_issues" => format!(
            "Link {} {} {}",
            s(args, "inward_key"),
            match s(args, "link_type") {
                "" => "relates to",
                t => t,
            },
            s(args, "outward_key")
        ),
        "jira_create_version" => format!(
            "Create version {} in {}",
            s(args, "name"),
            s(args, "project_key")
        ),
        "jira_release_version" => format!(
            "Release {} in {}",
            s(args, "version"),
            s(args, "project_key")
        ),
        "jira_set_version_driver" => format!("Set the driver of {}", s(args, "version")),
        "jira_add_fix_version" => format!("Add {k} to version {}", s(args, "version")),
        other => format!("{}: {other}", remote.label()),
    };
    let mut body = String::new();
    for key in ["text", "body", "description", "comment"] {
        let v = s(args, key);
        if !v.is_empty() {
            body.push_str(&quote(v));
            body.push_str("\n\n");
        }
    }
    let rest: Vec<String> = args
        .iter()
        .filter(|(k, v)| {
            !matches!(k.as_str(), "text" | "body" | "description" | "comment")
                && !v.is_null()
                && v.as_str() != Some("")
        })
        .map(|(k, v)| {
            let v = match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            format!("- **{k}:** {v}")
        })
        .collect();
    body.push_str(&rest.join("\n"));
    if remote == Remote::Slack && footer::carries_footer(tool) && !s(args, "text").is_empty() {
        body.push_str(&format!("\n- **footer:** {}", footer::FOOTER));
    }
    let class = class_of(remote, tool);
    if class == Class::System {
        body.push_str("\n\nThis can't be undone.");
    }
    (title, body.trim().to_string())
}

/// Sends a confirmed write. Only a [`Confirmed`](katniss_core::integrations::Confirmed) action reaches here.
pub fn send(launch: &Launch, c: &katniss_core::integrations::Confirmed) -> Result<Value, String> {
    let remote = Remote::parse(&c.action.integration).ok_or("not a Slack or Jira action")?;
    let tool = c.action.payload["tool"]
        .as_str()
        .ok_or("the action has no tool")?;
    if !tool.starts_with(remote.prefix()) {
        return Err(format!("{tool} isn't a {} tool", remote.label()));
    }
    let args = c.action.payload["args"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    check_files(remote, &args)?;
    let mut conn = Conn::start(remote, launch, true).map_err(|e| e.to_string())?;
    // A message Katniss sends herself carries the footer (as blocks where the server's tool takes them).
    let args = if remote == Remote::Slack && footer::carries_footer(tool) {
        let blocks = conn.mcp.tool_defs().ok().and_then(|defs| {
            defs.iter()
                .find(|t| t["name"] == tool)
                .and_then(|t| footer::blocks_param(&t["inputSchema"]))
        });
        footer::apply(tool, &args, blocks)
    } else {
        args
    };
    let v = conn
        .mcp
        .call(tool, Value::Object(args))
        .map_err(|e| e.to_string())?;
    answer(remote, v).map_err(|e| e.to_string())
}

// ---- the ops (the daemon's `remote_tools`, `remote_read`, `remote_propose`, and `katniss mcp --dry-run`) -----

fn server_of(p: &Map<String, Value>) -> Result<Remote, String> {
    let name = p.get("server").and_then(Value::as_str).unwrap_or("");
    Remote::parse(name).ok_or_else(|| format!("\"server\" must be slack or jira, not {name:?}"))
}

fn tool_of(r: Remote, p: &Map<String, Value>) -> Result<&str, String> {
    let t = p.get("tool").and_then(Value::as_str).unwrap_or("");
    if !t.starts_with(r.prefix()) {
        return Err(format!("{t:?} isn't a {} tool", r.label()));
    }
    Ok(t)
}

/// A write the person asked her for runs at once, spoken or typed (D64): a write Katniss has placed (`Outside`), never a
/// delete or a release (`System`) and never a tool it hasn't placed (an agent's proposal still waits in the Inbox).
pub fn runs_when_asked(p: &Map<String, Value>) -> bool {
    let Ok(r) = server_of(p) else { return false };
    let Ok(tool) = tool_of(r, p) else {
        return false;
    };
    known(r)
        .iter()
        .any(|(n, c)| *n == tool && *c == Class::Outside)
}

fn args_of(p: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    match p.get("args") {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(o)) => Ok(o.clone()),
        Some(_) => Err("\"args\" must be an object".into()),
    }
}

fn on(cfg: &katniss_core::config::Config, r: Remote) -> Result<(), String> {
    if enabled(cfg, r) {
        Ok(())
    } else {
        Err(format!(
            "{} is off: switch it on in Agents and integrations first",
            r.label()
        ))
    }
}

type Cache = std::sync::Mutex<std::collections::HashMap<String, Vec<Value>>>;
fn cache() -> &'static Cache {
    static C: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

/// `remote_tools {server}`: every tool the server lists, with its class. Listed once per launch, then remembered.
pub fn op_tools(
    cfg: &katniss_core::config::Config,
    paths: &katniss_core::paths::Paths,
    p: &Map<String, Value>,
) -> Result<Value, String> {
    let r = server_of(p)?;
    on(cfg, r)?;
    let l = launch(cfg, paths, r);
    let key = format!("{} {}", l.program, l.args.join(" "));
    let hit = cache().lock().ok().and_then(|c| c.get(&key).cloned());
    let tools = match hit {
        Some(t) => t,
        None => {
            let t = Conn::listing(r, &l)
                .and_then(|mut c| c.tools())
                .map_err(|e| e.to_string())?;
            if let Ok(mut c) = cache().lock() {
                c.insert(key, t.clone());
            }
            t
        }
    };
    let mut tools = tools;
    if r == Remote::Slack {
        tools.extend(crate::slack_file_tools::descriptors());
    }
    Ok(json!({"server": r.name(), "tools": tools, "write_back": write_back(cfg, r)}))
}

/// `remote_read {server, tool, args}`: runs a read (or local) tool live.
pub fn op_read(
    cfg: &katniss_core::config::Config,
    paths: &katniss_core::paths::Paths,
    p: &Map<String, Value>,
) -> Result<Value, String> {
    let r = server_of(p)?;
    on(cfg, r)?;
    let tool = tool_of(r, p)?;
    let args = args_of(p)?;
    if !class_of(r, tool).runs_at_once() {
        return Err(format!(
            "{tool} changes {}: ask for it as a preview (remote_propose), the person confirms it",
            r.label()
        ));
    }
    if r == Remote::Slack && crate::slack_file_tools::is_own(tool) {
        return crate::slack_file_tools::run(cfg, paths, tool, &args);
    }
    let mut c = Conn::reading(r, &launch(cfg, paths, r)).map_err(|e| e.to_string())?;
    let mut v = c.read(tool, &args).map_err(|e| e.to_string())?;
    drop(c);
    if r == Remote::Slack && ENRICHED.contains(&tool) {
        // Files and rich blocks (tables, lists) of the messages, with the same Slack session; the plain answer is kept
        // if this fails, with the reason beside it.
        let files = crate::slack_files::Files::new(cfg, paths);
        if let Err(e) = crate::slack_files::enrich_read(&files, tool, &args, &mut v) {
            match v.as_object_mut() {
                Some(o) => {
                    o.insert("rich_error".into(), json!(e));
                }
                None => eprintln!("katniss: Slack files and blocks not read: {e}"),
            }
        }
    }
    Ok(v)
}

/// The Slack reads whose messages can carry files and rich blocks.
const ENRICHED: &[&str] = &[
    "slack_history",
    "slack_messages",
    "slack_replies",
    "slack_search",
];

/// Arguments in the form the server takes, so the preview shows what will be sent: a Jira worklog's `started` is
/// `2026-11-30T11:02:00.000+0530`; a time without milliseconds or an offset (as the model writes it, read in the
/// person's timezone) failed at Jira (2026-11-30: "Invalid date format").
fn normalize(r: Remote, tool: &str, args: &mut Map<String, Value>, tz: chrono_tz::Tz) {
    if r != Remote::Jira || !matches!(tool, "jira_add_worklog" | "jira_update_worklog") {
        return;
    }
    let Some(raw) = args.get("started").and_then(Value::as_str) else {
        return;
    };
    if let Some(fixed) = jira_time(raw, tz) {
        args.insert("started".into(), json!(fixed));
    }
}

/// A time as Jira's worklogs take it (`%Y-%m-%dT%H:%M:%S.000%z`): from one with an offset, or a local one in `tz`.
fn jira_time(raw: &str, tz: chrono_tz::Tz) -> Option<String> {
    use chrono::{DateTime, NaiveDateTime, TimeZone};
    const OUT: &str = "%Y-%m-%dT%H:%M:%S%.3f%z";
    let t = raw.trim();
    for f in [
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%dT%H:%M%z",
    ] {
        if let Ok(d) = DateTime::parse_from_str(t, f) {
            return Some(d.format(OUT).to_string());
        }
    }
    if let Ok(d) = DateTime::parse_from_rfc3339(t) {
        return Some(d.format(OUT).to_string());
    }
    for f in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(n) = NaiveDateTime::parse_from_str(t, f) {
            return tz
                .from_local_datetime(&n)
                .earliest()
                .map(|d| d.format(OUT).to_string());
        }
    }
    None
}

/// `remote_propose {server, tool, args, created_by?, dry_run?}`: a write becomes a pending action that waits for the
/// person's yes; with `dry_run` (or no database) only the preview is returned and nothing is stored.
pub fn op_propose(
    cfg: &katniss_core::config::Config,
    conn: Option<&rusqlite::Connection>,
    p: &Map<String, Value>,
    day: &str,
    now: i64,
) -> Result<Value, String> {
    use katniss_core::integrations as integ;
    let r = server_of(p)?;
    on(cfg, r)?;
    let tool = tool_of(r, p)?;
    let args = args_of(p)?;
    let class = class_of(r, tool);
    if class.runs_at_once() {
        return Err(format!("{tool} only reads: call it with remote_read"));
    }
    if !write_back(cfg, r) {
        return Err(format!(
            "writing to {} is off: the person can switch on \"{}\" in Agents and integrations",
            r.label(),
            write_switch(r)
        ));
    }
    check_files(r, &args)?;
    let mut args = args;
    if let Ok(tz) = cfg.timezone() {
        normalize(r, tool, &mut args, tz);
    }
    let (title, body) = preview(r, tool, &args);
    let dry = p.get("dry_run").and_then(Value::as_bool) == Some(true);
    let Some(conn) = conn.filter(|_| !dry) else {
        return Ok(
            json!({"dry_run": true, "server": r.name(), "tool": tool, "class": class.name(),
                         "title": title, "preview": body, "args": args,
                         "status": "dry run: nothing was stored or sent"}),
        );
    };
    let payload = json!({"tool": tool, "args": args});
    // The same write asked twice on one day is one proposal (an agent's retry, a repeated request).
    let digest = {
        use sha2::{Digest, Sha256};
        let h = Sha256::digest(payload.to_string().as_bytes());
        h.iter()
            .take(12)
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let dedupe = format!("remote:{}:{day}:{digest}", r.name());
    let by = p
        .get("created_by")
        .and_then(Value::as_str)
        .unwrap_or("katniss-panel");
    let (id, new) = integ::propose(
        conn,
        &integ::NewPending {
            integration: r.name(),
            kind: "remote_call",
            title: &title,
            preview: &body,
            payload,
            created_by: by,
            todo_id: None,
            dedupe: Some(&dedupe),
        },
        now,
    )
    .map_err(|e| e.to_string())?;
    if new {
        let a = integ::get(conn, id).map_err(|e| e.to_string())?;
        integ::mirror_to_inbox(conn, &a, now).map_err(|e| e.to_string())?;
    }
    Ok(
        json!({"action": id, "new": new, "class": class.name(), "title": title, "preview": body,
              "status": "waiting for the person's confirmation: nothing has been sent"}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worklog_s_start_is_sent_as_jira_takes_it() {
        let tz: chrono_tz::Tz = "Asia/Kolkata".parse().unwrap();
        for (given, want) in [
            ("2026-11-30T11:02:00", "2026-11-30T11:02:00.000+0530"),
            ("2026-11-30T11:02", "2026-11-30T11:02:00.000+0530"),
            ("2026-11-30 11:02", "2026-11-30T11:02:00.000+0530"),
            (
                "2026-11-30T11:02:00.000+0530",
                "2026-11-30T11:02:00.000+0530",
            ),
            ("2026-11-30T05:32:00Z", "2026-11-30T05:32:00.000+0000"),
            ("2026-11-30T11:02:00+05:30", "2026-11-30T11:02:00.000+0530"),
        ] {
            assert_eq!(jira_time(given, tz).as_deref(), Some(want), "{given}");
        }
        assert_eq!(
            jira_time("this morning", tz),
            None,
            "left for the server to refuse"
        );
        let mut a =
            obj(json!({"issue_key": "AD-1", "time_spent": "1h", "started": "2026-11-30T11:02:00"}));
        normalize(Remote::Jira, "jira_add_worklog", &mut a, tz);
        assert_eq!(a["started"], "2026-11-30T11:02:00.000+0530");
        let mut b = obj(json!({"text": "2026-11-30T11:02:00", "started": "2026-11-30T11:02:00"}));
        normalize(Remote::Slack, "slack_post_message", &mut b, tz);
        assert_eq!(b["started"], "2026-11-30T11:02:00", "only Jira's worklogs");
    }

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn every_real_tool_is_placed_and_nothing_unknown_runs_at_once() {
        let fixture: Value =
            serde_json::from_str(include_str!("../tests/fixtures/remote_tools.json")).unwrap();
        for r in Remote::ALL {
            let listed: Vec<String> = fixture[r.name()]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["name"].as_str().unwrap().to_string())
                .collect();
            assert_eq!(
                unplaced(r, &listed),
                Vec::<String>::new(),
                "{} lists tools Katniss hasn't placed",
                r.label()
            );
            for (name, _) in known(r) {
                assert!(
                    listed.iter().any(|l| l == name),
                    "{name} is placed but the server doesn't list it"
                );
            }
        }
        assert_eq!(
            class_of(Remote::Jira, "jira_wipe_everything"),
            Class::Outside
        );
        assert!(!class_of(Remote::Slack, "slack_new_thing").runs_at_once());
    }

    #[test]
    fn deletes_and_releases_are_system_and_said_so() {
        for t in [
            "jira_delete_issue",
            "jira_delete_comment",
            "jira_delete_worklog",
            "jira_release_version",
        ] {
            assert_eq!(class_of(Remote::Jira, t), Class::System, "{t}");
        }
        let (title, body) = preview(
            Remote::Jira,
            "jira_delete_issue",
            &obj(json!({"issue_key": "AD-9"})),
        );
        assert_eq!(title, "Delete AD-9 for good");
        assert!(body.ends_with("This can't be undone."));
    }

    #[test]
    fn a_preview_shows_exactly_what_is_sent() {
        let (title, body) = preview(
            Remote::Jira,
            "jira_create_issue",
            &obj(
                json!({"project_key": "AD", "summary": "Fix service fee", "issue_type": "Story",
                        "description": "Line one\nLine two", "labels": ["slack"], "assignee": null}),
            ),
        );
        assert_eq!(title, "Create a story in AD: Fix service fee");
        assert!(body.starts_with("> Line one\n> Line two"), "{body}");
        assert!(body.contains("- **labels:** [\"slack\"]"), "{body}");
        assert!(!body.contains("assignee"), "nulls are left out: {body}");
        let (title, _) = preview(
            Remote::Jira,
            "jira_add_to_sprint",
            &obj(
                json!({"project_key": "AD", "sprint": "AD Sprint 10", "issue_keys": ["AD-1", "AD-2"]}),
            ),
        );
        assert_eq!(title, "Add AD-1, AD-2 to AD Sprint 10");
        let (title, body) = preview(
            Remote::Slack,
            "slack_dm",
            &obj(json!({"user": "Jazer", "text": "hi"})),
        );
        assert_eq!(
            (title.as_str(), body.as_str()),
            (
                "Message Jazer",
                "> hi\n\n- **user:** Jazer\n- **footer:** Automated response by Katniss"
            )
        );
    }

    #[test]
    fn secret_files_are_never_uploaded() {
        let a = obj(json!({"channel": "C1", "files": "/home/me/notes.md, /home/me/.env"}));
        assert!(check_files(Remote::Slack, &a).unwrap_err().contains(".env"));
        let ok = obj(json!({"channel": "C1", "files": "/home/me/shot.png"}));
        assert_eq!(check_files(Remote::Slack, &ok).unwrap().len(), 1);
    }

    #[test]
    fn a_jira_error_document_is_an_error() {
        let e = answer(
            Remote::Jira,
            json!({"error": "Issue does not exist", "status_code": 404, "body": "{}"}),
        )
        .unwrap_err();
        assert!(
            e.to_string().contains("Issue does not exist (HTTP 404)"),
            "{e}"
        );
        assert!(answer(Remote::Jira, json!({"key": "AD-1", "error": null})).is_ok());
    }
}
