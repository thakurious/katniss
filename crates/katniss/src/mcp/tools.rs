//! The tools of `katniss mcp` (A8): one entry per thing an agent can read or ask Katniss to do. Each is a JSON Schema
//! with `additionalProperties: false`, a class (read, write, record) and a function that turns the arguments into
//! calls to the daemon. Descriptions are written for a model that has never heard of Katniss.

use serde_json::{json, Map, Value};

/// How far an agent's call reaches. The daemon enforces it too (`katnissd/src/agent.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Reads what Katniss stored.
    Read,
    /// Changes Katniss's own data, or makes a preview that waits for the person's ↵.
    Write,
    /// Starts or stops a recording.
    Record,
}

/// Where tool calls go. The real one is the daemon's socket; tests use a fake.
pub trait Backend {
    fn call(&mut self, op: &str, params: Value) -> Result<Value, String>;
    /// Who the agent is (its MCP client name), for the author of any preview it makes.
    fn client(&mut self, _name: &str) {}
}

type Run =
    Box<dyn Fn(&mut dyn Backend, &Map<String, Value>) -> Result<Value, String> + Send + Sync>;

pub struct Tool {
    pub name: &'static str,
    pub title: &'static str,
    pub description: String,
    pub schema: Value,
    pub class: Class,
    pub run: Run,
}

// ---- schema building -----------------------------------------------------------------------------------------

fn text(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}
fn int(desc: &str) -> Value {
    json!({"type": "integer", "description": desc})
}
fn flag(desc: &str) -> Value {
    json!({"type": "boolean", "description": desc})
}
fn pick(options: &[&str], desc: &str) -> Value {
    json!({"type": "string", "enum": options, "description": desc})
}
fn limit(max: i64) -> Value {
    json!({"type": "integer", "minimum": 1, "maximum": max, "description": format!("How many to return (at most {max}).")})
}
fn object(props: Vec<(&str, Value)>, required: &[&str]) -> Value {
    let properties: Map<String, Value> =
        props.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

const DAY: &str = "A day: YYYY-MM-DD, today, yesterday, or a phrase like fri or -3d.";

/// A tool that makes one daemon call with its arguments (renamed where the daemon says it differently).
fn op(
    name: &'static str,
    title: &'static str,
    description: &str,
    schema: Value,
    class: Class,
    daemon_op: &'static str,
    rename: &'static [(&'static str, &'static str)],
) -> Tool {
    Tool {
        name,
        title,
        description: description.to_string(),
        schema,
        class,
        run: Box::new(move |b, args| {
            let mut p = Map::new();
            for (k, v) in args {
                let to = rename
                    .iter()
                    .find(|(from, _)| from == k)
                    .map_or(k.as_str(), |(_, to)| *to);
                p.insert(to.to_string(), v.clone());
            }
            b.call(daemon_op, Value::Object(p))
        }),
    }
}

fn custom(
    name: &'static str,
    title: &'static str,
    description: &str,
    schema: Value,
    class: Class,
    f: impl Fn(&mut dyn Backend, &Map<String, Value>) -> Result<Value, String> + Send + Sync + 'static,
) -> Tool {
    Tool {
        name,
        title,
        description: description.to_string(),
        schema,
        class,
        run: Box::new(f),
    }
}

/// Every tool of the human's own `slack-mcp` and `jira-mcp` (D42), as the daemon lists them: reads run live, every other
/// tool makes a preview that waits for the person. A server that is off or can't start adds nothing (and no error: the
/// rest of Katniss still works). Names are the servers' own (`slack_messages`, `jira_create_issue`); one that clashes with
/// a Katniss tool is left out.
pub fn remote(backend: &mut dyn Backend, taken: &[&str]) -> Vec<Tool> {
    let mut out = Vec::new();
    for server in ["slack", "jira"] {
        let Ok(r) = backend.call("remote_tools", json!({"server": server})) else {
            continue;
        };
        let label = if server == "slack" { "Slack" } else { "Jira" };
        for t in r["tools"].as_array().cloned().unwrap_or_default() {
            let Some(name) = t["name"].as_str() else {
                continue;
            };
            if taken.contains(&name) || out.iter().any(|o: &Tool| o.name == name) {
                continue;
            }
            let class = t["class"].as_str().unwrap_or("outside");
            let reads = matches!(class, "read" | "local");
            let what = t["description"].as_str().unwrap_or("").trim();
            let description = if reads {
                format!("{label}, live: {what}")
            } else {
                format!(
                    "{label}: {what} NOTHING IS SENT: this makes a preview that waits for the person's confirmation{}.",
                    if class == "system" { " (it can't be undone, and the preview says so)" } else { "" }
                )
            };
            let name: &'static str = Box::leak(name.to_string().into_boxed_str());
            let title: &'static str = Box::leak(
                format!(
                    "{label}: {}",
                    name.trim_start_matches(&format!("{server}_"))
                        .replace('_', " ")
                )
                .into_boxed_str(),
            );
            let schema = match &t["inputSchema"] {
                Value::Object(o) => Value::Object(o.clone()),
                _ => object(vec![], &[]),
            };
            let op = if reads {
                "remote_read"
            } else {
                "remote_propose"
            };
            out.push(Tool {
                name,
                title,
                description,
                schema,
                class: if reads { Class::Read } else { Class::Write },
                run: Box::new(move |b, args| {
                    let r = b.call(op, json!({"server": server, "tool": name, "args": args}))?;
                    if reads {
                        return Ok(r);
                    }
                    Ok(ran_or(r, |r| json!({"status": r["status"], "preview_id": r["action"], "title": r["title"],
                              "preview": r["preview"], "class": r["class"], "dry_run": r["dry_run"]})))
                }),
            });
        }
    }
    out
}

/// A preview's reply as she reads it, unless it already ran (typed in text mode, D58): then what came of it.
fn ran_or(r: Value, preview: impl FnOnce(&Value) -> Value) -> Value {
    if r.get("done").is_some() && r.get("results").is_some() {
        r
    } else {
        preview(&r)
    }
}

/// Every tool, in the order a client lists them.
pub fn all() -> Vec<Tool> {
    use Class::*;
    let none = || object(vec![], &[]);
    vec![
        // ---- what the person worked on -------------------------------------------------------------------------
        op("find_by_name", "Find what the person named",
            "Turn a name or a description the person said (\"the authentication task\", \"Jazer\", \"AD 12\", \"the design channel\", \"yesterday's planning call\") into the things already known, best first, each with its kind, the id other tools take, its state and why it matched. Covers todos of every state (suggested included), Jira issues, people from meetings, followed Slack channels and people, projects, features and meetings. Names also match by sound, so a misheard name still finds the person. When two candidates are close, ask the person which one.",
            object(vec![("text", text("What the person said, as they said it.")), ("kinds", json!({"type": "array", "items": {"type": "string", "enum": ["todo", "jira", "person", "slack", "project", "feature", "meeting"]}, "description": "Only these kinds of thing."})), ("limit", limit(50))], &["text"]),
            Read, "resolve", &[]),
        op("search_memory", "Search the person's work history",
            "Search everything remembered about the person's work: coding-agent sessions (Claude Code, Codex, opencode, Cursor), commits, pull requests, meeting notes and todos. Matches by keywords and meaning. Use it to answer \"what did I decide about X\", \"when did I change Y\" or \"who asked for Z\". Each hit has a kind and id: pass them to get_entity for the full text.",
            object(vec![
                ("query", text("What to look for, in plain words.")),
                ("project", text("Only this project (name, key or id); see list_projects.")),
                ("since", text(DAY)),
                ("until", text(DAY)),
                ("kinds", json!({"type": "array", "items": {"type": "string", "enum": ["session", "commit", "pr", "meeting", "todo"]}, "description": "Only these kinds of thing."})),
                ("limit", limit(50)),
            ], &["query"]), Read, "search", &[]),
        op("get_session_turns", "Read what was said in a coding-agent session",
            "The prompts and answers of one session (Claude Code, Codex, opencode, Cursor) in order, as stored. Long sessions come in pages: use offset and limit. Use get_entity first for the summary; read the turns only when you need the detail.",
            object(vec![("session", text("The session id, e.g. claude:abc, from search_memory or project_context.")), ("role", pick(&["user", "assistant"], "Only the person's prompts, or only the agent's answers.")), ("offset", int("Skip this many turns.")), ("limit", limit(200))], &["session"]),
            Read, "session_turns", &[]),
        op("list_commits", "List commits",
            "Commits seen across the person's repositories, newest first, with message, size and whether an agent made them.",
            object(vec![("project", text("Name, key or id.")), ("text", text("Only commits whose message contains this.")), ("since", text(DAY)), ("until", text(DAY)), ("limit", limit(100))], &[]),
            Read, "commits_list", &[]),
        op("list_prs", "List pull requests",
            "Pull requests seen, newest first, with state, branch, review state and link.",
            object(vec![("project", text("Name, key or id.")), ("state", text("open, closed or merged.")), ("text", text("Only PRs whose title or description contains this.")), ("limit", limit(100))], &[]),
            Read, "prs_list", &[]),
        op("get_entity", "Read one session, commit, PR or meeting in full",
            "The full stored text of one thing found by search_memory: its summary, decisions, what changed. type is the hit's kind and id its id.",
            object(vec![("type", pick(&["session", "commit", "pr", "meeting", "todo"], "The kind of thing.")), ("id", text("Its id, as the search hit gave it."))], &["type", "id"]),
            Read, "entity_get", &[("type", "kind"), ("id", "entity")]),
        op("list_memory", "Browse the work timeline",
            "The timeline of features (pieces of work grouped by branch or ticket), sessions or PRs, newest first. Use list_features for a project's features with counts.",
            object(vec![("kind", pick(&["all", "feature", "session", "pr"], "What to list; default all.")), ("text", text("Only entries whose title or project contains this.")), ("limit", limit(200))], &[]),
            Read, "memory_list", &[]),
        op("list_projects", "List the projects",
            "The projects known (a project is a git repository): id, key, name and how much has been recorded. Excluded projects are never listed.",
            none(), Read, "projects_list", &[]),
        op("list_features", "List the pieces of work in a project",
            "Features: pieces of work grouped from sessions, commits and PRs (a branch or a ticket), newest first, with their status (active, merged, stale, abandoned) and counts.",
            object(vec![("project", text("Only this project (name, key or id).")), ("status", pick(&["active", "merged", "stale", "abandoned"], "Only features in this state.")), ("limit", limit(100))], &[]),
            Read, "features_list", &[]),
        op("project_context", "Where a repository stands (start here in a repo)",
            "Everything worth knowing before working in a directory: its project, the active features, the last sessions and the decisions made in them, the open todos and the latest commits. Call it when you start a task in a repository.",
            object(vec![("cwd", text("The absolute path of the directory you are working in."))], &["cwd"]),
            Read, "project_context", &[]),
        op("get_day", "Read the Daybook of a day",
            "What the person did on a day: the Daybook note (summary, decisions, open loops, meetings, Slack and email sections, standup) if it was written, plus the day's sessions and commits.",
            object(vec![("day", text(DAY))], &[]), Read, "day_get", &[]),
        op("list_days", "List the days that have been closed",
            "Recent days with their state and standup text.",
            object(vec![("limit", limit(60))], &[]), Read, "days_list", &[]),
        op("activity_summary", "Where the time went",
            "Per project, minutes in the foreground (not idle) and the sessions and commits of a day or a range of days. Window titles are never stored, so this is only project and app level.",
            object(vec![("since", text(DAY)), ("until", text(DAY))], &[]), Read, "activity", &[]),
        // ---- todos ----------------------------------------------------------------------------------------------
        op("list_todos", "List the person's todos",
            "The person's task list: open and waiting by default. Todos also arrive from meetings, Jira issues assigned to them, and Slack or email requests (status suggested = waiting for their yes).",
            object(vec![("status", pick(&["open", "waiting", "done", "suggested", "all"], "Default: open and waiting.")), ("project", text("Name, key or id.")), ("text", text("Only todos containing this.")), ("limit", limit(200))], &[]),
            Read, "todo_list", &[]),
        op("get_todo", "Read one todo",
            "One todo with its notes, source, due date, Jira key and time logged.",
            object(vec![("todo", int("The todo's id."))], &["todo"]), Read, "todo_get", &[]),
        op("add_todo", "Add a todo",
            "Add a task to the person's list. Adding the same open todo twice returns the existing one. Put a Jira key in the text or jira to link it.",
            object(vec![("text", text("What to do, in a short imperative sentence.")), ("due", text("When: 2026-12-01, tomorrow, fri, +3d.")), ("project", text("Name, key or id.")), ("owner", text("Someone else's name when you are waiting on them; blank means the person.")), ("jira", text("A Jira key such as AD-12.")), ("notes", text("Longer notes."))], &["text"]),
            Write, "todo_add", &[]),
        op("update_todo", "Change a todo",
            "Edit a todo's text, due date (empty string clears it), owner, project, Jira key or notes.",
            object(vec![("todo", int("The todo's id.")), ("text", text("New text.")), ("due", text("New due date, or empty to clear.")), ("owner", text("New owner.")), ("project", text("Name, key or id.")), ("jira", text("Jira key.")), ("notes", text("Notes."))], &["todo"]),
            Write, "todo_update", &[]),
        op("set_todo_status", "Finish, drop or reopen a todo",
            "Set a todo to open, waiting, done or dropped. A suggested todo is accepted with open and dismissed with dropped. Finishing a todo stops its timer.",
            object(vec![("todo", int("The todo's id.")), ("status", pick(&["open", "waiting", "done", "dropped"], "The new state."))], &["todo", "status"]),
            Write, "todo_status", &[]),
        op("snooze_todo", "Snooze a todo",
            "Push a todo's due date to a later day and hide it until then.",
            object(vec![("todo", int("The todo's id.")), ("until", text("tomorrow, next week, fri, 2026-12-01."))], &["todo", "until"]),
            Write, "todo_snooze", &[]),
        // ---- time -----------------------------------------------------------------------------------------------
        op("get_time", "Read the work log",
            "The time entries of a day, or of the days from day to to, with totals. Entries come from the timer, typed time, and worklogs read from Jira.",
            object(vec![("day", text(DAY)), ("to", text(DAY)), ("text", text("Only entries whose todo or note contains this."))], &[]), Read, "time_day", &[]),
        custom("current_timer", "Is a timer running?",
            "The running timer, if there is one: which todo and since when.",
            none(), Read, |b, _| {
                let r = b.call("time_running", json!({"peek": true}))?;
                Ok(json!({"running": r["entry"]}))
            }),
        op("start_timer", "Start the timer on a todo",
            "Start timing a todo; a timer already running on another todo is stopped first.",
            object(vec![("todo", int("The todo's id."))], &["todo"]), Write, "time_start", &[]),
        op("stop_timer", "Stop the timer",
            "Stop the running timer, optionally saying what was done. Under 30 seconds is discarded.",
            object(vec![("note", text("What was done."))], &[]), Write, "time_stop", &[]),
        op("add_time", "Log time on a todo",
            "Add a finished stretch of work to a todo. When the todo has a Jira key and the person turned on Jira write-back, the day's entries are proposed as a Jira worklog for them to confirm.",
            object(vec![("todo", int("The todo's id.")), ("duration", text("1h 30m, 45m or seconds.")), ("day", text(DAY)), ("note", text("What was done."))], &["todo", "duration"]),
            Write, "time_add", &[]),
        op("update_time_entry", "Change a time entry",
            "Change an entry's length, day or note.",
            object(vec![("entry", int("The entry's id.")), ("duration", text("1h 30m, 45m or seconds.")), ("day", text(DAY)), ("note", text("Note."))], &["entry"]),
            Write, "time_update", &[]),
        op("delete_time_entry", "Delete a time entry",
            "Delete one time entry. Entries already sent to Jira stay in Jira.",
            object(vec![("entry", int("The entry's id."))], &["entry"]), Write, "time_delete", &[]),
        // ---- meetings -------------------------------------------------------------------------------------------
        op("list_meetings", "List recorded meetings",
            "Calls the person recorded: title, day, length, attendees, whether the notes are done.",
            object(vec![("text", text("Only meetings whose title or attendees contain this.")), ("state", pick(&["all", "processing", "failed", "done"], "Only meetings in this state: processing is still being transcribed or written up.")), ("limit", limit(200))], &[]), Read, "meeting_list", &[]),
        op("get_meeting", "Read a meeting's notes and transcript",
            "The meeting notes (summary, decisions, action items) and the transcript with who said what.",
            object(vec![("meeting", text("The meeting's id, from list_meetings."))], &["meeting"]), Read, "meeting_get", &[]),
        op("list_people", "List the names the person has used in meetings",
            "People the person named as attendees, the most used first.", none(), Read, "people_list", &[]),
        op("live_meeting", "Is a call being recorded?",
            "Whether a recording is running now, the app in the call, and meetings still being processed.", none(), Read, "meeting_live", &[]),
        op("start_recording", "Start recording a call",
            "Start recording the microphone and the computer's audio now. Off unless the person allowed agents to record in Settings; recording the wrong thing is a privacy matter, so do it only when asked.",
            object(vec![("title", text("A title for the meeting."))], &[]), Record, "meeting_start", &[]),
        op("stop_recording", "Stop the recording",
            "Stop the running recording and queue it for transcription (or throw it away with discard).",
            object(vec![("discard", flag("Throw the recording away instead of keeping it."))], &[]), Record, "meeting_stop", &[]),
        op("resume_recording", "Carry on a recording stopped for silence",
            "A recording that stopped by itself because the call went silent can be carried on in the same meeting within 5 minutes of the stop. Use it when the person says the call isn't over. Needs the same permission as start_recording.",
            none(), Record, "meeting_resume", &[]),
        op("mark_moment", "Mark a moment in the recording",
            "Mark the current moment of a running recording to find it in the notes later.", none(), Record, "meeting_mark", &[]),
        op("list_inbox", "Read the Inbox",
            "Questions and warnings waiting for the person (a revoked sign-in, a note they edited, a waiting send). You can read them but only the person resolves them.",
            object(vec![("state", pick(&["open", "done"], "Default open.")), ("text", text("Only items whose title or text contains this."))], &[]), Read, "inbox_list", &[]),
        // ---- Slack, mail, Jira (the local stores) -----------------------------------------------------------------
        op("slack_followed", "Which Slack conversations are followed?",
            "The channels and people the person chose to follow, with how many messages are stored and the time span. Only these are ever read; if what you need isn't here, say so.",
            none(), Read, "slack_followed", &[]),
        op("search_slack", "Search the person's followed Slack conversations",
            "Messages stored from the Slack channels and DMs the person follows, newest first, with links. Use conversation (a channel name or id) or person (a name) to narrow. This reads the local copy: it works offline and can't see anything not followed.",
            object(vec![("query", text("Words in the message.")), ("conversation", text("A channel name or id.")), ("person", text("A person's name: their messages, or your DM with them.")), ("mine", flag("Only the person's own messages.")), ("mentions_me", flag("Only messages that mention the person.")), ("since", text(DAY)), ("until", text(DAY)), ("limit", limit(100))], &[]),
            Read, "slack_search", &[]),
        op("get_slack_thread", "Read a Slack thread",
            "A stored thread in time order, from a search_slack result's channel_id and thread_ts (or ts of the first message).",
            object(vec![("channel_id", text("The conversation's id.")), ("thread_ts", text("The thread's first message ts."))], &["channel_id", "thread_ts"]),
            Read, "slack_thread", &[]),
        op("search_mail", "Search the person's stored email",
            "Mail stored from the Gmail labels the person follows. Marketing and automated mail is left out unless include_bulk. verdict is the triage judgement: important, fyi or ignore. Bodies are in get_mail_thread.",
            object(vec![("query", text("Words in the subject or body.")), ("from", text("A sender's name or address.")), ("verdict", pick(&["important", "fyi", "ignore"], "The triage judgement of the mail.")), ("sent", flag("true: only mail the person sent; false: only mail they received.")), ("include_bulk", flag("Include marketing and automated mail.")), ("since", text(DAY)), ("until", text(DAY)), ("limit", limit(100))], &[]),
            Read, "mail_search", &[]),
        op("get_mail_thread", "Read an email conversation",
            "Every stored mail of one thread with bodies, oldest first.",
            object(vec![("thread", text("The thread id from search_mail."))], &["thread"]), Read, "mail_thread", &[]),
        op("recent_mail_to_answer", "Recent mail from people, and who the person writes to",
            "The latest non-automated mail received, and the people the person has mail from, to pick whom to answer. Use the mail's id as reply_to in compose_mail.",
            object(vec![("limit", limit(100))], &[]), Read, "mail_list", &[]),
        custom("compose_mail", "Prepare an email for the person to send",
            "Write an email. NOTHING IS SENT: this creates a preview that waits on the person's screen (Compose mail, or the Inbox) until they press ↵. Give the full message; they see it exactly as written. Use reply_to to answer a stored mail in its thread. draft saves it in their Gmail drafts instead of sending. Refused if the person hasn't turned on composing.",
            object(vec![("to", text("Recipients, separated by commas.")), ("cc", text("Cc, separated by commas.")), ("subject", text("The subject line.")), ("body", text("The whole message, plain text.")), ("reply_to", text("A mail id from search_mail or recent_mail_to_answer to answer in its thread.")), ("draft", flag("Only save it as a Gmail draft when confirmed."))], &["to", "subject", "body"]),
            Write, |b, a| {
                let mut p = a.clone();
                let draft = p.remove("draft").and_then(|d| d.as_bool()).unwrap_or(false);
                p.insert("mode".into(), json!(if draft { "draft" } else { "send" }));
                let r = b.call("mail_compose", Value::Object(p))?;
                Ok(ran_or(r, |r| json!({"status": "waiting for the person's confirmation: nothing has been sent", "preview_id": r["action"], "preview": r["preview"]})))
            }),
        op("list_jira_issues", "List the person's Jira tasks in the active sprints",
            "The Jira issues assigned to the person in an active sprint (nothing else is synced), with every field Jira holds: status, sprint with dates, story points, original and remaining estimate, time spent, priority, labels, due date, epic, and how many changes are waiting for their confirmation. Sorted by sprint. all also lists issues that left the sprint. This is the local copy of Jira.",
            object(vec![("query", text("Words in the key, summary, labels, status or sprint name.")), ("status", text("A status name as Jira shows it (In Progress, Done) or a category (new, indeterminate, done).")), ("sprint", text("Part of a sprint name.")), ("label", text("An exact label.")), ("priority", pick(&["Highest", "High", "Medium", "Low", "Lowest"], "Priority.")), ("type", text("Issue type, e.g. Bug, Task, Story.")), ("project", text("A Jira project key such as AD.")), ("all", flag("Also issues that left the active sprint.")), ("limit", limit(200))], &[]),
            Read, "jira_issues", &[]),
        op("get_jira_issue", "Read one Jira task with everything on it",
            "One issue with description, sprint, story points, estimates, time spent, labels, priority, parent epic, components, fix versions, the time logged against it here and in Jira, and the changes waiting for the person's confirmation.",
            object(vec![("key", text("The issue key, e.g. AD-12."))], &["key"]),
            Read, "jira_issue", &[]),
        op("list_jira_transitions", "Which statuses can this Jira task move to?",
            "The statuses Jira allows next from where the issue is now (read live from Jira), and the priority names the site uses. Use before move_jira_issue.",
            object(vec![("key", text("The issue key."))], &["key"]),
            Read, "jira_options", &[]),
        custom("edit_jira_issue", "Prepare changes to a Jira task for the person to send",
            "Change any editable field of a Jira task: summary, description, priority, labels, story points, original or remaining estimate, due date. NOTHING IS CHANGED IN JIRA: this makes a before/after preview that waits for the person's confirmation; several edits to one issue merge into one preview. Estimates are lengths like 2h 30m. Refused if Jira write-back is off, or if Jira changed the same field meanwhile when they confirm. To log time use add_time on the todo; to change status use move_jira_issue.",
            object(vec![("key", text("The issue key, e.g. AD-12.")), ("summary", text("New one-line summary.")), ("description", text("New description (plain text).")), ("priority", pick(&["Highest", "High", "Medium", "Low", "Lowest"], "New priority.")), ("labels", json!({"type": "array", "items": {"type": "string"}, "description": "The whole new list of labels (single words)."})), ("story_points", json!({"type": ["number", "null"], "description": "New story points, or null to clear."})), ("original_estimate", text("New original estimate, e.g. 2h 30m.")), ("remaining_estimate", text("New remaining estimate, e.g. 45m.")), ("due", text("New due date YYYY-MM-DD, or empty to clear."))], &["key"]),
            Write, |b, a| {
                let r = b.call("jira_issue_edit", Value::Object(a.clone()))?;
                Ok(ran_or(r, |r| json!({"status": "waiting for the person's confirmation: nothing has been changed in Jira", "preview_id": r["action"], "preview": r["preview"]})))
            }),
        custom("move_jira_issue", "Prepare moving a Jira task to another status",
            "Move a task to a status by the name Jira shows (To Do, In Progress, Done...). NOTHING IS CHANGED IN JIRA: it becomes a preview that waits for the person's confirmation; whether Jira allows the move from where the task is now is checked when they confirm (see list_jira_transitions).",
            object(vec![("key", text("The issue key.")), ("to", text("The status name."))], &["key", "to"]),
            Write, |b, a| {
                let r = b.call("jira_move", Value::Object(a.clone()))?;
                Ok(ran_or(r, |r| json!({"status": "waiting for the person's confirmation: nothing has been changed in Jira", "preview_id": r["action"], "preview": r["preview"]})))
            }),
        custom("comment_on_jira", "Prepare a Jira comment for the person to post",
            "Write a comment on an issue. NOTHING IS POSTED: it becomes a preview that waits for the person's ↵. Refused if Jira write-back is off.",
            object(vec![("key", text("The issue key, e.g. AD-12.")), ("text", text("The comment."))], &["key", "text"]),
            Write, |b, a| {
                let r = b.call("jira_comment", Value::Object(a.clone()))?;
                Ok(json!({"status": "waiting for the person's confirmation: nothing has been posted", "preview_id": r["action"]}))
            }),
        op("list_pending_actions", "What is waiting for the person's confirmation?",
            "Mails, Jira worklogs, transitions and comments prepared but not yet sent, with the exact text. You can read them; only the person can send or discard them.",
            object(vec![("state", pick(&["pending", "sent", "discarded"], "Default pending."))], &[]), Read, "pending_list", &[]),
        op("usage_report", "How much of the Claude subscription is used",
            "The five-hour and seven-day use of the person's Claude subscription, where the next model calls would go, and the model calls made in the last days by purpose. Read-only.",
            object(vec![("days", int("Look back this many days (default 7)."))], &[]), Read, "usage", &[]),
        op("health_check", "Check that everything works",
            "Runs the health checks (config, daemon, database, Claude, vault, the panel, speech models, audio, disk) and says what failed or warns. Read-only.",
            none(), Read, "doctor", &[]),
        custom("status", "Is everything running, and what is connected?",
            "The daemon's state, queue, and each integration (Jira, Slack, Gmail): on or off, last read, any problem, what is followed. Use it to explain why something is missing.",
            none(), Read, |b, _| {
                let status = b.call("status", json!({}))?;
                let integrations = b.call("integrations_status", json!({}))?;
                Ok(json!({"daemon": status, "integrations": integrations["integrations"], "waiting_for_confirmation": integrations["pending"]}))
            }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_strict_schema_a_unique_name_and_a_real_description() {
        let tools = all();
        let mut names: Vec<&str> = tools.iter().map(|t| t.name).collect();
        names.sort_unstable();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n, "names are unique");
        assert!(n >= 40, "{n} tools");
        for t in &tools {
            assert_eq!(t.schema["type"], "object", "{}", t.name);
            assert_eq!(t.schema["additionalProperties"], false, "{}", t.name);
            assert!(t.description.len() > 30, "{} needs a description", t.name);
            assert!(!t.name.contains(' ') && t.name.len() <= 64);
            for (k, v) in t.schema["properties"].as_object().unwrap() {
                assert!(v["description"].is_string(), "{}.{k} is described", t.name);
            }
            for r in t.schema["required"].as_array().unwrap() {
                assert!(
                    t.schema["properties"][r.as_str().unwrap()].is_object(),
                    "{} requires a real property",
                    t.name
                );
            }
        }
    }

    #[test]
    fn nothing_that_sends_confirms_or_changes_settings_is_offered() {
        for t in all() {
            for banned in [
                "confirm",
                "settings",
                "purge",
                "connect",
                "discard",
                "resolve",
                "send_mail",
                "sign",
            ] {
                assert!(!t.name.contains(banned), "{} must not exist", t.name);
            }
        }
    }
}
