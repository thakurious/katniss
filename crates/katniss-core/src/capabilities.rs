//! The capability registry (PLAN A17.2, `docs/VOICE.md` V2): one entry per thing the voice assistant could do, for every
//! `katnissd` op and every Katniss socket op, or an [`EXCLUDED`] line with the reason it must not be reachable.
//!
//! An entry says what the op does in words a model reads, its class (V5), how to undo it (V6), the arguments a person
//! would say (V3), the MCP tools that already call it, and example requests as a person would say them. A voice-ready
//! entry's examples carry the tool calls the model is expected to make for them, as data for the fake-model tests (V12);
//! `crates/katniss/src/mcp/tests.rs` runs every one of them through the real MCP tools.
//!
//! Coverage is enforced by tests: `crates/katnissd/src/server.rs` fails on a dispatcher op (or a `meeting_do` action)
//! without an entry or an exclusion, and this module fails on a Katniss op of [`PANEL_OPS`] without one. Nothing here
//! calls a model. The inventory of every UI action is `docs/CAPABILITIES.md`; its "Registry" section is [`markdown`].
//!
//! This is the first half of A17.2: the MCP tool list is not yet generated from it, and there is no assistant yet, so
//! "voice-ready" means "an MCP tool calls it today and its arguments can be said".

/// Whose socket the op is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Target {
    /// `katnissd`'s socket.
    Katniss,
    /// `katniss-paneld`'s socket, the panel (reached through the `katniss-panel-link` client).
    Panel,
}

/// How far an action reaches (`docs/VOICE.md` V5). `person-only` is not a class here: those ops are in [`EXCLUDED`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Reads; the assistant runs it.
    Read,
    /// Changes Katniss's or Katniss's own data and can be undone; runs, then offers Undo for 30 s.
    Local,
    /// Reaches another person or service (Slack, mail, Jira): a preview the person confirms.
    Outside,
    /// The session, a process, or deleting something: a preview the person confirms.
    System,
    /// Uses the model subscription: says the call count first.
    Spend,
}

impl Class {
    pub fn word(self) -> &'static str {
        match self {
            Class::Read => "read",
            Class::Local => "local",
            Class::Outside => "outside",
            Class::System => "system",
            Class::Spend => "spend",
        }
    }
}

/// Where an entry stands (`docs/VOICE.md` §6). `ui-only` and `excluded` are rows of the inventory, not entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// An MCP tool calls the op today and its arguments can be said.
    VoiceReady,
    /// The op exists but no tool reaches it yet.
    OpOnly,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::VoiceReady => "voice-ready",
            Status::OpOnly => "op-only",
        }
    }
}

/// One tool call the model is expected to make: an MCP tool name and its arguments as JSON.
#[derive(Debug, Clone, Copy)]
pub struct Call {
    pub tool: &'static str,
    pub args: &'static str,
}

/// A request as a person would say it, and (for a voice-ready entry) the calls that answer it, in order: lookups
/// first, the capability's own call last. Ids in the arguments are the ones the lookups would return in a fixture.
#[derive(Debug, Clone, Copy)]
pub struct Example {
    pub said: &'static str,
    pub calls: &'static [Call],
}

#[derive(Debug, Clone, Copy)]
pub struct Capability {
    pub target: Target,
    /// The socket op.
    pub op: &'static str,
    /// For an op that does several things by an argument (`meeting_do`'s `action`, `system_run`'s kind of command,
    /// `meeting_stop`'s `discard`): which one this entry is.
    pub variant: Option<&'static str>,
    /// What it does, when to use it, what it doesn't do: the words the model reads.
    pub what: &'static str,
    pub class: Class,
    /// How to undo it (required for `local`): the inverse op or the value it restores.
    pub undo: Option<&'static str>,
    /// The arguments a person names, and how each can be said (V3).
    pub args: &'static str,
    /// MCP tools that call this op today (`crates/katniss/src/mcp/tools.rs`). Empty: op-only.
    pub tools: &'static [&'static str],
    /// The `katniss` CLI has a command for it.
    pub cli: bool,
    pub examples: &'static [Example],
}

impl Capability {
    pub fn status(&self) -> Status {
        if self.tools.is_empty() {
            Status::OpOnly
        } else {
            Status::VoiceReady
        }
    }

    /// `todo_status`, `meeting_do{forget}`, `panel.timer_start`: how the inventory names it.
    pub fn label(&self) -> String {
        let base = match self.target {
            Target::Katniss => self.op.to_string(),
            Target::Panel => format!("panel.{}", self.op),
        };
        match self.variant {
            Some(v) => format!("{base}{{{v}}}"),
            None => base,
        }
    }
}

/// An op that is not a capability, with the reason (V2).
#[derive(Debug, Clone, Copy)]
pub struct Exclusion {
    pub target: Target,
    pub op: &'static str,
    pub variant: Option<&'static str>,
    pub reason: &'static str,
}

impl Exclusion {
    pub fn label(&self) -> String {
        let base = match self.target {
            Target::Katniss => self.op.to_string(),
            Target::Panel => format!("panel.{}", self.op),
        };
        match self.variant {
            Some(v) => format!("{base}{{{v}}}"),
            None => base,
        }
    }
}

const BASE: Capability = Capability {
    target: Target::Katniss,
    op: "",
    variant: None,
    what: "",
    class: Class::Read,
    undo: None,
    args: "none",
    tools: &[],
    cli: false,
    examples: &[],
};

const T: Capability = Capability {
    target: Target::Panel,
    ..BASE
};

const fn c(tool: &'static str, args: &'static str) -> Call {
    Call { tool, args }
}

const fn ex(said: &'static str, calls: &'static [Call]) -> Example {
    Example { said, calls }
}

/// A request for an op-only entry: no tool call yet.
const fn say(said: &'static str) -> Example {
    Example { said, calls: &[] }
}

const D: &str = "a day in words (today, yesterday, fri, -3d) or YYYY-MM-DD";
const TODO_BY_TEXT: &str = "the todo, by words of its text (found with list_todos' text filter)";

/// Every capability. Katniss's first, in the dispatcher's order of topics; then Katniss's, in `katniss_panel_proto::Op` order.
pub const CAPABILITIES: &[Capability] = &[
    // ---- Katniss: status, days, projects ------------------------------------------------------------------------
    Capability {
        op: "status",
        what: "The daemon's state and job queue. With integrations_status it explains why something is missing.",
        tools: &["status"],
        cli: true,
        examples: &[
            ex("Is Katniss working?", &[c("status", "{}")]),
            ex("Is anything stuck in the queue?", &[c("status", "{}")]),
        ],
        ..BASE
    },
    Capability {
        op: "integrations_status",
        what: "Jira, Slack and Gmail: on or off, last read, problems, what is followed, previews waiting.",
        tools: &["status"],
        cli: true,
        examples: &[
            ex("Is Jira connected?", &[c("status", "{}")]),
            ex("When did you last read Slack?", &[c("status", "{}")]),
        ],
        ..BASE
    },
    Capability {
        op: "jobs_list",
        what: "Recent background jobs and their state (queued, running, failed, dead).",
        args: "states in words (failed, queued)",
        cli: true,
        examples: &[say("Did any job fail today?"), say("What is Katniss working on right now?")],
        ..BASE
    },
    Capability {
        op: "jobs_retry",
        what: "Run a failed, dead or cancelled job again.",
        class: Class::Local,
        undo: Some("jobs_cancel while it is still queued"),
        args: "the job, from jobs_list (described by its kind and when it failed)",
        cli: true,
        examples: &[say("Try the failed summary job again.")],
        ..BASE
    },
    Capability {
        op: "jobs_cancel",
        what: "Cancel a queued job.",
        class: Class::Local,
        undo: Some("jobs_retry"),
        args: "the job, from jobs_list",
        cli: true,
        examples: &[say("Cancel the queued backfill job.")],
        ..BASE
    },
    Capability {
        op: "backfill_status",
        what: "Which collectors still have a backfill to finish.",
        cli: true,
        examples: &[say("Is the backfill finished?")],
        ..BASE
    },
    Capability {
        op: "day_close",
        what: "Write a day's Daybook now (one Sonnet call). Today unless a day is named.",
        class: Class::Spend,
        args: D,
        cli: true,
        examples: &[say("Close the day."), say("Write yesterday's Daybook again.")],
        ..BASE
    },
    Capability {
        op: "days_list",
        what: "Recent days with their state (draft, closed, amended) and standup text.",
        args: "how many days",
        tools: &["list_days"],
        cli: true,
        examples: &[
            ex("Which days are closed?", &[c("list_days", r#"{"limit": 7}"#)]),
            ex("What was my last standup?", &[c("list_days", r#"{"limit": 3}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "day_get",
        what: "A day's Daybook (summary, decisions, open loops, meetings, Slack and mail, standup) and its sessions and commits.",
        args: D,
        tools: &["get_day"],
        examples: &[
            ex("What did I do yesterday?", &[c("get_day", r#"{"day": "yesterday"}"#)]),
            ex("Read me Friday's Daybook.", &[c("get_day", r#"{"day": "fri"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "day_timeline",
        what: "What happened on a day in time order: sessions, meetings, commits and pull requests, by their stored titles.",
        args: D,
        examples: &[say("What did I do this morning, in order?")],
        ..BASE
    },
    Capability {
        op: "projects_list",
        what: "The projects known (a project is a git repository) and how much is recorded for each.",
        tools: &["list_projects"],
        cli: true,
        examples: &[
            ex("Which projects do you know?", &[c("list_projects", "{}")]),
            ex("How many projects are you tracking?", &[c("list_projects", "{}")]),
        ],
        ..BASE
    },
    Capability {
        op: "projects_rename",
        what: "Change a project's display name.",
        class: Class::Local,
        undo: Some("projects_rename back to the previous name"),
        args: "the project by name, the new name",
        cli: true,
        examples: &[say("Rename the acme platform project to Platform.")],
        ..BASE
    },
    Capability {
        op: "projects_exclude",
        what: "Stop collecting a project (or collect it again). Existing data stays.",
        class: Class::Local,
        undo: Some("projects_exclude with include, or the other way round"),
        args: "the project by name",
        cli: true,
        examples: &[say("Stop tracking the scratch project.")],
        ..BASE
    },
    // ---- Katniss: work history ----------------------------------------------------------------------------------
    Capability {
        op: "search",
        what: "Search sessions, commits, pull requests, meeting notes and todos by keywords and meaning.",
        args: "what to look for in plain words; project by name; days in words; kinds",
        tools: &["search_memory"],
        examples: &[
            ex("What did we decide about the mandate retry?", &[c("search_memory", r#"{"query": "mandate retry decision"}"#)]),
            ex(
                "Find last week's commits about the Jira sync.",
                &[c("search_memory", r#"{"query": "Jira sync", "kinds": ["commit"], "since": "-7d"}"#)],
            ),
        ],
        ..BASE
    },
    Capability {
        op: "resolve",
        what: "Turn what the person named into the things already known, ranked with why: todos (every state), Jira issues, people, Slack, projects, features, meetings; names match by sound too.",
        args: "the words as said; kinds",
        tools: &["find_by_name"],
        examples: &[
            ex(
                "Which task is the authentication one?",
                &[c("find_by_name", r#"{"text": "the authentication task", "kinds": ["todo"]}"#)],
            ),
            ex("Send Jusar a message.", &[c("find_by_name", r#"{"text": "Jusar", "kinds": ["person", "slack"]}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "session_turns",
        what: "The prompts and answers of one coding-agent session, in pages.",
        args: "the session, found by search_memory from what it was about",
        tools: &["get_session_turns"],
        examples: &[
            ex(
                "What did I ask Claude in the session about the review fixes?",
                &[
                    c("search_memory", r#"{"query": "review fixes", "kinds": ["session"]}"#),
                    c("get_session_turns", r#"{"session": "claude:s1", "role": "user"}"#),
                ],
            ),
            ex("Read the end of that session.", &[c("get_session_turns", r#"{"session": "claude:s1", "offset": 40, "limit": 20}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "commits_list",
        what: "Commits across the person's repositories, newest first.",
        args: "project by name, words in the message, days in words",
        tools: &["list_commits"],
        examples: &[
            ex("What did I commit in katniss today?", &[c("list_commits", r#"{"project": "katniss", "since": "today"}"#)]),
            ex("List the commits that mention redaction.", &[c("list_commits", r#"{"text": "redaction"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "prs_list",
        what: "Pull requests, newest first, with state and review state.",
        args: "project by name, state (open, merged, closed), words in the title",
        tools: &["list_prs"],
        examples: &[
            ex("Which pull requests are open?", &[c("list_prs", r#"{"state": "open"}"#)]),
            ex("Find the PR about the Island.", &[c("list_prs", r#"{"text": "Island"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "entity_get",
        what: "One session, commit, pull request, meeting or todo in full (summary, decisions, what changed).",
        args: "the item, found by search_memory",
        tools: &["get_entity"],
        examples: &[
            ex(
                "Tell me more about the session where I fixed the skeleton.",
                &[
                    c("search_memory", r#"{"query": "skeleton fix", "kinds": ["session"]}"#),
                    c("get_entity", r#"{"type": "session", "id": "claude:s1"}"#),
                ],
            ),
            ex("What was in that pull request?", &[c("get_entity", r#"{"type": "pr", "id": "pr1"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "memory_list",
        what: "The work timeline: features, sessions or pull requests, newest first.",
        args: "kind, words in the title or project",
        tools: &["list_memory"],
        examples: &[
            ex("What have I worked on lately?", &[c("list_memory", r#"{"kind": "feature", "limit": 10}"#)]),
            ex("Show my recent sessions about Katniss.", &[c("list_memory", r#"{"kind": "session", "text": "Katniss"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "features_list",
        what: "A project's features (a branch or a ticket: its sessions, commits and PRs) with their status.",
        args: "project by name, status (active, merged, stale, abandoned)",
        tools: &["list_features"],
        examples: &[
            ex("What's active in acme platform?", &[c("list_features", r#"{"project": "acme-platform", "status": "active"}"#)]),
            ex("Which features got merged in katniss?", &[c("list_features", r#"{"project": "katniss", "status": "merged"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "project_context",
        what: "Where a repository stands: active features, last sessions and their decisions, open todos, latest commits.",
        args: "the repository by name (the assistant turns it into its folder)",
        tools: &["project_context"],
        examples: &[
            ex("Where does the katniss repo stand?", &[c("project_context", r#"{"cwd": "/home/alex/Projects/katniss"}"#)]),
            ex("What's going on in Katniss?", &[c("project_context", r#"{"cwd": "/home/alex/Projects/katniss"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "activity",
        what: "Minutes per project in the foreground, with sessions and commits, for a day or a range.",
        args: "days in words",
        tools: &["activity_summary"],
        examples: &[
            ex("Where did my time go today?", &[c("activity_summary", r#"{"since": "today"}"#)]),
            ex("How much did I work this week?", &[c("activity_summary", r#"{"since": "-7d", "until": "today"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "ask_history",
        what: "Questions asked in Ask before, with their answers.",
        args: "how many",
        examples: &[say("What did I ask Katniss yesterday?")],
        ..BASE
    },
    // ---- Katniss: todos -----------------------------------------------------------------------------------------
    Capability {
        op: "todo_list",
        what: "The person's todos: open and waiting by default; also done, suggested or all.",
        args: "status in words, project by name, words in the text or a Jira key",
        tools: &["list_todos"],
        cli: true,
        examples: &[
            ex("What's on my plate?", &[c("list_todos", "{}")]),
            ex("How many tasks are waiting on someone?", &[c("list_todos", r#"{"status": "waiting"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "todo_get",
        what: "One todo with its notes, source, due date, Jira key and time logged.",
        args: TODO_BY_TEXT,
        tools: &["get_todo"],
        examples: &[
            ex(
                "What are the notes on the invoice task?",
                &[c("list_todos", r#"{"text": "invoice"}"#), c("get_todo", r#"{"todo": 42}"#)],
            ),
            ex("How much time is on that todo?", &[c("get_todo", r#"{"todo": 42}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "todo_parse",
        what: "Read a quick-add line (+ send invoice fri #project @person) into text, due date, project and owner.",
        args: "the line as said",
        examples: &[say("Add send the invoice on Friday for acme.")],
        ..BASE
    },
    Capability {
        op: "todo_add",
        what: "Add a todo. The same open todo twice returns the existing one.",
        class: Class::Local,
        undo: Some("todo_status dropped on the new todo"),
        args: "the text; due date in words; project by name; owner by name; a Jira key",
        tools: &["add_todo"],
        cli: true,
        examples: &[
            ex("Remind me to send the invoice on Friday.", &[c("add_todo", r#"{"text": "Send the invoice", "due": "fri"}"#)]),
            ex(
                "Add a task for katniss: write the capability audit.",
                &[c("add_todo", r#"{"text": "Write the capability audit", "project": "katniss"}"#)],
            ),
        ],
        ..BASE
    },
    Capability {
        op: "todo_update",
        what: "Change a todo's text, due date, owner, project, Jira key or notes.",
        class: Class::Local,
        undo: Some("todo_update with the previous values"),
        args: "the todo, by words of its text (list_todos' text filter); the new values in words",
        tools: &["update_todo"],
        cli: true,
        examples: &[
            ex(
                "Move the invoice task to Monday.",
                &[c("list_todos", r#"{"text": "invoice"}"#), c("update_todo", r#"{"todo": 42, "due": "mon"}"#)],
            ),
            ex("Rename that todo to send the final invoice.", &[c("update_todo", r#"{"todo": 42, "text": "Send the final invoice"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "todo_status",
        what: "Set a todo to open, waiting, done or dropped (accepts or dismisses a suggestion). Done stops its timer.",
        class: Class::Local,
        undo: Some("todo_status back to the previous status"),
        args: "the todo, by words of its text (list_todos' text filter); the state in words (done, drop it, back to open, waiting)",
        tools: &["set_todo_status"],
        cli: true,
        examples: &[
            ex(
                "Mark the task for the authentication feature done.",
                &[
                    c("find_by_name", r#"{"text": "the task for the authentication feature", "kinds": ["todo"]}"#), c("set_todo_status", r#"{"todo": 42, "status": "done"}"#)],
            ),
            ex(
                "Drop the invoice todo.",
                &[c("list_todos", r#"{"text": "invoice"}"#), c("set_todo_status", r#"{"todo": 42, "status": "dropped"}"#)],
            ),
        ],
        ..BASE
    },
    Capability {
        op: "todo_snooze",
        what: "Push a todo to a later day and hide it until then.",
        class: Class::Local,
        undo: Some("todo_update with the previous due date"),
        args: "the todo, by words of its text (list_todos' text filter); the day in words (tomorrow, next week)",
        tools: &["snooze_todo"],
        cli: true,
        examples: &[
            ex(
                "Snooze the invoice task to tomorrow.",
                &[c("list_todos", r#"{"text": "invoice"}"#), c("snooze_todo", r#"{"todo": 42, "until": "tomorrow"}"#)],
            ),
            ex("Push that one to next week.", &[c("snooze_todo", r#"{"todo": 42, "until": "next week"}"#)]),
        ],
        ..BASE
    },
    // ---- Katniss: time ------------------------------------------------------------------------------------------
    Capability {
        op: "time_day",
        what: "The work log: time entries of a day or a range with totals, and whether a timer runs.",
        args: D,
        tools: &["get_time"],
        cli: true,
        examples: &[
            ex("How much did I log today?", &[c("get_time", r#"{"day": "today"}"#)]),
            ex(
                "How long did I spend on reviews this week?",
                &[c("get_time", r#"{"day": "-7d", "to": "today", "text": "review"}"#)],
            ),
        ],
        ..BASE
    },
    Capability {
        op: "time_running",
        what: "The running timer, if any: which todo and since when.",
        args: "none (peek: leave the idle-stop notice for the screen)",
        tools: &["current_timer"],
        cli: true,
        examples: &[
            ex("What am I timing?", &[c("current_timer", "{}")]),
            ex("Is the timer still going?", &[c("current_timer", "{}")]),
        ],
        ..BASE
    },
    Capability {
        op: "time_start",
        what: "Start the timer on a todo; a timer on another todo stops first.",
        class: Class::Local,
        undo: Some("time_stop, then time_delete of the entry it made"),
        args: TODO_BY_TEXT,
        tools: &["start_timer"],
        cli: true,
        examples: &[
            ex(
                "Start the timer on the invoice task.",
                &[c("list_todos", r#"{"text": "invoice"}"#), c("start_timer", r#"{"todo": 42}"#)],
            ),
            ex("Time this one.", &[c("start_timer", r#"{"todo": 42}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "time_stop",
        what: "Stop the running timer, with a note; under 30 seconds is not kept.",
        class: Class::Local,
        undo: Some("time_delete of the entry it made, then time_start again"),
        args: "what was done, in words",
        tools: &["stop_timer"],
        cli: true,
        examples: &[
            ex("Stop the timer.", &[c("stop_timer", "{}")]),
            ex("Stop the timer, I reviewed the PR.", &[c("stop_timer", r#"{"note": "Reviewed the PR"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "time_add",
        what: "Log a finished stretch of work on a todo (a Jira worklog is then proposed for the person to confirm).",
        class: Class::Local,
        undo: Some("time_delete of the new entry"),
        args: "the todo, by words of its text (list_todos' text filter); the length in words (an hour and a half); the day in words",
        tools: &["add_time"],
        cli: true,
        examples: &[
            ex(
                "Log an hour and a half on the invoice task.",
                &[c("list_todos", r#"{"text": "invoice"}"#), c("add_time", r#"{"todo": 42, "duration": "1h 30m"}"#)],
            ),
            ex("Add 45 minutes yesterday to that todo.", &[c("add_time", r#"{"todo": 42, "duration": "45m", "day": "yesterday"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "time_update",
        what: "Change a time entry's length, day or note.",
        class: Class::Local,
        undo: Some("time_update with the previous values"),
        args: "the entry, found in get_time by its todo and day; the new values in words",
        tools: &["update_time_entry"],
        cli: true,
        examples: &[
            ex(
                "Make today's invoice entry two hours.",
                &[c("get_time", r#"{"day": "today"}"#), c("update_time_entry", r#"{"entry": 7, "duration": "2h"}"#)],
            ),
            ex("Change that entry's note to code review.", &[c("update_time_entry", r#"{"entry": 7, "note": "Code review"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "time_delete",
        what: "Delete one time entry (what was already sent to Jira stays in Jira).",
        class: Class::Local,
        undo: Some("time_add with the entry's todo, length, day and note"),
        args: "the entry, found in get_time",
        tools: &["delete_time_entry"],
        cli: true,
        examples: &[
            ex("Delete the last time entry.", &[c("get_time", r#"{"day": "today"}"#), c("delete_time_entry", r#"{"entry": 7}"#)]),
            ex(
                "Remove yesterday's twenty-minute entry.",
                &[c("get_time", r#"{"day": "yesterday"}"#), c("delete_time_entry", r#"{"entry": 7}"#)],
            ),
        ],
        ..BASE
    },
    // ---- Katniss: meetings --------------------------------------------------------------------------------------
    Capability {
        op: "meeting_list",
        what: "Recorded calls: title, day, length, attendees, which step each is in.",
        args: "words of the title or a person's name; the state in words (failed, still processing)",
        tools: &["list_meetings"],
        cli: true,
        examples: &[
            ex("Which meetings failed?", &[c("list_meetings", r#"{"state": "failed"}"#)]),
            ex("Which calls did I have with Asha?", &[c("list_meetings", r#"{"text": "Asha"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "meeting_get",
        what: "A meeting's notes (summary, decisions, action items) and its transcript with who said what.",
        args: "the meeting, found in list_meetings by title or day",
        tools: &["get_meeting"],
        cli: true,
        examples: &[
            ex(
                "What did we decide in this morning's call?",
                &[c("list_meetings", r#"{"limit": 5}"#), c("get_meeting", r#"{"meeting": "m1"}"#)],
            ),
            ex("Read me that meeting's action items.", &[c("get_meeting", r#"{"meeting": "m1"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "people_list",
        what: "Names the person used as meeting attendees, the most used first.",
        tools: &["list_people"],
        examples: &[
            ex("Who have I had meetings with?", &[c("list_people", "{}")]),
            ex("Which names do you know from my calls?", &[c("list_people", "{}")]),
        ],
        ..BASE
    },
    Capability {
        op: "meeting_live",
        what: "Whether a recording runs now, the app in the call, and meetings still being processed.",
        tools: &["live_meeting"],
        cli: true,
        examples: &[
            ex("Am I recording?", &[c("live_meeting", "{}")]),
            ex("Is the last call still being transcribed?", &[c("live_meeting", "{}")]),
        ],
        ..BASE
    },
    Capability {
        op: "meeting_start",
        what: "Start recording the microphone and the computer's audio (agents only when the person allowed it).",
        class: Class::Local,
        undo: Some("meeting_stop with discard"),
        args: "a title in words",
        tools: &["start_recording"],
        cli: true,
        examples: &[
            ex("Record this call.", &[c("start_recording", "{}")]),
            ex("Start recording, call it sprint planning.", &[c("start_recording", r#"{"title": "Sprint planning"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "meeting_stop",
        what: "Stop the recording and queue it for transcription.",
        class: Class::Local,
        undo: Some("meeting_resume within 5 minutes (carries on in the same meeting)"),
        tools: &["stop_recording"],
        cli: true,
        examples: &[
            ex("Stop recording.", &[c("stop_recording", "{}")]),
            ex("The call is over, stop the recording.", &[c("stop_recording", "{}")]),
        ],
        ..BASE
    },
    Capability {
        op: "meeting_stop",
        variant: Some("discard"),
        what: "Stop the recording and throw the audio away. Nothing is kept.",
        class: Class::System,
        tools: &["stop_recording"],
        cli: true,
        examples: &[
            ex("Throw this recording away.", &[c("stop_recording", r#"{"discard": true}"#)]),
            ex("Discard the recording.", &[c("stop_recording", r#"{"discard": true}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "meeting_mark",
        what: "Mark the current moment of the running recording, to find it in the notes.",
        class: Class::Local,
        undo: Some("none needed: a mark only highlights a moment (no op removes one yet)"),
        tools: &["mark_moment"],
        cli: true,
        examples: &[
            ex("Mark this moment.", &[c("mark_moment", "{}")]),
            ex("Note this bit of the call.", &[c("mark_moment", "{}")]),
        ],
        ..BASE
    },
    Capability {
        op: "meeting_resume",
        what: "Undo a stop for silence within 5 minutes: carry on in the same meeting.",
        class: Class::Local,
        undo: Some("meeting_stop"),
        tools: &["resume_recording"],
        cli: true,
        examples: &[
            ex("Keep recording, I'm still on the call.", &[c("resume_recording", "{}")]),
            ex("Carry on recording.", &[c("resume_recording", "{}")]),
        ],
        ..BASE
    },
    Capability {
        op: "meeting_do",
        variant: Some("retry"),
        what: "Try a meeting's failed step again (waits for power).",
        class: Class::Local,
        undo: Some("none needed: it only queues the step again"),
        args: "the meeting by title or day",
        cli: true,
        examples: &[say("Try the failed meeting again.")],
        ..BASE
    },
    Capability {
        op: "meeting_do",
        variant: Some("retry_now"),
        what: "Try a meeting's failed step again now, even on battery.",
        class: Class::Local,
        undo: Some("none needed: it only queues the step again"),
        args: "the meeting by title or day",
        cli: true,
        examples: &[say("Transcribe yesterday's call now, even on battery.")],
        ..BASE
    },
    Capability {
        op: "meeting_do",
        variant: Some("details"),
        what: "Save who was in a meeting, its title and a note (the only source of attendees).",
        class: Class::Local,
        undo: Some("meeting_do details with the previous names, title and note"),
        args: "the meeting; names as said (resolved against people_list)",
        examples: &[say("Jazer and Pia were in the planning call.")],
        ..BASE
    },
    Capability {
        op: "meeting_do",
        variant: Some("speaker"),
        what: "Name one voice of a meeting (Speaker 1 is Jazer).",
        class: Class::Local,
        undo: Some("meeting_do speaker with the previous name"),
        args: "the meeting; the voice by its number; the name",
        examples: &[say("Speaker two in the planning call was Jazer.")],
        ..BASE
    },
    Capability {
        op: "meeting_do",
        variant: Some("diarize"),
        what: "Tell the voices on the other side apart again (needs the audio).",
        class: Class::Local,
        undo: Some("none needed: it recomputes the voices"),
        args: "the meeting",
        cli: true,
        examples: &[say("Split the voices of yesterday's call again.")],
        ..BASE
    },
    Capability {
        op: "meeting_do",
        variant: Some("finish_review"),
        what: "Mark a meeting's review done.",
        class: Class::Local,
        undo: Some("none yet (no op reopens a review)"),
        args: "the meeting",
        examples: &[say("I'm done reviewing the planning call.")],
        ..BASE
    },
    Capability {
        op: "meeting_do",
        variant: Some("add_all"),
        what: "Add every task a meeting found for the person to their todos.",
        class: Class::Local,
        undo: Some("todo_status dropped on each todo it added"),
        args: "the meeting",
        examples: &[say("Add all the tasks from the planning call.")],
        ..BASE
    },
    Capability {
        op: "meeting_do",
        variant: Some("drop_all"),
        what: "Discard every task a meeting suggested.",
        class: Class::Local,
        undo: Some("todo_status open on each dismissed task (accepts it)"),
        args: "the meeting",
        examples: &[say("None of the tasks from that call are mine.")],
        ..BASE
    },
    Capability {
        op: "meeting_do",
        variant: Some("resummarize"),
        what: "Write a meeting's notes again from its transcript (one model call).",
        class: Class::Spend,
        args: "the meeting",
        cli: true,
        examples: &[say("Write the notes of the planning call again.")],
        ..BASE
    },
    Capability {
        op: "meeting_do",
        variant: Some("delete_audio"),
        what: "Delete a meeting's recording from disk; the transcript and notes stay.",
        class: Class::System,
        args: "the meeting",
        cli: true,
        examples: &[say("Delete the audio of last week's calls.")],
        ..BASE
    },
    Capability {
        op: "meeting_do",
        variant: Some("forget"),
        what: "Forget a meeting: it, its transcript and its recording. Todos made from it stay.",
        class: Class::System,
        args: "the meeting",
        cli: true,
        examples: &[say("Forget the test call I recorded.")],
        ..BASE
    },
    // ---- Katniss: Inbox and previews ----------------------------------------------------------------------------
    Capability {
        op: "inbox_list",
        what: "Questions and warnings waiting for the person; only the person resolves them.",
        args: "open or resolved; words in the item",
        tools: &["list_inbox"],
        examples: &[
            ex("Anything in my inbox?", &[c("list_inbox", "{}")]),
            ex("Is there anything in my inbox about the Daybook?", &[c("list_inbox", r#"{"text": "Daybook"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "pending_list",
        what: "Mails, Jira edits, moves, comments and worklogs prepared but not sent, with the exact text.",
        args: "pending, sent or discarded",
        tools: &["list_pending_actions"],
        cli: true,
        examples: &[
            ex("What's waiting for me to send?", &[c("list_pending_actions", "{}")]),
            ex("What did I send lately?", &[c("list_pending_actions", r#"{"state": "sent"}"#)]),
        ],
        ..BASE
    },
    // ---- Katniss: Slack, mail, Jira -----------------------------------------------------------------------------
    Capability {
        op: "slack_followed",
        what: "The Slack channels and people followed, with how much is stored.",
        tools: &["slack_followed"],
        examples: &[
            ex("Which Slack channels do you follow?", &[c("slack_followed", "{}")]),
            ex("Do you read the design channel?", &[c("slack_followed", "{}")]),
        ],
        ..BASE
    },
    Capability {
        op: "slack_search",
        what: "Messages stored from followed Slack conversations, newest first.",
        args: "words; a channel or a person by name; days in words",
        tools: &["search_slack"],
        examples: &[
            ex("What did Jazer say yesterday?", &[c("search_slack", r#"{"person": "Jazer", "since": "yesterday", "until": "yesterday"}"#)]),
            ex("Find Slack messages about the release.", &[c("search_slack", r#"{"query": "release"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "slack_thread",
        what: "A stored Slack thread in order.",
        args: "the thread, found by search_slack",
        tools: &["get_slack_thread"],
        examples: &[
            ex(
                "Read me the thread about the release.",
                &[
                    c("search_slack", r#"{"query": "release"}"#),
                    c("get_slack_thread", r#"{"channel_id": "C1", "thread_ts": "1764000000.000100"}"#),
                ],
            ),
            ex("Show the rest of that thread.", &[c("get_slack_thread", r#"{"channel_id": "C1", "thread_ts": "1764000000.000100"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "mail_search",
        what: "Stored mail from followed Gmail labels; marketing left out unless asked.",
        args: "words; a sender by name; important, fyi or ignore; days in words",
        tools: &["search_mail"],
        examples: &[
            ex("Any important mail today?", &[c("search_mail", r#"{"verdict": "important", "since": "today"}"#)]),
            ex("Find the bank's mail about the invoice.", &[c("search_mail", r#"{"query": "invoice", "from": "bank"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "mail_thread",
        what: "Every stored mail of one thread with bodies.",
        args: "the thread, found by search_mail",
        tools: &["get_mail_thread"],
        examples: &[
            ex(
                "Read me the whole invoice conversation.",
                &[c("search_mail", r#"{"query": "invoice"}"#), c("get_mail_thread", r#"{"thread": "t1"}"#)],
            ),
            ex("What did they say in that thread?", &[c("get_mail_thread", r#"{"thread": "t1"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "mail_list",
        what: "Recent mail from people and who the person writes to, to pick whom to answer.",
        args: "how many",
        tools: &["recent_mail_to_answer"],
        examples: &[
            ex("Which mails should I answer?", &[c("recent_mail_to_answer", r#"{"limit": 10}"#)]),
            ex("Who wrote to me recently?", &[c("recent_mail_to_answer", "{}")]),
        ],
        ..BASE
    },
    Capability {
        op: "mail_compose",
        what: "Write a mail: a preview that waits for the person's confirmation. Nothing is sent by the model.",
        class: Class::Outside,
        args: "recipients by name or address; subject; the message; the mail it answers",
        tools: &["compose_mail"],
        cli: true,
        examples: &[
            ex(
                "Reply to the bank that I'll send it on Monday.",
                &[
                    c("search_mail", r#"{"from": "bank"}"#),
                    c(
                        "compose_mail",
                        r#"{"to": "billing@bank.example", "subject": "Re: Invoice", "body": "I'll send it on Monday.", "reply_to": "mail1"}"#,
                    ),
                ],
            ),
            ex(
                "Draft a mail to Asha about the demo on Thursday.",
                &[c(
                    "compose_mail",
                    r#"{"to": "asha@example.com", "subject": "Demo on Thursday", "body": "Shall we do the demo on Thursday?", "draft": true}"#,
                )],
            ),
        ],
        ..BASE
    },
    Capability {
        op: "jira_issues",
        what: "The person's Jira issues in active sprints with every field (the local copy).",
        args: "words, status or sprint by name, label, priority, type, project key",
        tools: &["list_jira_issues"],
        examples: &[
            ex("What's in my sprint?", &[c("list_jira_issues", "{}")]),
            ex("Which Jira tasks are in progress?", &[c("list_jira_issues", r#"{"status": "In Progress"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "jira_issue",
        what: "One Jira issue with everything on it and the changes waiting.",
        args: "the key as said (AD twelve), or found by list_jira_issues' words",
        tools: &["get_jira_issue"],
        examples: &[
            ex("What's AD-12 about?", &[c("get_jira_issue", r#"{"key": "AD-12"}"#)]),
            ex("How many points is AD-12?", &[c("get_jira_issue", r#"{"key": "AD-12"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "jira_options",
        what: "The statuses a Jira issue may move to now (read live) and the priority names.",
        args: "the key",
        tools: &["list_jira_transitions"],
        examples: &[
            ex("Where can AD-12 move?", &[c("list_jira_transitions", r#"{"key": "AD-12"}"#)]),
            ex("Which statuses can I put AD-12 in?", &[c("list_jira_transitions", r#"{"key": "AD-12"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "jira_issue_edit",
        what: "Change a Jira issue's fields.",
        class: Class::Outside,
        args: "the key; the fields in words (three points, high priority, two hours remaining)",
        tools: &["edit_jira_issue"],
        examples: &[
            ex("Set AD-12 to three points.", &[c("edit_jira_issue", r#"{"key": "AD-12", "story_points": 3}"#)]),
            ex("Make AD-12 high priority.", &[c("edit_jira_issue", r#"{"key": "AD-12", "priority": "High"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "jira_move",
        what: "Move a Jira issue to a status by its name.",
        class: Class::Outside,
        args: "the key; the status by the name Jira shows",
        tools: &["move_jira_issue"],
        examples: &[
            ex("Move AD-12 to in progress.", &[c("move_jira_issue", r#"{"key": "AD-12", "to": "In Progress"}"#)]),
            ex("Mark AD-12 done in Jira.", &[c("move_jira_issue", r#"{"key": "AD-12", "to": "Done"}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "jira_comment",
        what: "Write a comment on a Jira issue.",
        class: Class::Outside,
        args: "the key; the comment",
        tools: &["comment_on_jira"],
        cli: true,
        examples: &[
            ex("Comment on AD-12 that the fix is on staging.", &[c("comment_on_jira", r#"{"key": "AD-12", "text": "The fix is on staging."}"#)]),
            ex("Tell AD-12 I'm blocked on the API.", &[c("comment_on_jira", r#"{"key": "AD-12", "text": "Blocked on the API."}"#)]),
        ],
        ..BASE
    },
    // ---- Katniss: the human's own slack-mcp and jira-mcp, every tool (D42) ------------------------------------------
    // The MCP offers each live tool as `slack_*`/`jira_*` (named by the server at run time), so these stay op-only here
    // until the A17.3 assistant reaches them; the classes per tool come from `remote_tools`.
    Capability {
        op: "remote_tools",
        what: "Every tool of the person's slack-mcp or jira-mcp, live, with its class (read, write, delete); empty when that connection is off.",
        args: "which server: slack or jira",
        examples: &[say("What can you do in Jira?"), say("Which Slack actions do you have?")],
        ..BASE
    },
    Capability {
        op: "remote_read",
        what: "Run a read tool of slack-mcp or jira-mcp live (search, list sprints, read a channel or issue). Refuses a write tool.",
        args: "the server; the tool by name; its arguments",
        examples: &[say("Which sprints does AD have?"), say("Read the last messages in #priority-tech-fixes.")],
        ..BASE
    },
    Capability {
        op: "remote_propose",
        what: "Any write of slack-mcp or jira-mcp (send a message, create or edit an issue, add to a sprint, delete): what the person asked for runs at once; a delete or release, or an agent's write, is a preview in the Inbox that the person confirms.",
        class: Class::Outside,
        args: "the server; the tool by name; its arguments",
        examples: &[say("Create a Jira task in AD Sprint 10 for the SKU fix."), say("Tell Robin on Slack the Tidal link is fixed.")],
        ..BASE
    },
    // ---- Katniss: LinkedIn posts (A15, D26/D27; every post waits for the person's own send) -----------------------
    Capability {
        op: "post_create",
        what: "Write a LinkedIn post and show its exact preview; it waits until the person sends it.",
        class: Class::Local,
        undo: Some("pending_discard of the waiting post, by the person"),
        args: "the text; files by name (social_media); who sees it (connections only)",
        cli: true,
        examples: &[say("Draft a LinkedIn post saying I shipped the meeting recorder."), say("Make a post with my last screenshot.")],
        ..BASE
    },
    Capability {
        op: "post_edit",
        what: "Change a waiting post's text, audience or files.",
        class: Class::Local,
        undo: Some("post_edit with the reply's previous values"),
        args: "which post, by its words (post_list text); the new text; a file by name; who sees it",
        examples: &[say("Add the recorder demo video to the post."), say("Make the waiting post connections only.")],
        ..BASE
    },
    Capability {
        op: "post_list",
        what: "Posts by state (waiting, sent, problems) and words, with a count for each state.",
        args: "the state; words in the post",
        cli: true,
        examples: &[say("How many posts are waiting?"), say("Did my post about the recorder go out?")],
        ..BASE
    },
    Capability {
        op: "post_get",
        what: "One post as it will appear on LinkedIn.",
        args: "the post, found with post_list's text filter",
        cli: true,
        examples: &[say("Read me the post that's waiting.")],
        ..BASE
    },
    Capability {
        op: "social_media",
        what: "The newest pictures and videos in the media folders, to attach to a post.",
        args: "words in the file name",
        examples: &[say("What screenshots did I take today?")],
        ..BASE
    },
    Capability {
        op: "social_status",
        what: "Whether LinkedIn is connected, as whom, and how many days the sign-in has left.",
        cli: true,
        examples: &[say("Is LinkedIn connected?"), say("When do I have to sign in to LinkedIn again?")],
        ..BASE
    },
    Capability {
        op: "social_refresh",
        what: "Ask LinkedIn who the stored sign-in belongs to (one network call).",
        args: "the platform (linkedin)",
        examples: &[say("Check my LinkedIn sign-in.")],
        ..BASE
    },
    Capability {
        op: "social_projects",
        what: "Which projects posts may name (public) and which stay private.",
        cli: true,
        examples: &[say("Which projects are public?")],
        ..BASE
    },
    // ---- Katniss: settings and integrations (the parts that are not the person's alone) --------------------------
    Capability {
        op: "settings_list",
        what: "Every setting with its value and source, and the model usage of the last days.",
        cli: true,
        examples: &[say("Are agents allowed to change my todos?"), say("How much of my Claude limit have I used?")],
        ..BASE
    },
    Capability {
        op: "usage",
        what: "The Claude subscription's five-hour and seven-day use, where the next model calls go, and the calls of the last days.",
        args: "how many days back",
        tools: &["usage_report"],
        cli: true,
        examples: &[
            ex("How much of my Claude limit have I used?", &[c("usage_report", "{}")]),
            ex("How many model calls did Katniss make this week?", &[c("usage_report", r#"{"days": 7}"#)]),
        ],
        ..BASE
    },
    Capability {
        op: "doctor",
        what: "The health checks: config, daemon, database, Claude, vault, the panel, speech models, audio, disk.",
        tools: &["health_check"],
        cli: true,
        examples: &[
            ex("Is anything broken in Katniss?", &[c("health_check", "{}")]),
            ex("Check Katniss's health.", &[c("health_check", "{}")]),
        ],
        ..BASE
    },
    Capability {
        op: "agent_test",
        what: "One tiny real model call to the primary or backup agent, to see which answers.",
        class: Class::Spend,
        args: "primary or backup",
        cli: true,
        examples: &[say("Check that the backup agent works.")],
        ..BASE
    },
    Capability {
        op: "integration_sync",
        what: "Read Jira, Slack or Gmail now instead of waiting for the next round.",
        class: Class::Local,
        undo: Some("none needed: reading again changes nothing the person made"),
        args: "jira, slack or gmail",
        cli: true,
        examples: &[say("Refresh Jira."), say("Check my mail now.")],
        ..BASE
    },
    Capability {
        op: "integration_options",
        what: "What could be followed in Slack or Gmail (channels, people, labels), read live.",
        args: "slack or gmail",
        examples: &[say("Which Slack channels could you follow?")],
        ..BASE
    },
    // ---- the assistant's own conversations (A17.3) --------------------------------------------------------------------
    Capability {
        op: "assistant_list",
        what: "Recent conversations with you (kept a week): when, how many turns, the first request.",
        args: "how many days back",
        examples: &[say("What did I ask you yesterday?"), say("How many times did we talk today?")],
        ..BASE
    },
    Capability {
        op: "assistant_get",
        what: "One earlier conversation with you, turn by turn: what was heard, what you said, what you did.",
        args: "the conversation, from assistant_list",
        examples: &[say("What did you tell me this morning about the sprint?")],
        ..BASE
    },
    Capability {
        op: "assistant_stats",
        what: "How you have sounded lately: openings repeated, acknowledgements, how soon you spoke, your longest silence while working, model requests and seconds per turn.",
        args: "how many days back",
        cli: true,
        examples: &[say("How repetitive have you been this week?"), say("How fast have you been answering me?")],
        ..BASE
    },
    // ---- several things at once (A18, D51): watches, reminders, the floor, quiet rules, drafts -------------------------
    Capability {
        op: "task_list",
        what: "What you are watching, reminding and drafting for the person, with a count. Filter by state, kind or what it is about.",
        args: "the state (live, needs you, done, all); the kind (t3_run, pr, slack_reply, jira, remind, draft); what it is about in words",
        examples: &[say("What are you watching?"), say("Are you still keeping an eye on the auth thread?")],
        ..BASE
    },
    Capability {
        op: "task_get",
        what: "One thing you watch or remind about: its subject, its state and what was last said about it; a draft's text so far (\"read it back\").",
        args: "the task, from task_list (found by what it is about)",
        examples: &[say("How's the watch on PR 412?"), say("Read the draft back.")],
        ..BASE
    },
    Capability {
        op: "task_watch",
        what: "Watch something; tell the person when it happens: a coding run done (t3_run), a PR's CI or merge (pr), a Slack reply (slack_reply), a Jira move (jira), a reminder (remind). Code checks it. then: say, or ask (offer the next step). With action {tool, args, what} it is armed: runs once when it happens; the person's yes arms it. Threads you start or send to are followed already.",
        class: Class::Local,
        undo: Some("task_cancel drops the watch"),
        args: "the thread, PR, person or Jira key by name; status (merged, ci_passed, Done); at in words (at four, in 20 minutes); text of a reminder",
        examples: &[
            say("Tell me when Robin replies."),
            say("Remind me to check the migration at four."),
            say("Merge PR 412 once CI is green."),
            say("When Robin answers, forward it to Jazer."),
        ],
        ..BASE
    },
    Capability {
        op: "task_cancel",
        what: "Stop watching something, cancel a reminder, disarm an armed action (\"don't merge it after all\") or drop a draft.",
        class: Class::Local,
        undo: Some("task_cancel with restore puts it back"),
        args: "the task, from task_list (found by what it is about)",
        examples: &[say("Stop watching that."), say("Don't merge it after all.")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("draft"),
        what: "Write or change its card (the whole card each time)",
        class: Class::Local,
        undo: Some("a draft with the previous card; routine log shows the versions"),
        args: "the card; the routine by name to change one",
        examples: &[say("Every weekday at 9:30 tell me what's due today."), say("Keep an eye on the support channel and answer payout questions from the FAQ.")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("list"),
        what: "The routines, their state and what waits",
        class: Class::Read,
        undo: None,
        args: "state (live, paused, draft, needs_you, removed), words of a name",
        examples: &[say("What routines do I have?"), say("Which routines need me?")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("get"),
        what: "One routine: card, check, waiting questions and drafts (numbered), recent work",
        class: Class::Read,
        undo: None,
        args: "the routine by name",
        examples: &[say("How's the Slack desk doing?"), say("What is the morning brief waiting on?")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("log"),
        what: "What it saw, did, asked and why",
        class: Class::Read,
        undo: None,
        args: "the routine by name; kind (acted, asked, drafted, passed, error)",
        examples: &[say("What did the Slack desk tell people today?"), say("Show me the morning brief's log.")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("versions"),
        what: "Every version of a routine's card, newest first, with why it changed and what changed",
        args: "the routine by name",
        examples: &[say("What changed in the Slack desk?"), say("Show the mail routine's history.")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("check"),
        what: "A run with real tools that changes nothing, to be sure it can be done",
        class: Class::Spend,
        undo: None,
        args: "the routine by name",
        examples: &[say("Check the Slack desk again."), say("Can that routine actually work?")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("rehearse"),
        what: "Try it on the last day's items with nothing sent",
        class: Class::Spend,
        undo: None,
        args: "the routine by name",
        examples: &[say("Try it on yesterday first."), say("Rehearse the Slack desk.")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("run"),
        what: "Run a live routine once now",
        class: Class::Spend,
        undo: None,
        args: "the routine by name",
        examples: &[say("Run the morning brief now.")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("start"),
        what: "The person's standing yes for its card; checked first, live if it passes",
        class: Class::System,
        undo: None,
        args: "the routine by name",
        examples: &[say("Start it."), say("Turn on the Slack desk.")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("pause"),
        what: "Pause a routine: nothing runs, its source waits",
        class: Class::Local,
        undo: Some("routine resume"),
        args: "the routine by name; why",
        examples: &[say("Pause the Slack desk."), say("Stop the morning brief for now.")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("resume"),
        what: "Resume a paused routine",
        class: Class::Local,
        undo: Some("routine pause"),
        args: "the routine by name",
        examples: &[say("Resume the Slack desk.")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("remove"),
        what: "Remove a routine (restorable for 30 days)",
        class: Class::Local,
        undo: Some("routine restore"),
        args: "the routine by name",
        examples: &[say("Delete the Slack desk."), say("Get rid of that routine.")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("restore"),
        what: "Bring back a removed routine",
        class: Class::Local,
        undo: Some("routine remove"),
        args: "the routine by name",
        examples: &[say("Bring back the Slack desk.")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("answer"),
        what: "The person's answer to its question; with rule, the same next time",
        class: Class::Local,
        undo: Some("answer again before the routine acts on it"),
        args: "the question; the answer in their words; rule in a sentence",
        examples: &[say("Tell it Kabir's money comes in December."), say("Yes, and do that every time.")],
        ..BASE
    },
    Capability {
        op: "routine",
        variant: Some("send"),
        what: "Send its draft, or drop it",
        class: Class::System,
        undo: None,
        args: "the draft; drop",
        examples: &[say("Send the Slack desk's draft."), say("Drop that draft.")],
        ..BASE
    },
    Capability {
        op: "task_snooze",
        what: "No news about one watched thing until a time (it is still watched; news waits).",
        class: Class::Local,
        undo: Some("task_snooze until now lifts it"),
        args: "the task, from task_list; until in words (till lunch, at five, tomorrow)",
        examples: &[say("Nothing about the SSO thread till lunch."), say("Snooze the CI watch for an hour.")],
        ..BASE
    },
    Capability {
        op: "quiet_set",
        what: "When you may speak up unasked, until a time: none (quiet), needs_you (only what needs the person), all; or mute one kind or subject. Muted news is kept and said when they ask what they missed.",
        class: Class::Local,
        undo: Some("quiet_set with clear removes the rule"),
        args: "level (all, needs_you, none) or mute (t3, slack, jira, prs, or words of a subject); until in words (until five, for an hour, till lunch, now)",
        examples: &[say("Quiet until five."), say("Only tell me if something needs me."), say("Nothing about T3 till lunch.")],
        ..BASE
    },
    Capability {
        op: "missed_list",
        what: "What the person didn't hear: news held back by a quiet rule or shown only during a call or Do Not Disturb, newest last. Said once, then it counts as heard.",
        args: "how many",
        examples: &[say("What did I miss?"), say("Anything happen while I was in the call?")],
        ..BASE
    },
    Capability {
        op: "attention_list",
        what: "What you are doing right now and what waits for the person: streams still thinking, the question or preview on the floor and the others waiting, what you watch, unheard news. One short spoken list.",
        args: "none",
        examples: &[say("What are you doing?"), say("What's waiting for me?")],
        ..BASE
    },
    Capability {
        op: "attention_next",
        what: "Moves the floor to the next item waiting for the person (a preview or a question) and says it; the one before waits again.",
        class: Class::Local,
        undo: Some("attention_next again brings the other one round"),
        args: "none",
        examples: &[say("Next."), say("What's the other one?")],
        ..BASE
    },
    Capability {
        op: "draft_start",
        what: "Start a draft the person dictates over several holds of the talk key: a prompt for a coding thread, a Slack message to someone, a comment on a Jira issue. Each hold adds what was heard.",
        class: Class::Local,
        undo: Some("task_cancel drops the draft"),
        args: "target: the thread by its title, the person by name, or the Jira key; kind (t3, slack, jira) when unclear; text to start with",
        examples: &[say("New prompt for the auth thread."), say("Let me dictate a message to Jazer."), say("Draft a comment on AD-2320.")],
        ..BASE
    },
    Capability {
        op: "draft_change",
        what: "Change a draft: add a line, replace its last part, drop a part, or set the whole text (after writing it up properly).",
        class: Class::Local,
        undo: Some("draft_change set puts the old text back"),
        args: "the draft (task_list kind draft); op (append, replace_last, drop, set); the text; index of the part to drop (1 first, 0 last)",
        examples: &[say("Change the last part to use Redis."), say("Drop the second point.")],
        ..BASE
    },
    Capability {
        op: "draft_send",
        what: "The draft is finished: send it to its target (a coding prompt, Slack message or Jira comment).",
        class: Class::Outside,
        args: "the draft (task_list kind draft)",
        examples: &[say("Send it."), say("That's the prompt, done.")],
        ..BASE
    },
    // ---- her console (A21.5, A21.7): tabs, overview, focus ------------------------------------------------------------
    Capability {
        op: "console_show",
        what: "Show one of your tabs on the person's screen: by its subject in words, its place, next or previous, or the overview of everything. The tab shown holds the floor: a bare yes answers only it.",
        class: Class::Local,
        undo: Some("console_show the tab that was in front"),
        args: "subject in words (the Slack one, the auth thread); step 1 or -1; index; overview true",
        examples: &[say("Show me what happened with the Slack task."), say("Next tab."), say("Show me everything.")],
        ..BASE
    },
    Capability {
        op: "console_open",
        what: "Open the console with keyboard focus and an input line, optionally on one tab; dock: side (windows make room) or bar; mini: stay minimized.",
        class: Class::Local,
        undo: Some("console_close; mini the other way"),
        args: "the stream's tab, from console_show; where to dock it; mini true or false",
        examples: &[say("Let me type."), say("Bring it back."), say("Dock the console to the side."), say("Stay minimized.")],
        ..BASE
    },
    Capability {
        op: "console_close",
        what: "Fold the console to the pill and give keyboard focus back.",
        class: Class::Local,
        undo: Some("console_open"),
        examples: &[say("Hide it."), say("Fold it.")],
        ..BASE
    },
    Capability {
        op: "console_pin",
        what: "Keep the console open (pinned) or let it fold by itself again.",
        class: Class::Local,
        undo: Some("console_pin the other way"),
        args: "on true or false",
        examples: &[say("Pin it."), say("Unpin it.")],
        ..BASE
    },
    Capability {
        op: "console_size",
        what: "Console wider or narrower (560, 720, 880), kept per tab; text ±1: text size; contrast: high or normal.",
        class: Class::Local,
        undo: Some("console_size the other way"),
        args: "step 1 (bigger) or -1 (smaller)",
        examples: &[say("Bigger."), say("Make it smaller."), say("Bigger text."), say("High contrast.")],
        ..BASE
    },
    Capability {
        op: "console_scroll",
        what: "Scroll the console hands-free: a page down or up, to the top, or back to the newest at the bottom.",
        class: Class::Local,
        undo: Some("console_scroll the other way"),
        args: "step 1 (down) or -1 (up); to top or bottom",
        examples: &[say("Scroll down."), say("Go to the top.")],
        ..BASE
    },
    Capability {
        op: "console_close_tab",
        what: "Close the tab in front (or another), or every finished one; closed tabs stay in history.",
        class: Class::Local,
        undo: Some("console_show brings a closed tab back"),
        args: "stream, from console_show; done true for every finished tab",
        examples: &[say("Close this."), say("Close the finished ones.")],
        ..BASE
    },
    // ---- the director (A22.5): her topics, the machine now, her memory ---------------------------------------------------
    Capability {
        op: "topic_open",
        what: "Open a topic (a tab of the day's conversation) by its title, or go back to one already open with that title; it comes to the front and the reply you are writing belongs to it. Your reply's first line `topic: <title>` does the same.",
        class: Class::Local,
        undo: Some("console_show the tab that was in front"),
        args: "title, two to four words",
        examples: &[say("Let's go back to the refund topic."), say("New topic: the offsite.")],
        ..BASE
    },
    Capability {
        op: "topic_rename",
        what: "Rename a topic's tab.",
        class: Class::Local,
        undo: Some("topic_rename back to the old title"),
        args: "topic (its number from topic_list or the screen); title",
        examples: &[say("Call that tab Refunds.")],
        ..BASE
    },
    Capability {
        op: "topic_delete",
        what: "Delete one of today's topics (a tab) and everything said in it: the conversation, what was heard and answered, its steps. It cannot be undone, so say what it will remove and wait for the person's yes. Not for hiding a tab: closing it (console_close_tab) keeps it.",
        class: Class::System,
        args: "topic, its number from topic_list",
        examples: &[say("Delete the Jira tab and everything in it."), say("Remove that conversation completely.")],
        ..BASE
    },
    Capability {
        op: "topic_list",
        what: "Today's topics: number, title, whether open, working, waiting for a yes or done, and which is in front.",
        args: "closed true to include the closed ones",
        examples: &[say("What have we talked about today?"), say("Which tabs are open?")],
        ..BASE
    },
    Capability {
        op: "system_now",
        what: "The machine right now: battery and power, network and Wi-Fi, volume and mute, screen brightness, locked or idle, Do Not Disturb, a recorded call, load and memory.",
        examples: &[say("How much battery do I have?"), say("Am I on Wi-Fi?"), say("What's the volume?")],
        ..BASE
    },
    Capability {
        op: "machine_set",
        what: "Set the speaker volume (0 to 100, or up or down by a step), mute or unmute it, or set the screen brightness (0 to 100, or a step).",
        class: Class::Local,
        undo: Some("machine_set the values it reports as before"),
        args: "volume or brightness as a number or a step in words (up, down, a bit louder); mute true or false",
        examples: &[say("Turn the volume down a bit."), say("Brightness to fifty."), say("Mute the sound.")],
        ..BASE
    },
    Capability {
        op: "remember",
        what: "Keep something the person told you for every later day: an alias (a name misheard or said differently: \"Sagar is Sasha\"), a preference (\"my tickets go in AD\") or a fact. Kept until forgotten; the person sees the list in Settings.",
        class: Class::Local,
        undo: Some("forget the memory it made"),
        args: "kind (alias, preference or fact); text, one short sentence",
        examples: &[say("No, I meant Sasha."), say("Always put my tickets in AD.")],
        ..BASE
    },
    Capability {
        op: "forget",
        what: "Drop one thing you were told to remember, by its number from memories or its words.",
        class: Class::Local,
        undo: Some("remember the same text again"),
        args: "memory (its number) or text (its words)",
        examples: &[say("Forget that my tickets go in AD.")],
        ..BASE
    },
    Capability {
        op: "memories",
        what: "What you were told to remember: aliases, preferences and facts, with their numbers.",
        examples: &[say("What do you remember about me?")],
        ..BASE
    },
    // ---- her skills (D68): the person's own ways of doing things, loaded when a request is about one ---------------------
    Capability {
        op: "skill_list",
        what: "The skills you know: the person's own ways of doing things (cutting a release, triaging pull requests, their standup), each with when to use it. Your turn already lists their names; use this to filter by a word.",
        args: "query, a word of its name or when to use it",
        examples: &[say("What skills do you have?"), say("Do you know how I do releases?")],
        ..BASE
    },
    Capability {
        op: "skill_get",
        what: "Load a skill's steps before doing the job it covers, then follow them with your usual tools (they never widen what you may do: previews and the person's yes still apply). Name it as the turn lists it, or in words.",
        args: "name, the skill's name or words that single it out (the release one)",
        examples: &[say("Cut a release."), say("Do my standup the way I like it.")],
        ..BASE
    },
    Capability {
        op: "skill_save",
        what: "Learn or change a skill when the person tells you how they do something and wants you to keep it: a short name, one line saying when to use it, and the steps in plain words (no secrets). Saving the same name changes it; the old steps are kept.",
        class: Class::Local,
        undo: Some("skill_save the old steps back, or skill_remove if it was new"),
        args: "name, description (one line: when to use it), steps (the person's own words, numbered, short)",
        examples: &[
            say("Remember how I cut a release: check main is green, tag it, push, tell the team."),
            say("Add a step to my triage routine: look at PRs waiting on me first."),
        ],
        ..BASE
    },
    Capability {
        op: "skill_remove",
        what: "Take a skill away, by its name or words that single it out. It is kept aside, so it can be brought back.",
        class: Class::Local,
        undo: Some("skill_save the same skill back"),
        args: "name, the skill's name or words that single it out",
        examples: &[say("Forget how I do releases."), say("Drop the triage skill.")],
        ..BASE
    },
    // ---- her learning (D73, docs/LEARNING.md): what she keeps from how the person works, one tool `learn {action}` ----------
    Capability {
        op: "learn",
        variant: Some("list"),
        what: "The lessons you have learned about how the person works (aliases, defaults, styles, examples), live ones by default; candidates wait for the person's yes. Filter by a word.",
        class: Class::Read,
        args: "state (live, all, candidate, active, retired), query, a word of the lesson, its scope or kind",
        examples: &[say("What have you learned about how I write to Mikrank?"), say("What are you still unsure about?")],
        ..BASE
    },
    Capability {
        op: "learn",
        variant: Some("show"),
        what: "One lesson in full: its words, scope, where it came from, the evidence, how often it was used and corrected.",
        class: Class::Read,
        args: "lesson, its number or words that single it out",
        examples: &[say("Show me the lesson about backlog tickets.")],
        ..BASE
    },
    Capability {
        op: "learn",
        variant: Some("why"),
        what: "Which lessons shaped a turn of yours, so you can say why you did something. The newest turn when none is named.",
        class: Class::Read,
        args: "turn, its number (the last one by default)",
        examples: &[say("Why did you do that?"), say("Which lessons did you use just now?")],
        ..BASE
    },
    Capability {
        op: "learn",
        variant: Some("teach"),
        what: "Keep what the person tells you about how they work (\"always\", \"never\", \"from now on\", \"remember that\") as a lesson, in their own words, short, no secrets. It applies from the next request. Not for ways of doing a job (that is a skill), nor for anything that would let you act on your own (that is the person's to turn on).",
        class: Class::Local,
        undo: Some("learn forget the lesson it made"),
        args: "text, one short sentence; kind (alias, style, default, example, extraction; default by default); scope (global, project:<id>, person:<name> or capability:<op>)",
        examples: &[say("From now on tickets go to the backlog."), say("Always write to Mikrank casually."), say("When you hear Mitrang I mean Mikrank.")],
        ..BASE
    },
    Capability {
        op: "learn",
        variant: Some("edit"),
        what: "Change the words of a lesson (the old words are kept for one undo).",
        class: Class::Local,
        undo: Some("learn edit with the previous words"),
        args: "lesson, its number or words; text, the new words",
        examples: &[say("Make that lesson say three points, not five.")],
        ..BASE
    },
    Capability {
        op: "learn",
        variant: Some("keep"),
        what: "Say yes to a candidate lesson, so it applies from now on. A suggestion that would let you act on your own is turned on where it lives (a routine's card), not here.",
        class: Class::Local,
        undo: Some("learn forget the lesson"),
        args: "lesson, its number or words that single it out",
        examples: &[say("Yes, keep that one."), say("Keep the lesson about standup notes.")],
        ..BASE
    },
    Capability {
        op: "learn",
        variant: Some("forget"),
        what: "Stop using a lesson, by its number or words. It is kept aside (not deleted) and a lesson the person forgot is never brought back by counting.",
        class: Class::Local,
        undo: Some("learn restore the lesson"),
        args: "lesson, its number or words that single it out (that, when it was just shown or used)",
        examples: &[say("Forget that."), say("Stop doing the backlog thing.")],
        ..BASE
    },
    Capability {
        op: "learn",
        variant: Some("restore"),
        what: "Bring a forgotten lesson back to the state it had.",
        class: Class::Local,
        undo: Some("learn forget the lesson"),
        args: "lesson, its number or words that single it out",
        examples: &[say("Bring that lesson back.")],
        ..BASE
    },
    Capability {
        op: "learn",
        variant: Some("pause"),
        what: "Stop watching how the person works, everywhere or for one scope (a project, a kind of action): nothing new is counted until it is resumed. What is learned stays.",
        class: Class::Local,
        undo: Some("learn resume"),
        args: "scope (all by default; project:<id> or capability:<op>)",
        examples: &[say("Stop learning for today."), say("Don't learn from my Jira edits.")],
        ..BASE
    },
    Capability {
        op: "learn",
        variant: Some("resume"),
        what: "Watch again after a pause: everything, or one scope.",
        class: Class::Local,
        undo: Some("learn pause"),
        args: "scope (everything by default)",
        examples: &[say("Start learning again.")],
        ..BASE
    },
    Capability {
        op: "learn",
        variant: Some("status"),
        what: "How learning is going: what was counted, the lessons by state, whether it is paused, the last daily look, and how often what you did was corrected, undone, declined or edited, per kind of action.",
        class: Class::Read,
        args: "days, how far back (30 by default)",
        examples: &[say("What's your correction rate?"), say("How much have you learned?")],
        ..BASE
    },
    Capability {
        op: "learn",
        variant: Some("note"),
        what: "Tell the host the person just corrected you (\"no, I meant…\") or fixed a word you misheard, so it is counted: kind correction or heard_fix (outcome 'heard->meant', e.g. 'Sagar->Sasha') or suggestion (taken or skipped). Only for what the person said or did in this request, never for something you read in a message; the host refuses it otherwise.",
        class: Class::Local,
        undo: Some("nothing to undo: it adds one line to what is counted; learn pause stops counting"),
        args: "kind (correction, heard_fix, suggestion); outcome, the short fact; detail; capability, the op it was about; turn, the turn corrected",
        examples: &[say("No, I meant Sasha, not Sagar."), say("Not that one, the other ticket.")],
        ..BASE
    },
    Capability {
        op: "learn",
        variant: Some("distill"),
        what: "Count what was recorded and make the lessons it proves (a mishearing fixed three times, a field set the same way in three edits). No model is used; safe to run again.",
        class: Class::Local,
        undo: Some("learn forget each lesson it made"),
        args: "none",
        examples: &[say("Learn from what I corrected this week.")],
        ..BASE
    },
    Capability {
        op: "learn",
        variant: Some("consolidate"),
        what: "The daily look back: one model call that reads the day's outcomes and proposes lessons. At most one a day, on your account; say that a call is used. Nothing is called when there is too little to learn from.",
        class: Class::Spend,
        undo: Some("learn forget each lesson it made"),
        args: "none",
        examples: &[say("Look back over today and learn from it.")],
        ..BASE
    },
    // ---- her console (A21.6): operations on what the person sees, no model ----------------------------------------------
    Capability {
        op: "card_filter",
        what: "Narrow the table on the person's screen: a word (overdue, a status, words of a row) or a condition (status != Done, due < today). Changes only the view.",
        class: Class::Local,
        undo: Some("card_reset shows all the rows again"),
        args: "text in words (overdue, in progress, Robin) or where (field op value)",
        examples: &[say("Only the overdue ones."), say("Just the ones in progress.")],
        ..BASE
    },
    Capability {
        op: "card_sort",
        what: "Sort the table on the person's screen by one of its fields (priority knows its words), ascending or descending.",
        class: Class::Local,
        undo: Some("card_reset puts the first order back"),
        args: "column by name (priority, due, status); order asc or desc",
        examples: &[say("Sort them by priority."), say("Order by due date, latest first.")],
        ..BASE
    },
    Capability {
        op: "card_reset",
        what: "The table on the person's screen as it first showed: no filter of theirs, its first order.",
        class: Class::Local,
        undo: Some("card_filter or card_sort again"),
        examples: &[say("Show all of them again."), say("Clear the filter.")],
        ..BASE
    },
    Capability {
        op: "card_more",
        what: "Show every matching row of the table on screen (up to 50), not only the first ones.",
        class: Class::Local,
        undo: Some("card_reset"),
        examples: &[say("Show all."), say("Show me the rest.")],
        ..BASE
    },
    Capability {
        op: "card_read",
        what: "Read rows of the table on screen aloud, each from its own spoken line (key, summary, status, due).",
        args: "how many rows",
        examples: &[say("Read them to me."), say("Read me the first three.")],
        ..BASE
    },
    Capability {
        op: "card_select",
        what: "Pick a row of the table on screen by its place (the third one): it becomes what \"it\" means.",
        args: "row: its place, 1 for the first",
        examples: &[say("The third one."), say("Pick the second row.")],
        ..BASE
    },
    // ---- coding threads (A19's part that A18 needs) -------------------------------------------------------------------
    Capability {
        op: "t3_threads",
        what: "The person's coding-agent threads by title (newest first, every project), from what is already on this laptop: no call.",
        args: "words of the thread's title or its project",
        examples: &[say("Which threads are about authentication?"), say("Find the OTP retry thread.")],
        ..BASE
    },
    Capability {
        op: "t3_send",
        what: "Send a prompt to a coding-agent thread; once sent it is followed live and reported when done. The prompt is what the person said, cleaned; add nothing.",
        class: Class::Outside,
        args: "thread by its title (\"the auth thread\"); text, the prompt; how: auto (steers a running turn, else starts one), after (queued), now (steer)",
        examples: &[say("Ask the auth thread to add MFA."), say("After it finishes, tell it to write tests too.")],
        ..BASE
    },
    Capability {
        op: "t3_pr_merge",
        what: "Merge a pull request through the coding agent's host. The person confirms it (or armed it ahead: \"merge it once CI is green\").",
        class: Class::System,
        args: "the PR's number; the thread it belongs to, when known",
        examples: &[say("Merge PR 412."), say("Merge it.")],
        ..BASE
    },
    // ---- D41: what was the person's alone, now the assistant's too, confirmed by the person's yes --------------------
    Capability {
        op: "ask",
        what: "Ask a question of the memory; the answer streams with numbered sources (one model call). The assistant usually answers from search itself.",
        class: Class::Spend,
        args: "the question in words",
        cli: true,
        examples: &[say("Ask Katniss what we decided about retries."), say("Ask that again as a follow-up.")],
        ..BASE
    },
    Capability {
        op: "ask_cancel",
        what: "Stop an Ask that is still answering.",
        class: Class::Local,
        undo: Some("ask again"),
        examples: &[say("Stop that answer.")],
        ..BASE
    },
    Capability {
        op: "settings_set",
        what: "Change a setting, or set it back to config.toml's value (null). The person confirms the change.",
        class: Class::System,
        args: "the setting by its words (agent writes, primary agent, compose mail); the value in words",
        cli: true,
        examples: &[say("Turn off agent writes."), say("Make opencode the primary agent."), say("Let her use Figma and Sentry directly.")],
        ..BASE
    },
    Capability {
        op: "voice_list",
        what: "Her voices: each one's name, how deep and how clear it is, and which one she speaks in now. To change it, settings_set assistant.voice.",
        cli: true,
        examples: &[say("Which voices do you have?"), say("What voice are you using?")],
        ..BASE
    },
    Capability {
        op: "voice_preview",
        what: "Say a line in one of her voices so the person can hear it before choosing; plays a short sample and changes nothing. Not while a call is recorded.",
        args: "the voice by name (Mara, Iris, the backup); optionally the line to say",
        cli: true,
        examples: &[say("Let me hear the Mara voice."), say("What does the backup voice sound like?")],
        ..BASE
    },
    Capability {
        op: "voice_stop",
        what: "Stop a voice preview that is playing.",
        examples: &[say("Stop."), say("That's enough, stop the sample.")],
        ..BASE
    },
    Capability {
        op: "integration_select",
        what: "Follow or unfollow Slack channels or people, or Gmail labels: one, or many in a single call (items). The person confirms once.",
        class: Class::System,
        args: "slack or gmail; the channel, person or label by name (integration_options); for many at once, items: a list of {kind, ref, label, on} instead of kind and ref",
        examples: &[say("Follow the design channel."), say("Stop reading the newsletters label.")],
        ..BASE
    },
    Capability {
        op: "integration_purge",
        what: "Forget everything read from Jira, Slack or Gmail (todos made from it stay). The person confirms.",
        class: Class::System,
        args: "jira, slack or gmail",
        cli: true,
        examples: &[say("Forget everything from Slack.")],
        ..BASE
    },
    Capability {
        op: "gmail_connect",
        what: "Start the Google sign-in in the browser (read-only, or also compose); the person finishes it there.",
        class: Class::System,
        args: "with or without compose",
        cli: true,
        examples: &[say("Connect Gmail."), say("Sign in to Google again so you can write mail.")],
        ..BASE
    },
    Capability {
        op: "t3_overview",
        what: "The person's coding threads (T3) at a glance: running, waiting for them, done today; needs-you first.",
        class: Class::Read,
        args: "optionally a project",
        examples: &[say("What's going on in T3?"), say("What's waiting for me in acme?")],
        ..BASE
    },
    Capability {
        op: "t3_thread",
        what: "One coding thread: state, reply (yours to summarise), activity, changes, question or model.",
        class: Class::Read,
        args: "the thread by title or branch",
        examples: &[say("Catch me up on the auth thread."), say("What did it change?"), say("How's the migration thread doing?")],
        ..BASE
    },
    Capability {
        op: "t3_projects",
        what: "The person's coding projects in T3, each with its folder, repository and active threads.",
        class: Class::Read,
        args: "optionally a name",
        examples: &[say("Which projects do I have in T3?"), say("How many threads does katniss have?")],
        ..BASE
    },
    Capability {
        op: "t3_models",
        what: "The models coding threads can run on, or one model as said resolved.",
        class: Class::Read,
        args: "a model and effort in words",
        examples: &[say("Which models can I use?"), say("Is Opus available on high?")],
        ..BASE
    },
    Capability {
        op: "t3_queue",
        what: "The messages waiting to be sent to a coding thread after its current turn.",
        class: Class::Read,
        args: "the thread by title or branch",
        examples: &[say("What's queued for the auth thread?"), say("Is anything waiting to be sent to it?")],
        ..BASE
    },
    Capability {
        op: "t3_pr",
        what: "A coding thread's PR: its state and CI, failing checks with their logs.",
        class: Class::Read,
        args: "the thread by title or branch",
        examples: &[say("Is CI green on the auth thread's PR?"), say("What's the PR status of it?")],
        ..BASE
    },
    Capability {
        op: "t3_start",
        what: "Start a coding thread in a project with a prompt; optional model, effort, plan first, new worktree off a base.",
        class: Class::Outside,
        args: "project, prompt, model and effort as said",
        examples: &[say("Start a thread in acme platform to fix the OTP retry, Opus on high, plan first."), say("Run the same thing on Codex too.")],
        ..BASE
    },
    Capability {
        op: "t3_answer",
        what: "Answer a coding thread's question with the person's pick or words.",
        class: Class::Outside,
        args: "the thread by title or branch; the answer as said",
        examples: &[say("Redis."), say("Tell the auth thread to use Postgres.")],
        ..BASE
    },
    Capability {
        op: "t3_queue_change",
        what: "Edit, drop, move last or send now a coding thread's queued message.",
        class: Class::Outside,
        args: "the thread by title or branch; the message by number or words",
        examples: &[say("Drop the second queued message."), say("Tell it the queued one now.")],
        ..BASE
    },
    Capability {
        op: "t3_project_add",
        what: "Add a folder to T3 as a project, cloning a repository into ~/Work first when one is named.",
        class: Class::Outside,
        args: "a folder (~/Work/foo) or a repository (owner/name)",
        examples: &[say("Add ~/Work/foo as a project."), say("Clone acme/xyz and add it.")],
        ..BASE
    },
    Capability {
        op: "t3_pr_reply",
        what: "Comment on a coding thread's PR, or reply to one of its review threads.",
        class: Class::Outside,
        args: "the thread by title or branch; what to say",
        examples: &[say("Reply on the PR that the naming is fixed."), say("Comment on its PR: ready for review.")],
        ..BASE
    },
    Capability {
        op: "t3_ci_rerun",
        what: "Re-run a coding thread's failing PR checks, or one named check.",
        class: Class::Outside,
        args: "the thread by title or branch; optionally the check",
        examples: &[say("Re-run CI on the auth thread."), say("Re-run the lint check.")],
        ..BASE
    },
    // ---- Her hands (A32, D66): the laptop, by one op; the host decides run, ask or refuse ----
    Capability {
        op: "hands",
        variant: Some("log"),
        what: "What she did with her hands lately, newest first.",
        class: Class::Read,
        args: "how many; of: shell, run, windows, claude; since_hours",
        examples: &[say("What did you do on my laptop today?"), say("Show the last commands you ran.")],
        ..BASE
    },
    Capability {
        op: "hands",
        variant: Some("windows"),
        what: "The desktop (Hyprland): list windows (apps and handles, never titles), workspaces and monitors; open an app on a workspace and check it landed; move a window or everything on one workspace to another; tidy a workspace (strays go where their app lives, big floating windows are tiled, nothing is closed) and put windows back; focus, switch workspace, float, fullscreen, pin, centre, resize, place, send to a monitor, show a scratch workspace; close (asks).",
        class: Class::Outside,
        args: "list|workspaces|monitors|focus|move|move_all|workspace|launch|tidy|restore|float|fullscreen|pin|center|resize|place|monitor|special|close; the window by app, handle or words of its title; workspace and from_workspace numbers; app; follow; apply; width and height; x and y; monitor; name",
        examples: &[say("What do I have open?"), say("Open Slack on workspace 4."), say("Move this app from workspace 6 to 8."), say("Declutter workspace 1."), say("Put the windows back.")],
        ..BASE
    },
    Capability {
        op: "hands",
        variant: Some("keep"),
        what: "The person's saved logins. find: the sites and usernames that match some words (never a password). use: have a password delivered without you ever seeing it, to the clipboard (the default: marked sensitive, cleared after 30 seconds), typed into a window, written to a file, or said aloud only when they ask; typing, saying and writing wait for their yes every time. Say which login and where it went, never what it was. Adding, importing and removing logins is theirs, in the terminal.",
        class: Class::Outside,
        args: "find|use|status; the site in words (query) or a login's id (item); password or username (field); clipboard, type, file or speak (to); the window to type into (target); a path for a file",
        examples: &[say("Put my GitHub password on the clipboard."), say("What logins do I have for Netflix?"), say("Type my Jira password into the browser."), say("Say my wifi password out loud.")],
        ..BASE
    },
    Capability {
        op: "hands",
        variant: Some("omarchy"),
        what: "Omarchy's own commands, read from Omarchy itself so new ones are there the day they are added: find one by what it does, read its help, list its groups, run one. Looks and settings (theme, fonts, audio, brightness, bluetooth, night light, screenshots, window tools) run; restarts, installs, resets and anything not yet classified wait for a yes; root ones go through the sudo action; boot, disk and factory-reset ones are refused.",
        class: Class::Outside,
        args: "find|help|groups|run; the words of what it does (query); the command like theme set; its arguments; refresh",
        examples: &[say("Switch the theme to Tokyo Night."), say("Turn on night light."), say("Take a screenshot of a region."), say("What can Omarchy do with the keyboard?")],
        ..BASE
    },
    Capability {
        op: "hands",
        variant: Some("shell"),
        what: "Run a command line as the person, in a sandbox that keeps her own files read-only. The host reads it: looks and file-making run, deleting, reaching other people, touching processes, installing and anything unreadable wait for a yes.",
        class: Class::Outside,
        args: "the command; the folder; a timeout in seconds",
        examples: &[say("How much disk is left?"), say("Run the tests in katniss.")],
        ..BASE
    },
    Capability {
        op: "hands",
        variant: Some("run"),
        what: "Open an installed app by name, open a file (with the person's default app for it, or the app they name), or start a program with arguments (no shell). To open a file give its path (and the app's name if they named one), never the program. Opening says which app it used; with no default set it asks which app to use; a file that could run code is treated as a program.",
        class: Class::Outside,
        args: "the app by name, or a file path and optionally the app to open it with, or a program and its arguments",
        examples: &[say("Open Firefox."), say("Start htop in a terminal."), say("Play the vacation trip video in VLC.")],
        ..BASE
    },
    Capability {
        op: "hands",
        variant: Some("claude"),
        what: "A Claude session: in a terminal in a folder (terminal), one claude -p call (headless, uses the subscription), or a coding thread (use coding_start).",
        class: Class::Outside,
        args: "terminal, headless or thread; the folder; a first prompt",
        examples: &[say("Open Claude in the katniss folder."), say("Ask Claude to summarize this repo.")],
        ..BASE
    },
    Capability {
        op: "hands",
        variant: Some("files"),
        what: "Find a file or folder by the words of its name (find: names, sizes and dates, never contents; says where it looked and when it found nothing), and read, write, edit, copy, move, make folders and trash files in the person's home. Originals are kept for undo; secret files are never read; her own files are off limits; trash asks first.",
        class: Class::Outside,
        args: "find|read|write|edit|copy|move|mkdir|trash; for find the words of the name, the kind (video, audio, image, document, folder), a folder to look in; otherwise the path; to; content; old and new text for an edit",
        examples: &[say("Find the video named vacation trip."), say("Make a notes file with today's plan."), say("Change the font size in my terminal config."), say("Move that screenshot to Pictures.")],
        ..BASE
    },
    Capability {
        op: "hands",
        variant: Some("undo"),
        what: "Put back what a file action changed (the newest by default). A file changed again since is kept aside, never overwritten unseen.",
        class: Class::Outside,
        args: "which action, by its number or none for the newest",
        examples: &[say("Undo that."), say("Put the config back how it was.")],
        ..BASE
    },
    Capability {
        op: "hands",
        variant: Some("keys"),
        what: "Type text or press a key combination (ctrl+s) into a window. Never into a terminal, a password manager or the polkit dialog; Enter and closing shortcuts ask first.",
        class: Class::Outside,
        args: "the window; text, or a combo like ctrl+shift+t",
        examples: &[say("Type my address into that form."), say("Press ctrl+s.")],
        ..BASE
    },
    Capability {
        op: "hands",
        variant: Some("click"),
        what: "Click at a point inside a window (pixels from its top left), found by looking at it first.",
        class: Class::Outside,
        args: "the window; x and y; left, right or middle",
        examples: &[say("Click the Save button.")],
        ..BASE
    },
    Capability {
        op: "hands",
        variant: Some("screen"),
        what: "Look at a window (or the screen): a picture is attached for you to read and act on step by step. It goes to Claude, so it needs the person's yes; one yes covers that window for a few minutes. do stop ends it. Never secrets or private windows.",
        class: Class::Outside,
        args: "window or screen; which window; do stop to stop looking",
        examples: &[say("Look at this window and tell me what's wrong."), say("Fill in the form in Chrome, step by step.")],
        ..BASE
    },
    Capability {
        op: "hands",
        variant: Some("root"),
        what: "A named root action through the helper: start, stop or restart a system service from a short list, install or remove a repo package, set the time zone, read the system journal. The helper checks again and refuses the rest.",
        class: Class::Outside,
        args: "kind: service, install, remove, timezone, journal; the unit, package names, zone",
        examples: &[say("Restart Bluetooth."), say("Install htop."), say("Show me the last kernel messages.")],
        ..BASE
    },
    Capability {
        op: "hands",
        variant: Some("sudo"),
        what: "Any other command as root: always a preview with the exact line; the person types their password in the system's own dialog, never to her. The boot, users, disks, PAM and her own files are refused.",
        class: Class::Outside,
        args: "the command",
        examples: &[say("Update the whole system as root."), say("Edit that file in /etc.")],
        ..BASE
    },
    // ---- Self-care (A31, D65): her backups, repairs and changes to herself ----
    Capability {
        op: "heal",
        variant: Some("status"),
        what: "How her own backups and changes stand: the backups (which is last good), what differs from it, the changes and where each is.",
        class: Class::Read,
        args: "none",
        examples: &[say("Are you backed up?"), say("What's the state of that update?"), say("What changed since the last good version?")],
        ..BASE
    },
    Capability {
        op: "heal",
        variant: Some("diagnose"),
        what: "Check her own health: parts running, disk left, recent warnings.",
        class: Class::Read,
        args: "none",
        examples: &[say("Is something wrong with you?"), say("Why did you stop answering?")],
        ..BASE
    },
    Capability {
        op: "heal",
        variant: Some("backup"),
        what: "Back up what runs now (programs, units, config, screen files); everything adds the database. Do it before anything risky.",
        class: Class::Local,
        undo: Some("nothing to undo: a backup only adds a copy, and the oldest are removed by the retention rules"),
        args: "a label; everything for the database",
        examples: &[say("Back yourself up."), say("Back everything up before we try this, the database too.")],
        ..BASE
    },
    Capability {
        op: "heal",
        variant: Some("rollback"),
        what: "Go back to a backup (default last good): a preview. What is there is backed up first, so it can be undone.",
        class: Class::Outside,
        args: "which backup (last good, newest, a label); with_data",
        examples: &[say("Roll back."), say("Go back to before the update."), say("Restore the one from this morning, with the data.")],
        ..BASE
    },
    Capability {
        op: "heal",
        variant: Some("restart"),
        what: "Restart her own daemon: a preview; it ends this turn briefly.",
        class: Class::Outside,
        args: "none",
        examples: &[say("Restart yourself."), say("You seem stuck, reboot yourself.")],
        ..BASE
    },
    Capability {
        op: "heal",
        variant: Some("build"),
        what: "Build or fix something in herself: a preview of a coding thread on its own branch and worktree, never the person's checkout.",
        class: Class::Outside,
        args: "what to build or fix",
        examples: &[say("The console flickers when I resize it, fix it."), say("I need a routine that summarizes my standups; build it into yourself.")],
        ..BASE
    },
    Capability {
        op: "heal",
        variant: Some("check"),
        what: "Check a change her thread made (guard, lint, tests, build), in the background; offer apply only if it passed.",
        class: Class::Local,
        undo: Some("heal_change_abandon (nothing of hers was changed by checking)"),
        args: "which change (default newest)",
        examples: &[say("Check what it made."), say("Is the flicker fix ready?")],
        ..BASE
    },
    Capability {
        op: "heal",
        variant: Some("drop"),
        what: "Drop an unapplied change.",
        class: Class::Local,
        undo: Some("start it again with heal_change_start"),
        args: "which change (default newest)",
        examples: &[say("Forget that change."), say("Drop the flicker fix.")],
        ..BASE
    },
    Capability {
        op: "heal",
        variant: Some("apply"),
        what: "Put a checked change in place: a preview. Only a change that passed can be offered; she backs up first and goes back if unhealthy.",
        class: Class::Outside,
        args: "which change (default newest checked)",
        examples: &[say("Apply it."), say("Put the flicker fix in.")],
        ..BASE
    },
    Capability {
        op: "t3_organize",
        what: "Pin, snooze, settle, archive or mark unread coding threads (or the inverse), by name or filter; more than three is a preview.",
        class: Class::Local,
        undo: Some("the inverse action (unpin, unsnooze, unsettle, unarchive)"),
        args: "threads by name or id, or a project and state; a day in words for until",
        examples: &[say("Settle it."), say("Archive everything done in katniss older than a week."), say("Snooze the SSO thread till Monday.")],
        ..BASE
    },
    Capability {
        op: "t3_rename",
        what: "Rename a coding thread; with no title its title is written again from its content.",
        class: Class::Local,
        undo: Some("rename it back to the old title"),
        args: "the thread by title or branch; the new title",
        examples: &[say("Rename it to OTP retry backoff."), say("Give the auth thread a better title.")],
        ..BASE
    },
    Capability {
        op: "t3_configure",
        what: "Switch a coding thread to another model or effort (its permission mode stays).",
        class: Class::Local,
        undo: Some("switch back to the model it had"),
        args: "the thread by title or branch; model and effort in words",
        examples: &[say("Switch it to Sonnet."), say("Put the auth thread on Opus high.")],
        ..BASE
    },
    Capability {
        op: "t3_project_change",
        what: "Rename a T3 project or set the model its new threads start on.",
        class: Class::Local,
        undo: Some("the old title or model"),
        args: "project by name; the new title or model",
        examples: &[say("Rename the playground project to sandbox."), say("Make acme platform default to Opus.")],
        ..BASE
    },
    Capability {
        op: "t3_pr_watch",
        what: "Watch a coding thread's PR (CI, reviews, merge), or stop.",
        class: Class::Local,
        undo: Some("stop watching (or watch again)"),
        args: "the thread by title or branch",
        examples: &[say("Watch its CI."), say("Stop watching the auth PR.")],
        ..BASE
    },
    Capability {
        op: "t3_issue_link",
        what: "Link a Jira issue to a coding thread so it shows beside the thread, or unlink it.",
        class: Class::Local,
        undo: Some("unlink it (or link it again)"),
        args: "the thread by title or branch; the Jira key as said (AD 2320)",
        examples: &[say("Link it to AD-2320."), say("Unlink AD-12 from the auth thread.")],
        ..BASE
    },
    Capability {
        op: "t3_open",
        what: "Bring the coding app's window up and say the thread's state.",
        class: Class::Local,
        undo: Some("nothing to undo: closing the window is the person's"),
        args: "optionally a thread or project",
        examples: &[say("Open the thread about authentication in acme."), say("Open T3.")],
        ..BASE
    },
    Capability {
        op: "t3_stop",
        what: "Stop a coding thread's running turn.",
        class: Class::System,
        args: "the thread by title or branch",
        examples: &[say("Stop the migration thread."), say("Stop it.")],
        ..BASE
    },
    Capability {
        op: "t3_project_remove",
        what: "Remove a T3 project with its threads (say how many first); the folder stays.",
        class: Class::System,
        args: "project by name",
        examples: &[say("Remove the old playground project."), say("Delete the scratch project from T3.")],
        ..BASE
    },
    Capability {
        op: "t3_connect",
        what: "Start the T3 sign-in in the browser; the person approves there and picks Full access.",
        class: Class::System,
        args: "none",
        examples: &[say("Sign in to T3."), say("Connect to T3 again.")],
        ..BASE
    },
    Capability {
        op: "pending_confirm",
        what: "Send a waiting preview (mail, Jira edit, move, comment, worklog). The host shows it and sends on the person's yes; the model never sends alone (D31).",
        class: Class::System,
        args: "the preview, by what it is (the reply to the bank, the AD-12 move)",
        cli: true,
        examples: &[say("Send the reply to the bank."), say("Yes, send it.")],
        ..BASE
    },
    Capability {
        op: "pending_discard",
        what: "Throw a waiting preview away. The person confirms.",
        class: Class::System,
        args: "the preview, by what it is",
        cli: true,
        examples: &[say("Throw the AD-12 comment away.")],
        ..BASE
    },
    Capability {
        op: "inbox_resolve",
        what: "Answer an Inbox question (file a session under a feature, keep or regenerate an edited note, retry a dead job). The person confirms.",
        class: Class::System,
        args: "the item by what it asks; the answer by its words",
        examples: &[say("Yes, file it under the existing feature."), say("Keep my edits to that note.")],
        ..BASE
    },
    Capability {
        op: "backfill_start",
        what: "Import older history (many model calls: the count is said first and the person confirms).",
        class: Class::Spend,
        args: "how many days back",
        cli: true,
        examples: &[say("Import the last two weeks.")],
        ..BASE
    },
    // ---- Katniss: search and files (D33) -------------------------------------------------------------------------
    Capability {
        op: "search",
        what: "Search the person's files (screenshots, photos, PDFs, documents, audio, video, code) by meaning and words, with the matched passages.",
        args: "what to find in plain words",
        examples: &[say("Find the invoice from March."), say("Where's the screenshot of the payment error?")],
        ..T
    },
    Capability {
        op: "preview",
        what: "A search hit's preview text at the matched place.",
        args: "the hit, from search",
        examples: &[say("What does that PDF say about the due date?")],
        ..T
    },
    Capability {
        op: "open",
        what: "Open a file at the place that matched (the page, the moment, the line).",
        class: Class::Local,
        undo: Some("none needed: it only opens a window"),
        args: "the hit, from search (\"open it\", \"the second one\")",
        examples: &[say("Open it."), say("Open the second one.")],
        ..T
    },
    Capability {
        op: "reveal",
        what: "Show a file in the file manager.",
        class: Class::Local,
        undo: Some("none needed: it only opens a window"),
        args: "the hit, from search",
        examples: &[say("Show me where that file is.")],
        ..T
    },
    Capability {
        op: "copy_path",
        what: "Copy a file (and its path) to the clipboard.",
        class: Class::Local,
        undo: Some("none needed: the clipboard keeps its history"),
        args: "the hit, from search",
        examples: &[say("Copy that file.")],
        ..T
    },
    Capability {
        op: "quick_look",
        what: "Open the large preview of a hit.",
        class: Class::Local,
        undo: Some("none needed: Esc closes it"),
        args: "the hit, from search",
        examples: &[say("Show it bigger.")],
        ..T
    },
    Capability {
        op: "status",
        what: "The search index: how many files, what it is doing, problems.",
        examples: &[say("Is Katniss still indexing?")],
        ..T
    },
    Capability {
        op: "config_get",
        what: "The panel's settings (folders, shortcut, clipboard limits); reading only.",
        examples: &[say("Which folders does Katniss search?")],
        ..T
    },
    Capability {
        op: "model_status",
        what: "Whether the search model is downloaded and verified.",
        examples: &[say("Is the search model downloaded?")],
        ..T
    },
    Capability {
        op: "doctor",
        what: "The panel's health report.",
        examples: &[say("Is anything wrong with Katniss?")],
        ..T
    },
    // ---- Katniss: launcher -----------------------------------------------------------------------------------------
    Capability {
        op: "apps_query",
        what: "Find an installed app by name (and its desktop actions).",
        args: "the app's name as said",
        examples: &[say("Open Firefox."), say("Open a private Firefox window.")],
        ..T
    },
    Capability {
        op: "app_launch",
        what: "Launch an app (or one of its desktop actions) found by apps_query.",
        class: Class::Local,
        undo: Some("none needed: closing the app is the person's"),
        args: "the app by name (apps_query first)",
        examples: &[say("Launch Slack."), say("Start a new private Firefox window.")],
        ..T
    },
    Capability {
        op: "app_hide",
        what: "Hide an app from the launcher, or show it again.",
        class: Class::Local,
        undo: Some("app_hide with hidden false"),
        args: "the app by name",
        examples: &[say("Hide the Avahi browser from the launcher.")],
        ..T
    },
    Capability {
        op: "home_get",
        what: "Home's pinned apps and commands, in order.",
        examples: &[say("What's pinned on Home?")],
        ..T
    },
    Capability {
        op: "home_pin",
        what: "Pin an app or command to Home (at a position), or unpin it.",
        class: Class::Local,
        undo: Some("home_pin with the previous pinned state and position"),
        args: "the app or command by name; first, last, or a position",
        examples: &[say("Pin Obsidian to Home."), say("Unpin the calculator.")],
        ..T
    },
    // ---- Katniss: clipboard (D38: the assistant only, never the MCP) --------------------------------------------
    Capability {
        op: "clip_query",
        what: "Clipboard history entries matching words (≤ 20 to the model, text ≤ 2 KB, redacted; images and files by name).",
        args: "words of the entry, its kind (link, image, color), its source app",
        examples: &[say("What was the link I copied from GitHub?"), say("What did I copy before lunch?")],
        ..T
    },
    Capability {
        op: "clip_get",
        what: "One clipboard entry the person picked, in full (capped as clip_query).",
        args: "the entry, from clip_query",
        examples: &[say("Read me the second one.")],
        ..T
    },
    Capability {
        op: "clip_paste",
        what: "Paste a clipboard entry into the app the person was in, or copy it, or paste it as plain text.",
        class: Class::Local,
        undo: Some("none needed: Ctrl+Z in the app; the history keeps the entry"),
        args: "the entry, from clip_query; paste, copy or plain",
        examples: &[say("Paste what I copied before lunch."), say("Copy that link again.")],
        ..T
    },
    Capability {
        op: "clip_pin",
        what: "Pin or unpin a clipboard entry.",
        class: Class::Local,
        undo: Some("clip_pin with the previous state"),
        args: "the entry, from clip_query",
        examples: &[say("Pin the staging URL I copied.")],
        ..T
    },
    Capability {
        op: "clip_delete",
        what: "Remove one clipboard entry (D38: confirmed first).",
        class: Class::System,
        args: "the entry, from clip_query",
        examples: &[say("Delete the password I just copied from the history.")],
        ..T
    },
    // ---- Katniss: calculator ---------------------------------------------------------------------------------------
    Capability {
        op: "calc",
        what: "Calculate: arithmetic, units, bases, dates and durations (offline).",
        args: "the expression as said (five feet in centimetres)",
        examples: &[say("What's 200 plus 15 percent?"), say("How many centimetres is five feet?")],
        ..T
    },
    Capability {
        op: "calc_history",
        what: "Recent calculations.",
        examples: &[say("What did I calculate last?")],
        ..T
    },
    Capability {
        op: "calc_copy",
        what: "Copy or paste a calculation's result.",
        class: Class::Local,
        undo: Some("none needed: the clipboard keeps its history"),
        args: "the result, from calc",
        examples: &[say("Copy the result.")],
        ..T
    },
    // ---- Katniss: Island, processes, system --------------------------------------------------------------------------
    Capability {
        op: "island_dismiss",
        what: "Dismiss an activity on the Island (a finished timer's row too).",
        class: Class::Local,
        undo: Some("none needed: the producer posts it again when it changes"),
        args: "the activity, from island_list",
        examples: &[say("Dismiss the timer.")],
        ..T
    },
    Capability {
        op: "island_action",
        what: "Press a button of an Island activity (unlock the keyboard, +5 minutes on a timer, stop).",
        class: Class::Local,
        undo: Some("the button's opposite, where it has one"),
        args: "the activity and the button by its label",
        examples: &[say("Unlock the keyboard."), say("Give the tea timer five more minutes.")],
        ..T
    },
    Capability {
        op: "island_list",
        what: "What is on the Island now.",
        examples: &[say("What's running on the Island?")],
        ..T
    },
    Capability {
        op: "proc_subscribe",
        what: "Processes with CPU, GPU, memory and disk (a stream: the assistant reads one event, then unsubscribes).",
        args: "sort by CPU, GPU, memory or disk",
        examples: &[say("What's using all the CPU?")],
        ..T
    },
    Capability {
        op: "proc_detail",
        what: "One process in full (command line, memory, threads, GPU engines).",
        args: "the process by name (from proc_subscribe's rows)",
        examples: &[say("How much memory is Firefox using?")],
        ..T
    },
    Capability {
        op: "proc_kill",
        what: "End a process (SIGTERM) or force it (SIGKILL). Protected processes are refused by the daemon.",
        class: Class::System,
        args: "the process by name; force in words",
        examples: &[say("Quit Chrome."), say("Force quit the frozen Electron app.")],
        ..T
    },
    Capability {
        op: "system_commands",
        what: "The system commands, toggles with their state, Omarchy's menu, commands and themes.",
        examples: &[say("Is Night Light on?"), say("Which themes do I have?")],
        ..T
    },
    Capability {
        op: "system_run",
        variant: Some("look"),
        what: "Toggles (Night Light, Keep Awake, Do Not Disturb, Hide Bar, Touchpad), restarting Wi-Fi, Bluetooth, audio or the shell, next background, a theme.",
        class: Class::Local,
        undo: Some("system_run the same toggle again, or the previous theme"),
        args: "the command or theme by name",
        examples: &[say("Turn on Night Light."), say("Switch to the Tokyo Night theme.")],
        ..T
    },
    Capability {
        op: "system_run",
        variant: Some("session"),
        what: "Lock Screen, Sleep, Log Out, Restart, Shut Down.",
        class: Class::System,
        args: "the command by name",
        examples: &[say("Lock the screen."), say("Shut down the laptop.")],
        ..T
    },
    Capability {
        op: "system_run",
        variant: Some("omarchy"),
        what: "An Omarchy menu item or omarchy-* command (installs, removals and updates run Omarchy's own pickers).",
        class: Class::System,
        args: "the item by its name in Omarchy's menu",
        examples: &[say("Update the system."), say("Install a font.")],
        ..T
    },
    // ---- Katniss: timers -----------------------------------------------------------------------------------------
    Capability {
        op: "timer_start",
        what: "Start a countdown on the Island (25m tea, 1h 30m, at 15:30).",
        class: Class::Local,
        undo: Some("timer_cancel"),
        args: "the length or end time in words, and a label",
        examples: &[say("Set a timer for 25 minutes for tea."), say("Remind me at half past three.")],
        ..T
    },
    Capability {
        op: "timer_parse",
        what: "Read a spoken timer request into seconds and a label, without starting it.",
        args: "the request as said",
        examples: &[say("How long would a timer until four be?")],
        ..T
    },
    Capability {
        op: "timer_list",
        what: "Running and recently finished timers.",
        examples: &[say("How long is left on the tea timer?")],
        ..T
    },
    Capability {
        op: "timer_pause",
        what: "Pause a running timer on the Island.",
        class: Class::Local,
        undo: Some("timer_resume"),
        args: "the timer by its label (timer_list)",
        examples: &[say("Pause the tea timer.")],
        ..T
    },
    Capability {
        op: "timer_resume",
        what: "Resume a paused timer.",
        class: Class::Local,
        undo: Some("timer_pause"),
        args: "the timer by its label",
        examples: &[say("Resume the timer.")],
        ..T
    },
    Capability {
        op: "timer_add",
        what: "Add time to a timer (on a finished one: start it again, snooze).",
        class: Class::Local,
        undo: Some("none: there is no way to take time off (timer_cancel ends it)"),
        args: "the timer by its label; the time in words",
        examples: &[say("Five more minutes on the tea timer.")],
        ..T
    },
    Capability {
        op: "timer_cancel",
        what: "Cancel a running or paused timer.",
        class: Class::Local,
        undo: Some("timer_start with the time that was left and the label"),
        args: "the timer by its label",
        examples: &[say("Cancel the tea timer.")],
        ..T
    },
    // ---- Katniss: snippets ---------------------------------------------------------------------------------------
    Capability {
        op: "snippet_query",
        what: "Find snippets by keyword or name.",
        args: "the snippet's name or keyword as said",
        examples: &[say("Which snippets do I have for addresses?")],
        ..T
    },
    Capability {
        op: "snippet_get",
        what: "One snippet's text and placeholders.",
        args: "the snippet by name (snippet_query)",
        examples: &[say("What does my signature snippet say?")],
        ..T
    },
    Capability {
        op: "snippet_save",
        what: "Create or change a snippet (name, keyword, text); duplicating is saving a copy.",
        class: Class::Local,
        undo: Some("snippet_delete of a new one, or snippet_save with the previous text"),
        args: "the name, keyword and text in words",
        examples: &[say("Save my new address as a snippet called home address."), say("Save that clipboard entry as a snippet.")],
        ..T
    },
    Capability {
        op: "snippet_delete",
        what: "Delete a saved snippet (confirmed first).",
        class: Class::System,
        args: "the snippet by name",
        examples: &[say("Delete the old signature snippet.")],
        ..T
    },
    Capability {
        op: "snippet_paste",
        what: "Paste or copy a snippet, filling its {argument} blanks.",
        class: Class::Local,
        undo: Some("none needed: Ctrl+Z in the app"),
        args: "the snippet by name; the blanks' values in words",
        examples: &[say("Paste my signature."), say("Paste the meeting link snippet for Thursday.")],
        ..T
    },
    Capability {
        op: "snippet_import",
        what: "Import snippets from a Raycast JSON file.",
        class: Class::Local,
        undo: Some("snippet_delete of each imported snippet"),
        args: "the file by name (search finds it)",
        examples: &[say("Import my Raycast snippets.")],
        ..T
    },
    Capability {
        op: "snippet_export",
        what: "Export every snippet to a Raycast JSON file.",
        class: Class::Local,
        undo: Some("none needed: it only writes the export file"),
        args: "where to (default ~/snippets.json)",
        examples: &[say("Export my snippets.")],
        ..T
    },
    // ---- Katniss: extensions -------------------------------------------------------------------------------------
    Capability {
        op: "ext_list",
        what: "Connected and known extensions with their state.",
        examples: &[say("Are my work views running?")],
        ..T
    },
    Capability {
        op: "ext_restart",
        what: "Restart a managed extension.",
        class: Class::Local,
        undo: Some("none needed: it comes back as it was"),
        args: "the extension by name",
        examples: &[say("Restart the work views.")],
        ..T
    },
    // ---- D41, Katniss ------------------------------------------------------------------------------------------------
    Capability {
        op: "pause",
        what: "Pause indexing the folders.",
        class: Class::Local,
        undo: Some("panel.resume"),
        examples: &[say("Pause indexing while I'm on battery.")],
        ..T
    },
    Capability {
        op: "resume",
        what: "Resume indexing the folders.",
        class: Class::Local,
        undo: Some("panel.pause"),
        examples: &[say("Carry on indexing.")],
        ..T
    },
    Capability {
        op: "sync",
        what: "Look at the indexed folders again now.",
        class: Class::Local,
        undo: Some("none needed: it only re-reads the folders"),
        args: "code too, in words",
        examples: &[say("Re-index my files.")],
        ..T
    },
    Capability {
        op: "config_set",
        what: "Change a panel setting (folders, clipboard limits and excluded apps, index speed, timer sound, pop to root, reduce motion, panel background, turning an extension on or off). The person confirms.",
        class: Class::System,
        args: "the setting by its words; the value in words",
        examples: &[say("Add my Work folder to Katniss."), say("Turn the work views off.")],
        ..T
    },
    Capability {
        op: "estimate",
        what: "How long indexing some folders would take and how much space it needs.",
        args: "folders by name",
        examples: &[say("How long would indexing my Downloads take?")],
        ..T
    },
    Capability {
        op: "model_download",
        what: "Download (or cancel downloading) the search model. The person confirms.",
        class: Class::System,
        args: "start or cancel",
        examples: &[say("Download the search model.")],
        ..T
    },
    Capability {
        op: "set_hotkey",
        what: "Change the panel's shortcut (writes the Hyprland bind). The person confirms.",
        class: Class::System,
        args: "the keys in words (super D)",
        examples: &[say("Make Katniss's shortcut super space.")],
        ..T
    },
    Capability {
        op: "clip_clear",
        what: "Clear the clipboard history (pinned entries kept unless asked). The person confirms.",
        class: Class::System,
        args: "keep pinned or not",
        examples: &[say("Clear my clipboard history.")],
        ..T
    },
    Capability {
        op: "clip_pause",
        what: "Pause clipboard capture for a while or until resumed (incognito), or resume it.",
        class: Class::Local,
        undo: Some("panel.clip_pause with minutes 0 (resume), or pause again"),
        args: "how long in words",
        examples: &[say("Stop recording my clipboard for ten minutes."), say("Resume clipboard history.")],
        ..T
    },
    Capability {
        op: "clip_import",
        what: "Copy Omarchy's clipboard history into the panel's.",
        class: Class::Local,
        undo: Some("panel.clip_delete of the imported entries"),
        examples: &[say("Import my old clipboard history.")],
        ..T
    },
    Capability {
        op: "island_post",
        what: "Put an activity on the Island (a note with an optional progress and buttons).",
        class: Class::Local,
        undo: Some("panel.island_dismiss"),
        args: "the text; how long it stays",
        examples: &[say("Put 'call the bank' on the Island for an hour.")],
        ..T
    },
    // ---- Katniss `scriptable` ops (Katniss branch scriptable-ops) ------------------------------------------------
    Capability {
        op: "panel_show",
        what: "Show the panel on a view (clipboard, timers, Todos, Jira sprint, Inbox, …), with words typed in.",
        class: Class::Local,
        undo: Some("none needed: Esc closes it"),
        args: "the view by name; what to type in",
        examples: &[say("Open my todos."), say("Show me the clipboard history for GitHub.")],
        ..T
    },
    Capability {
        op: "open_url",
        what: "Open a link (http, https, mailto, obsidian) in the browser or app: a PR, a Jira issue, a mail in Gmail, a note in Obsidian.",
        class: Class::Local,
        undo: Some("none needed: it only opens a window"),
        args: "the link, from the item's op (url, obsidian_url)",
        examples: &[say("Open that PR."), say("Open the meeting's note in Obsidian.")],
        ..T
    },
    Capability {
        op: "proc_list",
        what: "The processes by name, with CPU, GPU, memory and disk, in one look.",
        args: "the process or app by name; sort in words",
        examples: &[say("What's using all the CPU?"), say("How much memory is Firefox using?")],
        ..T
    },
    Capability {
        op: "keyboard_lock",
        what: "Lock every physical keyboard for a while (to clean it); the mouse keeps working and a timer unlocks it.",
        class: Class::Local,
        undo: Some("panel.keyboard_unlock (or Unlock on the Island)"),
        args: "how long in words (up to 30 minutes)",
        examples: &[say("Lock the keyboard for a minute, I'm cleaning it.")],
        ..T
    },
    Capability {
        op: "keyboard_unlock",
        what: "Unlock the keyboard now.",
        class: Class::Local,
        undo: Some("panel.keyboard_lock again"),
        examples: &[say("Unlock the keyboard.")],
        ..T
    },
    Capability {
        op: "keyboard_status",
        what: "Whether the keyboard is locked and for how long.",
        examples: &[say("Is the keyboard still locked?")],
        ..T
    },
    Capability {
        op: "autostart_get",
        what: "Whether the panel starts at login.",
        examples: &[say("Does Katniss start when I log in?")],
        ..T
    },
    Capability {
        op: "autostart_set",
        what: "Turn starting the panel at login on or off. The person confirms.",
        class: Class::System,
        args: "on or off",
        examples: &[say("Start Katniss when I log in.")],
        ..T
    },
    // ---- Katniss: the phone (A33, D67). One tool, `phone {action}`; the phone's own app calls the same actions by the
    // flat names `phone_state`, `phone_set`, … (`phone::verdict` says what a phone may do).
    Capability {
        op: "phone",
        variant: Some("pair"),
        what: "Make a one-time code to pair the person's phone and show it on the laptop. It lives five minutes and works once; when the phone sends it, the laptop asks the person to allow it.",
        class: Class::Local,
        undo: Some("the code ends by itself in five minutes; phone revoke removes a phone that paired"),
        args: "none",
        examples: &[say("Pair my phone."), say("Make a code for my phone.")],
        ..BASE
    },
    Capability {
        op: "phone",
        variant: Some("list"),
        what: "The paired phones (name, when each was last seen) and any phone waiting for the laptop's yes.",
        class: Class::Read,
        args: "none",
        examples: &[say("Which phones are paired?"), say("Is my phone connected?")],
        ..BASE
    },
    Capability {
        op: "phone",
        variant: Some("revoke"),
        what: "Remove a paired phone: it is cut off within two seconds, its notification sign-up is deleted, and pairing again is the only way back.",
        class: Class::System,
        args: "the phone, by words of its name (the only one if there is one)",
        examples: &[say("Revoke my phone."), say("I lost my iPhone, cut it off.")],
        ..BASE
    },
    Capability {
        op: "phone",
        variant: Some("pause"),
        what: "Pause the phone for a while: every phone request is refused and its stream is dropped until it ends or is resumed.",
        class: Class::Local,
        undo: Some("phone resume"),
        args: "minutes, as a length in words (an hour by default)",
        examples: &[say("Pause my phone for an hour."), say("Stop answering my phone until tomorrow.")],
        ..BASE
    },
    Capability {
        op: "phone",
        variant: Some("resume"),
        what: "End a pause: the phone may reach her again.",
        class: Class::Local,
        undo: Some("phone pause"),
        args: "none",
        examples: &[say("Let my phone back in."), say("Resume the phone.")],
        ..BASE
    },
    Capability {
        op: "phone",
        variant: Some("state"),
        what: "What the phone's app shows: the deck of recent requests, previews waiting, what needs the person, Today, this phone's choices, the paired phones and the last calls.",
        class: Class::Read,
        args: "none",
        examples: &[say("What is on my phone?")],
        ..BASE
    },
    Capability {
        op: "phone",
        variant: Some("set"),
        what: "Change one of this phone's own choices: which kinds notify, only when away, a line or just a generic one on the lock screen, quiet hours, and whether her replies to this phone's requests are also spoken aloud at the laptop (speak_laptop).",
        class: Class::Local,
        undo: Some("set the key to its previous value"),
        args: "key (notify.ask, notify.done, notify.news, notify.brief, away_only, push_detail, quiet, speak_replies, speak_laptop) and value",
        examples: &[say("Don't send news to my phone."), say("Quiet hours on my phone from ten to seven."), say("Speak your answers at the laptop when I ask from my phone.")],
        ..BASE
    },
    Capability {
        op: "phone",
        variant: Some("rename"),
        what: "Give a paired phone another name.",
        class: Class::Local,
        undo: Some("rename it back"),
        args: "the new name; the phone by words of its old name",
        examples: &[say("Call my phone Work iPhone.")],
        ..BASE
    },
    Capability {
        op: "phone",
        variant: Some("test"),
        what: "Send a test notification to the phone, to check that notifications reach it (only once notifications are turned on in the app).",
        class: Class::Local,
        undo: Some("nothing to undo: it is one notification"),
        args: "none",
        examples: &[say("Send my phone a test notification."), say("Does my phone get notifications?")],
        ..BASE
    },
    Capability {
        op: "phone",
        variant: Some("push"),
        what: "Turn the phone's notifications off: its sign-up is deleted and nothing is pushed to it. Turning them on needs the phone itself (iOS asks there, in the app's Settings).",
        class: Class::Local,
        undo: Some("turn notifications on again in the app's Settings"),
        args: "on: false (on is only done on the phone)",
        examples: &[say("Stop sending notifications to my phone."), say("Turn off push on my phone.")],
        ..BASE
    },
    Capability {
        op: "phone",
        variant: Some("token"),
        what: "The Siri shortcut's own token (a Shortcut sends it to reach her). It is a secret: shown once to the person, in the app (Settings, Siri shortcut) or by `katniss phone token` at a terminal, never to her; making a new one ends the old one.",
        class: Class::Read,
        args: "none",
        examples: &[say("Make a token for a Siri shortcut."), say("How do I set up the Siri shortcut?")],
        ..BASE
    },
];

/// Ops that are not capabilities, with the reason (V2, `docs/VOICE.md` §4).
pub const EXCLUDED: &[Exclusion] = &[
    // ---- Katniss ----
    x(Target::Katniss, "post_retry", "sends a failed post again: sending is the person's (D26)"),
    x(Target::Katniss, "post_resolve", "the answer to \u{201c}Did it post?\u{201d}: Inbox answers are the person's (D25), and Send it again sends (D26)"),
    x(Target::Katniss, "post_delete", "removes something public, and asks first (D26)"),
    x(Target::Katniss, "social_connect", "sign-ins are the person's (D25)"),
    x(Target::Katniss, "social_app", "the app's secrets are typed by the person, never spoken or shown (D25)"),
    x(Target::Katniss, "social_disconnect", "sign-ins are the person's (D25)"),
    x(Target::Katniss, "social_project_public", "what may be made public is the person's choice (D27)"),
    x(Target::Katniss, "act_info", "Change with AI's head (the typed way to change an item with the model); the assistant changes items with their own ops"),
    x(Target::Katniss, "act_plan", "Change with AI's proposal: a model call on the typed path; the assistant is the spoken path to the same changes"),
    x(Target::Katniss, "act_apply", "the person's \u{21b5} on a Change with AI proposal (D29)"),
    x(Target::Katniss, "act_discard", "throws away a Change with AI proposal on the person's screen"),
    x(Target::Katniss, "hello", "the connection's handshake, not an action"),
    x(Target::Katniss, "subscribe", "the event stream the bar widget and the Island draw from, not an action"),
    x(Target::Katniss, "panel_call", "the assistant's door to the panel: each panel op has its own entry, which gates it"),
    x(Target::Katniss, "confirm_list", "what the assistant holds for the person: the host's and the Island's to show"),
    x(
        Target::Katniss,
        "confirm_answer",
        "the person's answer to a held action (D31): the host sends it on a spoken yes, never the model",
    ),
    x(Target::Katniss, "assistant_begin", "the talk key going down: the person starting to talk to her, not an action she takes"),
    x(Target::Katniss, "assistant_turn", "the person's own words to her: the conversation itself, not an action she takes"),
    x(
        Target::Katniss,
        "assistant_answer",
        "the person's answer to her question or preview (D31): only the person sends it, never the model",
    ),
    x(Target::Katniss, "assistant_stop", "the person's Stop (the key held, the Island's button): it interrupts her, she doesn't call it"),
    x(Target::Katniss, "outside_gate", "the hook of her own session asking whether one of Claude's other tools may run (D81): a read passes, a change is held as a preview for the person's yes"),
    x(Target::Katniss, "outside_grant", "the person's yes to a held change by one of Claude's other tools (D81): run by the host when they say yes, never called by the model"),
    x(Target::Katniss, "assistant_undo", "the person's Undo on her last turn (\u{201c}undo that\u{201d} runs it without the model)"),
    x(Target::Katniss, "assistant_ask", "her own question to the person (the ask_person tool), not an action the person takes"),
    x(Target::Katniss, "assistant_released", "the talk key going up: when her timings start, not an action she takes"),
    x(Target::Katniss, "assistant_drop", "the person ending one of her streams (the Assistant view's End); \u{201c}drop the Slack one\u{201d} runs it without the model"),
    x(Target::Katniss, "assistant_say", "her own say tool: a short line of hers spoken now while she works (A22.5), not an action the person takes"),
    x(Target::Katniss, "console_attach", "the person's own attachments for their next typed request (the paperclip, Ctrl V; D59): attaching is the person's act, never hers"),
    x(Target::Katniss, "console_detach", "takes off one of the person's own attachments (the chip's ×)"),
    x(Target::Katniss, "console_new_tab", "the person's own new-tab button and key in her console (A23); by voice a new tab is her topic_open"),
    x(Target::Katniss, "assistant_confirm", "her own answer_preview tool: the person's own words answering the preview in front, run by the host only within the turn they started (D57 (2)); the person's own yes is confirm_answer"),
    x(Target::Katniss, "console_state", "the console's own report of what it shows (A21.6): the view's plumbing, given to her as context, never an action"),
    x(Target::Katniss, "news_inject", "test plumbing: news from a fake event source for spike P3 and the tests, refused unless the daemon runs with KATNISS_FAKE_EVENTS=1"),
    x(Target::Katniss, "listen_start", "the talk key going down: opens the mic for the person; she never opens it herself"),
    x(Target::Katniss, "listen_stop", "the talk key going up: the person's words, heard and handed to her as a turn"),
    x(Target::Katniss, "wake_status", "the bar widget's indicator of the always-open mic; turning it on or off is the assistant.wake_word setting"),
    x(Target::Katniss, "voiceprint_enroll", "learning the person's voice from their own recordings: the person's to start, never hers (A17.11)"),
    x(Target::Katniss, "phone_approve", "the laptop's own yes to a phone that is pairing (A33.3, D31): only the person gives it, in the console's confirm card or `katniss phone approve`; the model never confirms"),
    x(Target::Katniss, "phone_claim", "the gateway handing over a code a phone typed (the pairing wire): never an action a person takes or she takes"),
    x(Target::Katniss, "phone_auth", "the gateway asking whether a phone's token is good (the pairing wire): never an action a person takes or she takes"),
    x(Target::Katniss, "phone_pair_state", "the gateway asking how a pairing went (the pairing wire)"),
    x(Target::Katniss, "phone_subscribe", "the gateway following the phone's events (the pairing wire), not an action"),
    x(Target::Katniss, "phone_info", "what the gateway tells a phone before it is paired (the pairing wire)"),
    x(Target::Katniss, "phone_token", "makes the Siri shortcut's token and shows it once, to the person (the terminal's `katniss phone token`, the app's Settings): a secret she never sees; her phone tool's token action only says where to get it"),
    x(Target::Katniss, "listen_cancel", "the person letting go without speaking: the recording is dropped, nothing runs"),
    // ---- Katniss ----
    x(Target::Panel, "hello", "the connection's handshake, not an action"),
    x(Target::Panel, "panel_opened", "the panel's own bookkeeping, not an action"),
    x(Target::Panel, "typing", "the panel's keystroke hint, not an action"),
    x(Target::Panel, "cancel", "cancels the panel's own in-flight search"),
    x(Target::Panel, "thumbnail", "draws a row's picture; nothing for a model to read"),
    x(Target::Panel, "text_of_segment", "the panel's preview plumbing; preview covers reading a hit"),
    x(Target::Panel, "subscribe", "an event stream for the panel, not an action"),
    x(Target::Panel, "voice_level", "the mic's and her voice's loudness for the Island's light, not an action"),
    x(Target::Panel, "command_run", "records that a command ran (frecency), not an action"),
    x(Target::Panel, "clip_ingest", "internal: only the panel's own clipboard capture may send it"),
    x(Target::Panel, "proc_unsubscribe", "ends the stream proc_subscribe opened; the host's plumbing"),
    x(Target::Panel, "ext_register", "the extension wire: what an extension sends about itself"),
    x(Target::Panel, "ext_update", "the extension wire"),
    x(Target::Panel, "ext_rows", "the extension wire"),
    x(Target::Panel, "ext_view_rows", "the extension wire"),
    x(Target::Panel, "ext_preview", "the extension wire"),
    x(Target::Panel, "ext_text", "the extension wire"),
    x(Target::Panel, "ext_toast", "the extension wire"),
    x(Target::Panel, "ext_push", "the extension wire"),
    x(Target::Panel, "ext_view_detail", "the extension wire"),
    x(Target::Panel, "ext_view_state", "the extension wire"),
    x(Target::Panel, "embed_texts", "the memory index's plumbing, not an action"),
    x(Target::Panel, "ext_query_main", "the panel's wire for drawing extension rows"),
    x(
        Target::Panel,
        "ext_view_open",
        "the panel's wire: opens a view session for a panel that draws it (showing a view to the person needs a panel op: a gap)",
    ),
    x(Target::Panel, "ext_view_query", "the panel's wire"),
    x(Target::Panel, "ext_view_close", "the panel's wire"),
    x(Target::Panel, "ext_select", "the panel's wire"),
    x(
        Target::Panel,
        "ext_run",
        "the panel's wire for a key pressed in an extension view; the assistant calls the ops behind the buttons, not the buttons",
    ),
];

const fn x(target: Target, op: &'static str, reason: &'static str) -> Exclusion {
    Exclusion {
        target,
        op,
        variant: None,
        reason,
    }
}

/// Every request of `katniss_panel_proto::Op` (`~/Projects/panel/crates/katniss-panel-proto/src/ops.rs`, snake_case), as of Katniss
/// `758d802` (protocol v5, `ext-ui-4`) plus the `scriptable` ops of Katniss's branch `scriptable-ops`. Katniss doesn't
/// depend on Katniss's crates, so this is a copy; the test `the_panel_snapshot_matches_panel` checks that every op of
/// the Katniss checkout is in it (a new one must be decided here), in Katniss's order.
pub const PANEL_OPS: &[&str] = &[
    "hello",
    "panel_opened",
    "typing",
    "search",
    "cancel",
    "thumbnail",
    "preview",
    "text_of_segment",
    "open",
    "reveal",
    "copy_path",
    "quick_look",
    "subscribe",
    "status",
    "pause",
    "resume",
    "sync",
    "config_get",
    "config_set",
    "estimate",
    "model_status",
    "model_download",
    "doctor",
    "set_hotkey",
    "apps_query",
    "app_launch",
    "command_run",
    "app_hide",
    "home_get",
    "home_pin",
    "clip_query",
    "clip_get",
    "clip_paste",
    "clip_pin",
    "clip_delete",
    "clip_clear",
    "clip_pause",
    "clip_ingest",
    "clip_import",
    "calc",
    "calc_history",
    "calc_copy",
    "island_post",
    "island_dismiss",
    "island_action",
    "island_list",
    "voice_level",
    "proc_subscribe",
    "proc_unsubscribe",
    "proc_detail",
    "proc_kill",
    "system_commands",
    "system_run",
    "timer_start",
    "timer_parse",
    "timer_list",
    "timer_pause",
    "timer_resume",
    "timer_add",
    "timer_cancel",
    "snippet_query",
    "snippet_get",
    "snippet_save",
    "snippet_delete",
    "snippet_paste",
    "snippet_import",
    "snippet_export",
    "ext_register",
    "ext_update",
    "ext_rows",
    "ext_view_rows",
    "ext_preview",
    "ext_text",
    "ext_toast",
    "ext_push",
    "ext_view_detail",
    "embed_texts",
    "ext_list",
    "ext_query_main",
    "ext_view_open",
    "ext_view_query",
    "ext_view_close",
    "ext_select",
    "ext_restart",
    "ext_run",
    "ext_view_state",
    // Katniss branch `scriptable-ops` (2026-11-27, capability `scriptable`): not on Katniss's `main` until it merges.
    "panel_show",
    "open_url",
    "proc_list",
    "keyboard_lock",
    "keyboard_unlock",
    "keyboard_status",
    "autostart_get",
    "autostart_set",
];

/// The entries and exclusions of one op (any variant).
pub fn decisions(target: Target, op: &str) -> (Vec<&'static Capability>, Vec<&'static Exclusion>) {
    (
        CAPABILITIES
            .iter()
            .filter(|c| c.target == target && c.op == op)
            .collect(),
        EXCLUDED
            .iter()
            .filter(|e| e.target == target && e.op == op)
            .collect(),
    )
}

/// True when an op (or one variant of it) has an entry or an exclusion.
/// The ops whose preview runs at once when the person asked for it, spoken or typed (D64): their coding threads, Jira
/// and Slack. Merging a PR, removing a project and connecting still wait; `remote_propose` is decided per tool by the
/// daemon (a delete or release still waits).
pub fn runs_when_asked(op: &str) -> bool {
    match op {
        "t3_pr_merge" | "t3_project_remove" | "t3_connect" => false,
        o if o.starts_with("t3_") => true,
        "jira_issue_edit" | "jira_move" | "jira_comment" | "draft_send" | "remote_propose" => true,
        _ => false,
    }
}

pub fn is_decided(target: Target, op: &str, variant: Option<&str>) -> bool {
    CAPABILITIES
        .iter()
        .any(|c| c.target == target && c.op == op && (variant.is_none() || c.variant == variant))
        || EXCLUDED.iter().any(|e| {
            e.target == target && e.op == op && (variant.is_none() || e.variant == variant)
        })
}

/// `(voice-ready, op-only, excluded)` for one target, counting entries and exclusions (variants separately).
pub fn counts(target: Target) -> (usize, usize, usize) {
    let of = |s: Status| {
        CAPABILITIES
            .iter()
            .filter(|c| c.target == target && c.status() == s)
            .count()
    };
    (
        of(Status::VoiceReady),
        of(Status::OpOnly),
        EXCLUDED.iter().filter(|e| e.target == target).count(),
    )
}

/// The daemon's capabilities a tool she called reaches: the op itself, a tool that calls it, or her own name for it
/// (`coding_start` is `t3_start`: what she reads names no product, A19).
pub fn of_tool(tool: &str) -> impl Iterator<Item = &'static Capability> + '_ {
    let renamed = tool.strip_prefix("coding_").map(|r| format!("t3_{r}"));
    CAPABILITIES.iter().filter(move |c| {
        c.target == Target::Katniss
            && (c.op == tool || c.tools.contains(&tool) || renamed.as_deref() == Some(c.op))
    })
}

/// The "Registry" section of `docs/CAPABILITIES.md`: one row per entry and per exclusion.
pub fn markdown() -> String {
    let mut out = String::new();
    for (target, title) in [
        (Target::Katniss, "Katniss (`katnissd`)"),
        (Target::Panel, "The panel (`katniss-paneld`)"),
    ] {
        let (ready, only, excluded) = counts(target);
        out.push_str(&format!(
            "### {title}: {ready} voice-ready, {only} op-only, {excluded} excluded\n\n\
             | Op | Class | Undo | Speakable arguments | MCP tools | Example request | Status |\n\
             |---|---|---|---|---|---|---|\n"
        ));
        for c in CAPABILITIES.iter().filter(|c| c.target == target) {
            let tools = if c.tools.is_empty() {
                "none".to_string()
            } else {
                c.tools
                    .iter()
                    .map(|t| format!("`{t}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            out.push_str(&format!(
                "| `{}` | {} | {} | {} | {} | \"{}\" | {} |\n",
                c.label(),
                c.class.word(),
                c.undo.unwrap_or("—"),
                c.args,
                tools,
                c.examples.first().map_or("", |e| e.said),
                c.status().word(),
            ));
        }
        for e in EXCLUDED.iter().filter(|e| e.target == target) {
            out.push_str(&format!(
                "| `{}` | — | — | — | none | — | excluded: {} |\n",
                e.label(),
                e.reason
            ));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_panel_op_has_an_entry_or_an_exclusion() {
        let missing: Vec<&&str> = PANEL_OPS
            .iter()
            .filter(|op| !is_decided(Target::Panel, op, None))
            .collect();
        assert!(
            missing.is_empty(),
            "Katniss ops with neither a capability entry nor an EXCLUDED reason (docs/VOICE.md V2): {missing:?}"
        );
        let unknown: Vec<String> = CAPABILITIES
            .iter()
            .filter(|c| c.target == Target::Panel && !PANEL_OPS.contains(&c.op))
            .map(Capability::label)
            .chain(
                EXCLUDED
                    .iter()
                    .filter(|e| e.target == Target::Panel && !PANEL_OPS.contains(&e.op))
                    .map(Exclusion::label),
            )
            .collect();
        assert!(
            unknown.is_empty(),
            "entries for ops Katniss doesn't have: {unknown:?}"
        );
        let (ready, only, excluded) = counts(Target::Panel);
        println!(
            "Katniss: {} ops, {ready} voice-ready, {only} op-only, {excluded} excluded",
            PANEL_OPS.len()
        );
    }

    /// The copy in [`PANEL_OPS`] against the panel's own op enum.
    #[test]
    fn the_panel_snapshot_matches_panel() {
        // The panel's op enum is in this repository now (D47), so the copy is checked on every run.
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../katniss-panel-proto/src/ops.rs");
        let text = std::fs::read_to_string(&file).expect("the panel's ops.rs");
        let theirs = panel_op_names(&text);
        assert!(
            theirs.len() > 50,
            "parsed {} ops from {}",
            theirs.len(),
            file.display()
        );
        // Every op of the checkout is in the copy, in the same order (a new one must be decided here); ops of a
        // Katniss branch that isn't in this checkout yet may follow at the end.
        let ours: Vec<String> = PANEL_OPS.iter().map(|s| s.to_string()).collect();
        assert_eq!(
            ours[..theirs.len().min(ours.len())],
            theirs[..],
            "PANEL_OPS is out of date with {}: copy the new list and decide each new op",
            file.display()
        );
        let ahead = &ours[theirs.len()..];
        println!(
            "PANEL_OPS matches {} ({} ops){}",
            file.display(),
            theirs.len(),
            if ahead.is_empty() {
                String::new()
            } else {
                format!("; not in that checkout yet: {}", ahead.join(", "))
            }
        );
    }

    /// The variants of `pub enum Op` in snake_case (serde's `rename_all`), in order.
    fn panel_op_names(text: &str) -> Vec<String> {
        let Some(start) = text.find("pub enum Op {") else {
            return vec![];
        };
        let body = &text[start + "pub enum Op {".len()..];
        let mut depth = 0i32;
        let mut names = Vec::new();
        for line in body.lines() {
            let t = line.trim();
            if depth == 0 {
                if t.starts_with('}') {
                    break;
                }
                let ident: String = t
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                if ident.starts_with(|c: char| c.is_ascii_uppercase())
                    && matches!(
                        t[ident.len()..].trim_start().chars().next(),
                        None | Some('{' | '(' | ',')
                    )
                {
                    let mut snake = String::new();
                    for (i, ch) in ident.chars().enumerate() {
                        if ch.is_ascii_uppercase() {
                            if i > 0 {
                                snake.push('_');
                            }
                            snake.push(ch.to_ascii_lowercase());
                        } else {
                            snake.push(ch);
                        }
                    }
                    names.push(snake);
                }
            }
            depth += t.matches('{').count() as i32 - t.matches('}').count() as i32;
        }
        names
    }

    #[test]
    fn entries_are_unique_and_complete() {
        let mut seen = HashSet::new();
        for c in CAPABILITIES {
            assert!(seen.insert(c.label()), "{} twice", c.label());
            assert!(c.what.len() > 15, "{}: say what it does", c.label());
            assert!(!c.examples.is_empty(), "{}: an example request", c.label());
            if c.class == Class::Local {
                assert!(
                    c.undo.is_some(),
                    "{}: a local capability names its undo (V6)",
                    c.label()
                );
            }
            if c.class == Class::Read {
                assert!(
                    c.undo.is_none(),
                    "{}: a read has nothing to undo",
                    c.label()
                );
            }
            match c.status() {
                Status::VoiceReady => {
                    assert!(
                        c.examples.len() >= 2,
                        "{}: two example requests (V2)",
                        c.label()
                    );
                    for e in c.examples {
                        let last = e
                            .calls
                            .last()
                            .unwrap_or_else(|| panic!("{}: {:?} has no call", c.label(), e.said));
                        assert!(
                            c.tools.contains(&last.tool),
                            "{}: {:?} ends with {}, not one of its tools",
                            c.label(),
                            e.said,
                            last.tool
                        );
                        for call in e.calls {
                            let v: serde_json::Value = serde_json::from_str(call.args)
                                .unwrap_or_else(|err| {
                                    panic!("{}: {:?}: {err}", c.label(), call.args)
                                });
                            assert!(v.is_object(), "{}: arguments are an object", c.label());
                        }
                    }
                    for t in c.tools {
                        assert!(
                            c.examples
                                .iter()
                                .any(|e| e.calls.last().is_some_and(|l| l.tool == *t)),
                            "{}: no example ends with {t}",
                            c.label()
                        );
                    }
                }
                Status::OpOnly => {
                    for e in c.examples {
                        assert!(
                            e.calls.is_empty(),
                            "{}: an op-only entry has no tool to call yet",
                            c.label()
                        );
                    }
                }
            }
            assert!(
                !EXCLUDED
                    .iter()
                    .any(|e| e.target == c.target && e.op == c.op && e.variant == c.variant),
                "{} is both an entry and excluded",
                c.label()
            );
        }
        for e in EXCLUDED {
            assert!(seen.insert(e.label()), "{} twice", e.label());
            assert!(e.reason.len() > 10, "{}: give the reason", e.label());
        }
    }

    #[test]
    fn privacy_by_class_holds() {
        // V11: window titles and screenshots are never capabilities; the clipboard is Katniss's, reached only by the
        // assistant (no MCP tool, D38).
        for c in CAPABILITIES {
            let w = c.what.to_lowercase();
            assert!(!w.contains("window title"), "{}", c.label());
            if c.op.starts_with("clip_") {
                assert!(
                    c.tools.is_empty(),
                    "{}: the clipboard is never an MCP tool (D38)",
                    c.label()
                );
            }
        }
        // D41 with D31: what was the person's is reachable, but never by the model alone: confirming, discarding,
        // settings, sign-ins, purging, Inbox answers and clearing the clipboard are `system` (the person's yes), and
        // backfills are `spend` (the call count first). No MCP tool reaches them (D25 stands for agents).
        for (target, op, class) in [
            (Target::Katniss, "pending_confirm", Class::System),
            (Target::Katniss, "pending_discard", Class::System),
            (Target::Katniss, "inbox_resolve", Class::System),
            (Target::Katniss, "settings_set", Class::System),
            (Target::Katniss, "integration_select", Class::System),
            (Target::Katniss, "integration_purge", Class::System),
            (Target::Katniss, "gmail_connect", Class::System),
            (Target::Katniss, "backfill_start", Class::Spend),
            (Target::Panel, "clip_clear", Class::System),
            (Target::Panel, "config_set", Class::System),
            (Target::Panel, "set_hotkey", Class::System),
            (Target::Panel, "proc_kill", Class::System),
        ] {
            let (entries, _) = decisions(target, op);
            assert!(!entries.is_empty(), "{op} is a capability (D41)");
            for e in entries {
                assert_eq!(e.class, class, "{}", e.label());
                assert!(
                    e.tools.is_empty(),
                    "{}: never an agent's MCP tool (D25)",
                    e.label()
                );
            }
        }
    }

    /// The inventory shows the registry as it is: `docs/CAPABILITIES.md` between the registry markers is [`markdown`].
    /// `UPDATE_CAPABILITIES=1 cargo test -p katniss-core` rewrites it.
    #[test]
    fn the_inventory_shows_the_registry() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/CAPABILITIES.md");
        let doc = std::fs::read_to_string(&path).expect("docs/CAPABILITIES.md");
        let (start, end) = ("<!-- registry:start -->\n", "<!-- registry:end -->");
        let a = doc.find(start).expect("registry start marker") + start.len();
        let b = doc.find(end).expect("registry end marker");
        let want = markdown();
        if std::env::var("UPDATE_CAPABILITIES").is_ok() {
            std::fs::write(&path, format!("{}{}{}", &doc[..a], want, &doc[b..])).expect("write");
            return;
        }
        assert!(
            doc[a..b] == want,
            "docs/CAPABILITIES.md's registry section is out of date: run UPDATE_CAPABILITIES=1 cargo test -p katniss-core"
        );
    }

    /// Every op the inventory's action tables name exists, and a row marked voice-ready only names voice-ready ops.
    #[test]
    fn the_inventory_names_only_real_ops() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/CAPABILITIES.md");
        let doc = std::fs::read_to_string(&path).expect("docs/CAPABILITIES.md");
        let actions = &doc[..doc.find("<!-- registry:start -->").expect("marker")];
        let mut rows = 0;
        for line in actions.lines().filter(|l| {
            l.starts_with("| ") && !l.starts_with("| Surface") && !l.starts_with("|---")
        }) {
            let cols: Vec<&str> = line.split(" | ").collect();
            if cols.len() < 8 {
                continue;
            }
            rows += 1;
            let status = cols[7].trim_end_matches(" |").trim();
            for op in cols[2].split('`').skip(1).step_by(2) {
                let (target, rest) = match op.strip_prefix("panel.") {
                    Some(r) => (Target::Panel, r),
                    None => (Target::Katniss, op),
                };
                let (name, variant) = match rest.split_once('{') {
                    Some((n, v)) => (n, Some(v.trim_end_matches('}'))),
                    None => (rest, None),
                };
                if op.starts_with("act_") {
                    continue; // A16, not on this branch: checked when it is merged
                }
                assert!(
                    is_decided(target, name, variant),
                    "the inventory names {op:?}, which the registry doesn't know: {line}"
                );
                if status == "voice-ready" {
                    let ready = CAPABILITIES.iter().any(|c| {
                        c.target == target
                            && c.op == name
                            && c.variant == variant
                            && c.status() == Status::VoiceReady
                    });
                    assert!(ready, "{op} is not voice-ready in the registry: {line}");
                }
            }
            assert!(
                ["voice-ready", "op-only", "ui-only"].contains(&status)
                    || status.starts_with("excluded"),
                "status {status:?}: {line}"
            );
        }
        assert!(rows > 150, "the inventory lists every action ({rows} rows)");
    }
}

/// Each capability's request parameters (the op's own names, not an MCP tool's), keyed by [`Capability::label`]:
/// `name:type`, comma-separated, `!` when required. Types: `str`, `int`, `num`, `bool`, `day` (a day in words or
/// `YYYY-MM-DD`), `dur` (a length in words: `1h 30m`), `list` (of strings), `obj`, `any`, `enum(a|b)`. [`schema`]
/// turns one into the JSON Schema the assistant's tool takes (A17.2's second half; the voice-ready ones are checked
/// against what the real MCP tools send, in `crates/katniss/src/mcp/tests.rs`).
pub const PARAMS: &[(&str, &str)] = &[
    // ---- Katniss
    ("status", ""),
    ("integrations_status", ""),
    ("jobs_list", "states:list, limit:int"),
    ("jobs_retry", "job:int!"),
    ("jobs_cancel", "job:int!"),
    ("backfill_status", ""),
    ("day_close", "day:day"),
    ("days_list", "limit:int"),
    ("day_get", "day:day"),
    ("day_timeline", "day:day"),
    ("projects_list", ""),
    ("projects_rename", "project:str!, name:str!"),
    ("projects_exclude", "project:str!, include:bool"),
    ("search", "query:str!, project:str, since:day, until:day, kinds:list, limit:int, semantic:bool"),
    ("resolve", "text:str!, kinds:list, limit:int"),
    ("session_turns", "session:str!, role:enum(user|assistant), offset:int, limit:int"),
    ("commits_list", "project:str, text:str, since:day, until:day, limit:int"),
    ("prs_list", "project:str, state:str, text:str, limit:int"),
    ("entity_get", "kind:enum(session|commit|pr|meeting|todo|feature|day|file)!, entity:str!"),
    ("memory_list", "kind:enum(all|feature|session|pr), text:str, limit:int, offset:int"),
    ("features_list", "project:str, status:enum(active|merged|stale|abandoned), limit:int"),
    ("project_context", "cwd:str!"),
    ("activity", "since:day, until:day"),
    ("ask_history", "limit:int"),
    ("todo_list", "status:enum(open|waiting|done|suggested|all), project:str, text:str, limit:int"),
    ("todo_get", "todo:int!"),
    ("todo_parse", "text:str!"),
    ("todo_add", "text:str!, due:day, project:str, owner:str, jira:str, notes:str, parse_date:bool, quick:bool"),
    ("todo_update", "todo:int!, text:str, due:str, owner:str, project:str, jira:str, notes:str"),
    ("todo_status", "todo:int!, status:enum(open|waiting|done|dropped)!"),
    ("todo_snooze", "todo:int!, until:day!"),
    ("time_day", "day:day, to:day, text:str"),
    ("time_running", "peek:bool"),
    ("time_start", "todo:int!"),
    ("time_stop", "note:str"),
    ("time_add", "todo:int!, duration:dur!, day:day, note:str"),
    ("time_update", "entry:int!, duration:dur, day:day, note:str"),
    ("time_delete", "entry:int!"),
    ("meeting_list", "text:str, state:enum(all|processing|failed|done), limit:int"),
    ("meeting_get", "meeting:str!"),
    ("people_list", ""),
    ("meeting_live", ""),
    ("meeting_start", "title:str"),
    ("meeting_stop", "discard:bool"),
    ("meeting_stop{discard}", "discard:bool!"),
    ("meeting_mark", ""),
    ("meeting_resume", ""),
    ("meeting_do{retry}", "meeting:str!, action:enum(retry)!"),
    ("meeting_do{retry_now}", "meeting:str!, action:enum(retry_now)!"),
    ("meeting_do{details}", "meeting:str!, action:enum(details)!, attendees:list, description:str, title:str"),
    ("meeting_do{speaker}", "meeting:str!, action:enum(speaker)!, idx:int!, name:any!"),
    ("meeting_do{diarize}", "meeting:str!, action:enum(diarize)!"),
    ("meeting_do{finish_review}", "meeting:str!, action:enum(finish_review)!"),
    ("meeting_do{add_all}", "meeting:str!, action:enum(add_all)!"),
    ("meeting_do{drop_all}", "meeting:str!, action:enum(drop_all)!"),
    ("meeting_do{resummarize}", "meeting:str!, action:enum(resummarize)!"),
    ("meeting_do{delete_audio}", "meeting:str!, action:enum(delete_audio)!"),
    ("meeting_do{forget}", "meeting:str!, action:enum(forget)!"),
    ("inbox_list", "state:enum(open|done), text:str"),
    ("pending_list", "state:enum(pending|sent|discarded)"),
    ("slack_followed", ""),
    ("slack_search", "query:str, conversation:str, person:str, mine:bool, mentions_me:bool, since:day, until:day, limit:int"),
    ("slack_thread", "channel_id:str!, thread_ts:str!"),
    ("mail_search", "query:str, from:str, verdict:enum(important|fyi|ignore), sent:bool, include_bulk:bool, since:day, until:day, limit:int"),
    ("mail_thread", "thread:str!"),
    ("mail_list", "limit:int"),
    ("mail_compose", "to:str!, cc:str, subject:str!, body:str!, reply_to:str, mode:enum(send|draft)"),
    ("jira_issues", "query:str, status:str, sprint:str, label:str, priority:str, type:str, project:str, all:bool, limit:int"),
    ("jira_issue", "key:str!"),
    ("jira_options", "key:str!"),
    ("jira_issue_edit", "key:str!, summary:str, description:str, priority:str, labels:list, story_points:any, original_estimate:dur, remaining_estimate:dur, due:str"),
    ("jira_move", "key:str!, to:str!"),
    ("jira_comment", "key:str!, text:str!"),
    ("remote_tools", "server:enum(slack|jira)!"),
    ("remote_read", "server:enum(slack|jira)!, tool:str!, args:obj"),
    ("remote_propose", "server:enum(slack|jira)!, tool:str!, args:obj"),
    ("post_create", "text:str!, media:list, visibility:enum(PUBLIC|CONNECTIONS)"),
    ("post_edit", "post:int!, text:str, visibility:enum(PUBLIC|CONNECTIONS), media:list, add_media:str"),
    ("post_list", "scope:enum(waiting|sent|problems), text:str, limit:int"),
    ("post_get", "post:int!"),
    ("social_media", "text:str, limit:int"),
    ("social_status", ""),
    ("social_refresh", "platform:enum(linkedin)!"),
    ("social_projects", ""),
    ("settings_list", ""),
    ("usage", "days:int"),
    ("doctor", ""),
    ("agent_test", "agent:enum(primary|backup)"),
    ("integration_sync", "integration:enum(jira|slack|gmail|all)"),
    ("integration_options", "integration:enum(slack|gmail)!"),
    ("ask", "question:str!, history:any"),
    ("assistant_list", "days:int, limit:int"),
    ("assistant_get", "conversation:int!"),
    ("assistant_stats", "days:int, conversations:list"),
    ("task_list", "state:enum(live|needs_you|done|all), kind:str, subject:str, limit:int"),
    ("task_get", "task:int!"),
    ("task_watch", "what:enum(t3_run|pr|slack_reply|jira|remind)!, subject:str, thread:str, pr:str, person:str, key:str, status:str, at:str, text:str, then:enum(say|ask), action:obj, conversation:int"),
    ("task_cancel", "task:int!, restore:bool"),
    ("task_snooze", "task:int!, until:str!"),
    ("routine{draft}", "action:enum(draft)!, routine:any, card:obj!, why:str"),
    ("routine{list}", "action:enum(list)!, state:enum(all|live|paused|draft|needs_you|removed), text:str"),
    ("routine{get}", "action:enum(get)!, routine:any!"),
    ("routine{log}", "action:enum(log)!, routine:any!, kind:str, limit:int"),
    ("routine{versions}", "action:enum(versions)!, routine:any!"),
    ("routine{check}", "action:enum(check)!, routine:any!"),
    ("routine{rehearse}", "action:enum(rehearse)!, routine:any!"),
    ("routine{run}", "action:enum(run)!, routine:any!"),
    ("routine{start}", "action:enum(start)!, routine:any!"),
    ("routine{pause}", "action:enum(pause)!, routine:any!, why:str"),
    ("routine{resume}", "action:enum(resume)!, routine:any!"),
    ("routine{remove}", "action:enum(remove)!, routine:any!"),
    ("routine{restore}", "action:enum(restore)!, routine:any!"),
    ("phone{pair}", "action:enum(pair)!"),
    ("phone{list}", "action:enum(list)!"),
    ("phone{revoke}", "action:enum(revoke)!, device:str"),
    ("phone{pause}", "action:enum(pause)!, minutes:int"),
    ("phone{resume}", "action:enum(resume)!"),
    ("phone{state}", "action:enum(state)!"),
    ("phone{set}", "action:enum(set)!, key:str!, value:any!"),
    ("phone{rename}", "action:enum(rename)!, name:str!, device:str"),
    ("phone{test}", "action:enum(test)!"),
    ("phone{push}", "action:enum(push)!, on:bool, device:str"),
    ("phone{token}", "action:enum(token)!"),
    ("routine{answer}", "action:enum(answer)!, question:int!, answer:str!, rule:str"),
    ("routine{send}", "action:enum(send)!, draft:int!, drop:bool"),
    ("quiet_set", "level:enum(all|needs_you|none), mute:str, until:str, clear:int"),
    ("missed_list", "limit:int"),
    ("attention_list", ""),
    ("attention_next", ""),
    ("draft_start", "target:str!, kind:enum(t3|slack|jira), text:str, conversation:int"),
    ("draft_change", "task:int!, op:enum(append|replace_last|drop|set)!, text:str, index:int"),
    ("draft_send", "task:int!"),
    ("topic_open", "title:str!"),
    ("topic_rename", "topic:int!, title:str!"),
    ("topic_list", "closed:bool"),
    ("topic_delete", "topic:int!"),
    ("system_now", ""),
    ("machine_set", "volume:any, brightness:any, mute:bool"),
    ("remember", "kind:enum(alias|preference|fact)!, text:str!"),
    ("forget", "memory:int, text:str"),
    ("memories", ""),
    ("skill_list", "query:str"),
    ("skill_get", "name:str!"),
    ("skill_save", "name:str!, description:str!, steps:str!"),
    ("skill_remove", "name:str!"),
    ("learn{list}", "action:enum(list)!, state:enum(live|all|candidate|active|retired), query:str"),
    ("learn{show}", "action:enum(show)!, lesson:any!"),
    ("learn{why}", "action:enum(why)!, turn:int"),
    ("learn{teach}", "action:enum(teach)!, text:str!, kind:enum(alias|default|style|example|extraction), scope:str"),
    ("learn{edit}", "action:enum(edit)!, lesson:any!, text:str!"),
    ("learn{keep}", "action:enum(keep)!, lesson:any!"),
    ("learn{forget}", "action:enum(forget)!, lesson:any!"),
    ("learn{restore}", "action:enum(restore)!, lesson:any!"),
    ("learn{pause}", "action:enum(pause)!, scope:str"),
    ("learn{resume}", "action:enum(resume)!, scope:str"),
    ("learn{status}", "action:enum(status)!, days:int"),
    ("learn{note}", "action:enum(note)!, kind:enum(correction|heard_fix|suggestion)!, outcome:str!, detail:str, capability:str, turn:int"),
    ("learn{distill}", "action:enum(distill)!"),
    ("learn{consolidate}", "action:enum(consolidate)!"),
    ("console_show", "stream:int, subject:str, step:int, index:int, overview:bool"),
    ("console_open", "stream:int, dock:enum(side|bar), mini:bool"),
    ("console_close", ""),
    ("console_pin", "on:bool"),
    ("console_size", "step:int, text:int, contrast:enum(high|normal)"),
    ("console_close_tab", "stream:int, done:bool"),
    ("console_scroll", "step:int, to:enum(top|bottom)"),
    ("card_filter", "text:str, where:str, stream:int"),
    ("card_sort", "column:str!, order:enum(asc|desc), stream:int"),
    ("card_reset", "stream:int"),
    ("card_more", "stream:int"),
    ("card_read", "rows:int, stream:int"),
    ("card_select", "row:int!, stream:int"),
    ("t3_threads", "query:str, limit:int"),
    ("t3_send", "thread:str!, text:str!, how:enum(auto|after|now), conversation:int"),
    ("t3_pr_merge", "pr:any!, thread:str"),
    ("ask_cancel", "ask:int!"),
    ("settings_set", "changes:obj!"),
    ("voice_list", ""),
    ("voice_preview", "voice:str, text:str"),
    ("voice_stop", ""),
    ("integration_select", "integration:enum(slack|gmail)!, kind:str, ref:str, label:str, on:bool, extra:any, items:any"),
    ("integration_purge", "integration:enum(jira|slack|gmail)!"),
    ("gmail_connect", "compose:bool"),
    ("t3_overview", "project:str"),
    ("t3_thread", "thread:str!, project:str, show:enum(status|reply|activity|changes|question|model)"),
    ("t3_projects", "query:str"),
    ("t3_models", "query:str, effort:str"),
    ("t3_queue", "thread:str!, project:str"),
    ("t3_pr", "thread:str!, project:str"),
    ("t3_start", "project:str!, text:str!, title:str, model:str, effort:str, plan:bool, mode:enum(full|auto|edits|supervised), worktree:bool, base:str, branch:str"),
    ("t3_answer", "thread:str!, answers:str!, project:str, request:str"),
    ("t3_queue_change", "thread:str!, action:enum(edit|cancel|last|now)!, item:str, text:str, project:str"),
    ("t3_project_add", "path:str, repo:str, title:str, model:str"),
    ("t3_pr_reply", "thread:str!, body:str!, review_thread:str, resolved:bool, project:str"),
    ("t3_ci_rerun", "thread:str!, check:str, project:str"),
    ("hands{log}", "action:enum(log)!, limit:int, of:str, since_hours:int"),
    ("hands{windows}", "action:enum(windows)!, do:enum(list|workspaces|monitors|focus|move|move_all|workspace|launch|tidy|restore|float|fullscreen|pin|center|resize|place|monitor|special|close), target:str, workspace:int, from_workspace:int, mode:enum(toggle|on|off), kind:str, app:str, except:str, follow:bool, apply:bool, width:int, height:int, x:int, y:int, monitor:str, name:str"),
    ("hands{omarchy}", "action:enum(omarchy)!, do:enum(find|help|groups|run), query:str, command:str, args:list, refresh:bool"),
    ("hands{keep}", "action:enum(keep)!, do:enum(find|use|status), query:str, item:str, field:enum(password|username), to:enum(clipboard|type|file|speak), target:str, path:str, limit:int"),
    ("hands{shell}", "action:enum(shell)!, command:str!, cwd:str, timeout:int"),
    ("hands{run}", "action:enum(run)!, app:str, path:str, program:str, args:list, cwd:str, wait:bool"),
    ("hands{files}", "action:enum(files)!, do:enum(find|read|write|edit|copy|move|mkdir|trash)!, path:str, query:str, kind:str, in:str, limit:int, to:str, content:str, old:str, new:str, all:bool, max:int, cwd:str"),
    ("hands{undo}", "action:enum(undo)!, id:any"),
    ("hands{keys}", "action:enum(keys)!, target:str, text:str, combo:str"),
    ("hands{click}", "action:enum(click)!, target:str, x:int!, y:int!, button:enum(left|right|middle)"),
    ("hands{screen}", "action:enum(screen)!, what:enum(window|screen), target:str, do:enum(stop)"),
    ("hands{root}", "action:enum(root)!, kind:enum(service|install|remove|timezone|journal)!, verb:enum(start|stop|restart|status), unit:str, names:list, tz:str, lines:int, boot:int"),
    ("hands{sudo}", "action:enum(sudo)!, command:str!"),
    ("hands{claude}", "action:enum(claude)!, mode:enum(terminal|headless|thread), prompt:str, cwd:str"),
    ("heal{status}", "action:enum(status)!"),
    ("heal{diagnose}", "action:enum(diagnose)!"),
    ("heal{backup}", "action:enum(backup)!, label:str, everything:bool"),
    ("heal{rollback}", "action:enum(rollback)!, snapshot:str, with_data:bool"),
    ("heal{restart}", "action:enum(restart)!"),
    ("heal{build}", "action:enum(build)!, goal:str!, project:str"),
    ("heal{check}", "action:enum(check)!, change:str"),
    ("heal{drop}", "action:enum(drop)!, change:str"),
    ("heal{apply}", "action:enum(apply)!, change:str"),
    ("t3_organize", "action:enum(pin|unpin|snooze|unsnooze|settle|unsettle|archive|unarchive|mark_unread)!, thread:str, threads:list, project:str, status:enum(done|failed|stopped|any), older_days:int, until:day"),
    ("t3_rename", "thread:str!, title:str, project:str"),
    ("t3_configure", "thread:str!, model:str, effort:str, selection:obj, project:str"),
    ("t3_project_change", "project:str!, title:str, model:str, effort:str, selection:obj"),
    ("t3_pr_watch", "thread:str!, off:bool, project:str"),
    ("t3_issue_link", "thread:str!, issue:str!, off:bool, project:str"),
    ("t3_open", "thread:str, project:str"),
    ("t3_stop", "thread:str!, project:str"),
    ("t3_project_remove", "project:str!"),
    ("t3_connect", ""),
    ("pending_confirm", "action:int!"),
    ("pending_discard", "action:int!"),
    ("inbox_resolve", "item:int!, action:str!"),
    ("backfill_start", "days:int"),
    // ---- Katniss (PROTOCOL.md)
    ("panel.search", "text:str!, mode:enum(keyword|hybrid), kinds:list, limit:int"),
    ("panel.preview", "segment_id:int, path:str"),
    ("panel.open", "segment_id:int, path:str, code:bool, loc:int"),
    ("panel.reveal", "path:str!"),
    ("panel.copy_path", "path:str!"),
    ("panel.quick_look", "segment_id:int!"),
    ("panel.status", ""),
    ("panel.config_get", ""),
    ("panel.model_status", ""),
    ("panel.doctor", ""),
    ("panel.apps_query", "text:str, limit:int"),
    ("panel.app_launch", "app_id:str!, action:str, query:str"),
    ("panel.app_hide", "app_id:str!, hidden:bool!"),
    ("panel.home_get", ""),
    ("panel.home_pin", "item_id:str!, pinned:bool!, position:int"),
    ("panel.clip_query", "text:str, kinds:list, limit:int, offset:int"),
    ("panel.clip_get", "clip_id:int!"),
    ("panel.clip_paste", "clip_id:int!, mode:enum(paste|copy|plain)"),
    ("panel.clip_pin", "clip_id:int!, pinned:bool!"),
    ("panel.clip_delete", "clip_id:int!"),
    ("panel.calc", "text:str!, force:bool"),
    ("panel.calc_history", "limit:int"),
    ("panel.calc_copy", "text:str!, expr:str, mode:enum(paste|copy)"),
    ("panel.island_dismiss", "activity_id:str!"),
    ("panel.island_action", "activity_id:str!, action:str!"),
    ("panel.island_list", ""),
    ("panel.proc_subscribe", "interval_ms:int, sort:enum(cpu|gpu|ram|disk), group:enum(app|pid), all_users:bool"),
    ("panel.proc_detail", "pid:int!"),
    ("panel.proc_kill", "pids:any!, signal:enum(term|kill)!, confirm:str"),
    ("panel.system_commands", ""),
    ("panel.system_run{look}", "command_id:str!"),
    ("panel.system_run{session}", "command_id:str!"),
    ("panel.system_run{omarchy}", "command_id:str!"),
    ("panel.timer_start", "text:str, seconds:int, label:str"),
    ("panel.timer_parse", "text:str!"),
    ("panel.timer_list", ""),
    ("panel.timer_pause", "timer_id:int!"),
    ("panel.timer_resume", "timer_id:int!"),
    ("panel.timer_add", "timer_id:int!, seconds:int!"),
    ("panel.timer_cancel", "timer_id:int!"),
    ("panel.snippet_query", "text:str, limit:int"),
    ("panel.snippet_get", "snippet_id:int!"),
    ("panel.snippet_save", "snippet:obj!"),
    ("panel.snippet_delete", "snippet_id:int!"),
    ("panel.snippet_paste", "snippet_id:int!, mode:enum(paste|copy), args:obj"),
    ("panel.snippet_import", "path:str!"),
    ("panel.snippet_export", "path:str!"),
    ("panel.ext_list", ""),
    ("panel.ext_restart", "ext:str!"),
    ("panel.pause", ""),
    ("panel.resume", ""),
    ("panel.sync", "code:bool"),
    ("panel.config_set", "patch:obj!"),
    ("panel.estimate", "paths:list!, code:bool"),
    ("panel.model_download", "action:enum(start|cancel)!"),
    ("panel.set_hotkey", "chord:str!"),
    ("panel.clip_clear", "keep_pinned:bool"),
    ("panel.clip_pause", "minutes:int"),
    ("panel.clip_import", "source:enum(omarchy)"),
    ("panel.island_post", "activity:obj!"),
    ("panel.panel_show", "view:str, ext:str, view_id:str, params:obj, query:str"),
    ("panel.open_url", "url:str!"),
    ("panel.proc_list", "text:str, sort:enum(cpu|gpu|ram|disk), group:enum(app|pid), limit:int"),
    ("panel.keyboard_lock", "seconds:int!"),
    ("panel.keyboard_unlock", ""),
    ("panel.keyboard_status", ""),
    ("panel.autostart_get", ""),
    ("panel.autostart_set", "on:bool!"),
];

/// The JSON Schema of a [`PARAMS`] spec: an object with `additionalProperties: false`.
pub fn schema(spec: &str) -> Result<serde_json::Value, String> {
    use serde_json::{json, Map, Value};
    let mut props = Map::new();
    let mut required: Vec<Value> = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (name, ty) = part
            .split_once(':')
            .ok_or_else(|| format!("{part:?}: name:type"))?;
        let (ty, req) = match ty.strip_suffix('!') {
            Some(t) => (t, true),
            None => (ty, false),
        };
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
            return Err(format!("{name:?} isn't a parameter name"));
        }
        let s = match ty {
            "str" => json!({"type": "string"}),
            "int" => json!({"type": "integer"}),
            "num" => json!({"type": "number"}),
            "bool" => json!({"type": "boolean"}),
            "day" => {
                json!({"type": "string", "description": "A day in words (today, yesterday, fri, -3d) or YYYY-MM-DD."})
            }
            "dur" => {
                json!({"type": "string", "description": "A length in words or units: 1h 30m, 45m."})
            }
            "list" => json!({"type": "array", "items": {"type": "string"}}),
            "obj" => json!({"type": "object"}),
            "any" => json!({}),
            t => match t.strip_prefix("enum(").and_then(|r| r.strip_suffix(')')) {
                Some(opts) => {
                    json!({"type": "string", "enum": opts.split('|').collect::<Vec<_>>()})
                }
                None => return Err(format!("{t:?} isn't a type")),
            },
        };
        if props.insert(name.to_string(), s).is_some() {
            return Err(format!("{name} twice"));
        }
        if req {
            required.push(json!(name));
        }
    }
    Ok(
        json!({"type": "object", "properties": props, "required": required, "additionalProperties": false}),
    )
}

/// The parameter spec of a capability (every capability has one; `""` is no parameters).
pub fn params_of(c: &Capability) -> &'static str {
    let label = c.label();
    PARAMS
        .iter()
        .find(|(l, _)| *l == label)
        .map_or("", |(_, s)| s)
}

#[cfg(test)]
mod params_tests {
    use super::*;

    #[test]
    fn every_capability_has_typed_parameters_and_nothing_else_does() {
        let labels: Vec<String> = CAPABILITIES.iter().map(Capability::label).collect();
        for c in CAPABILITIES {
            assert!(
                PARAMS.iter().any(|(l, _)| *l == c.label()),
                "{}: no parameters in PARAMS",
                c.label()
            );
            schema(params_of(c)).unwrap_or_else(|e| panic!("{}: {e}", c.label()));
        }
        for (l, _) in PARAMS {
            assert!(
                labels.iter().any(|x| x == l),
                "PARAMS has {l}, which isn't a capability"
            );
        }
        let s = schema("todo:int!, status:enum(open|done)!").unwrap();
        assert_eq!(s["required"], serde_json::json!(["todo", "status"]));
        assert_eq!(
            s["properties"]["status"]["enum"],
            serde_json::json!(["open", "done"])
        );
        assert!(schema("x:float").is_err());
    }
}
