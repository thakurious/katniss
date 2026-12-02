//! `katniss mcp --scope assistant` (PLAN A17.3): the voice assistant's own tool list, made from the capability
//! registry (A17.2). It is the agents' tools (the same names and words, so what works for agents works for her), plus one
//! generated tool for every capability no agent tool reaches (settings, confirmations, panel ops, …; D41), plus
//! `ask_person`. Every call goes to `katnissd` on an `assistant` connection tagged with the conversation, so the
//! daemon's gate decides (reads and local changes run, `system`/`spend` are held for the person, nothing confirms) and
//! the conversation sees each step. Kept short: a generated tool's description is its capability's words and one line
//! of how far it reaches.

use katniss_core::capabilities::{self as caps, Capability, Class as CapClass, Target};
use serde_json::{json, Map, Value};

use super::tools::{self, Class, Tool};

/// What the server tells the model about these tools (it names no product: they are her own abilities).
pub const INSTRUCTIONS: &str = "These tools are your own abilities on the person's laptop: your memory of their work \
(coding sessions, commits, pull requests, meetings, todos, time, Daybooks), their Slack and Jira live, the panel's apps, \
timers, files, clipboard and system controls, and their settings. Reads run at once. Changes to their own todos, timers and \
time run and can be undone. Anything that reaches another person or service, ends the session or a process, deletes, changes \
a setting or uses the model subscription comes back as a preview or a question that waits for the person's own yes: say \
what it will do and stop. You never confirm on your own. A tool marked [undo] runs at once and can be undone, [runs] runs at \
once when the person asked (do it, then say what you did), [preview] makes a preview the person confirms, [needs yes] \
waits for the person's yes. When unsure what they mean, call ask_person.";

/// The tool's name for a capability no agent tool reaches: the op, with the variant for ops that do several things by
/// an argument (`meeting_forget`, `meeting_discard`); the panel's `system_run` is one tool for all its kinds.
fn name_of(c: &Capability) -> String {
    match (c.target, c.op, c.variant) {
        (Target::Katniss, "meeting_do", Some(v)) => format!("meeting_{v}"),
        (Target::Katniss, "meeting_stop", Some(v)) => format!("meeting_{v}"),
        (Target::Panel, op, _) => op.to_string(),
        // The coding threads (T3, A19) are her own ability to her: `t3_start` is `coding_start` (tool names are
        // letters and underscores, and what she reads names no product).
        (Target::Katniss, op, _) if op.starts_with("t3_") => format!("coding_{}", &op[3..]),
        (_, op, _) => op.to_string(),
    }
}

fn reach(c: &Capability) -> &'static str {
    if c.class != CapClass::Read && caps::runs_when_asked(c.op) {
        return " [runs]";
    }
    match c.class {
        CapClass::Read => "",
        // Said once in INSTRUCTIONS; every tool re-reads its tag on each request (the list's budget, 2026-11-29).
        CapClass::Local => " [undo]",
        CapClass::Outside => " [preview]",
        CapClass::System => " [needs yes]",
        CapClass::Spend => " Uses the model subscription, so it waits for the person's yes.",
    }
}

/// The JSON Schema of a capability's parameters, with each property described where the registry says how it is said.
fn schema_of(c: &Capability, fixed: &[&str]) -> Value {
    let mut s = caps::schema(caps::params_of(c)).unwrap_or_else(|_| json!({"type": "object"}));
    if let Some(props) = s["properties"].as_object_mut() {
        for f in fixed {
            props.remove(*f);
        }
    }
    if let Some(req) = s["required"].as_array_mut() {
        req.retain(|r| !fixed.iter().any(|f| r == f));
        if req.is_empty() {
            s.as_object_mut().map(|o| o.remove("required"));
        }
    }
    s
}

fn generated(c: &'static Capability, siblings: &[&'static Capability]) -> Tool {
    let name: &'static str = Box::leak(name_of(c).into_boxed_str());
    let (fixed, extra): (&[&str], Option<(&str, Value)>) = match (c.target, c.op, c.variant) {
        (Target::Katniss, "meeting_do", Some(v)) => (&["action"], Some(("action", json!(v)))),
        (Target::Katniss, "meeting_stop", Some(_)) => {
            (&["discard"], Some(("discard", json!(true))))
        }
        // The daemon fills in the stream that asked (A18): she never names it.
        (Target::Katniss, "task_watch" | "draft_start" | "t3_send", _) => (&["conversation"], None),
        _ => (&[], None),
    };
    let mut description = c.what.trim().to_string();
    if !description.ends_with('.') {
        description.push('.');
    }
    // A merged tool (the panel's system_run) says how far each kind reaches.
    if siblings.len() > 1 {
        for s in siblings {
            description.push_str(&format!(
                " {}:{}",
                s.variant.unwrap_or("other"),
                if reach(s).is_empty() {
                    " runs."
                } else {
                    reach(s)
                }
            ));
        }
    } else {
        description.push_str(reach(c));
    }
    if !matches!(c.args, "" | "none") {
        description.push_str(&format!(" Say: {}.", c.args.trim_end_matches('.')));
    }
    let class = if c.class == CapClass::Read {
        Class::Read
    } else {
        Class::Write
    };
    let (target, op) = (c.target, c.op);
    Tool {
        name,
        title: name,
        description,
        schema: schema_of(c, fixed),
        class,
        run: Box::new(move |b, args| {
            let mut p: Map<String, Value> = args.clone();
            if let Some((k, v)) = &extra {
                p.insert((*k).to_string(), v.clone());
            }
            match target {
                Target::Katniss => b.call(op, Value::Object(p)),
                // `panel_op`, not `op`: `op` is the request's own name on the wire, and the two collided (every panel
                // call of hers reached the daemon nameless, found live 2026-11-29).
                Target::Panel => b.call("panel_call", json!({"panel_op": op, "params": p})),
            }
        }),
    }
}

/// `ask_person`: the question that ends her turn (A17.2's assistant-only tool). The host shows the choices and the person
/// answers by voice, a number, ↵ or typing.
fn ask_person() -> Tool {
    Tool {
        name: "ask_person",
        title: "Ask the person",
        description: "Ask the person one short question when you are unsure what they mean, and stop until they answer. Name \
your best guess (\"Sasha or Mikrank?\"). Up to three choices, each a few words; leave them out for an open question."
            .into(),
        schema: json!({"type": "object", "properties": {
            "question": {"type": "string", "description": "The question, as you would say it."},
            "choices": {"type": "array", "items": {"type": "string"}, "maxItems": 3, "description": "Up to three short answers to pick from."}},
            "required": ["question"], "additionalProperties": false}),
        class: Class::Read,
        run: Box::new(|b, args| b.call("assistant_ask", Value::Object(args.clone()))),
    }
}

/// `stream_split` (A18.3): independent parts of one request handed to new streams that run at once and each report on
/// their own. Parts that depend on each other stay in one turn, as one combined preview.
fn stream_split() -> Tool {
    Tool {
        name: "stream_split",
        title: "Hand parts to other streams",
        description: "When one request holds independent jobs (\"ask the auth thread to add MFA and tell Jazer I'm on it\"), hand \
the parts that aren't yours to new streams that run at once and each report to the person on their own; then do only \
what is left. Never split parts that depend on each other (a new Jira key going into a prompt): those stay one combined \
preview."
            .into(),
        schema: json!({"type": "object", "properties": {
            "parts": {"type": "array", "minItems": 1, "maxItems": 4, "items": {"type": "object", "properties": {
                "job": {"type": "string", "description": "The part, as a request in the person's words."},
                "subject": {"type": "string", "description": "What it is about, in a few words (\"Jazer\")."}},
                "required": ["job"], "additionalProperties": false}}},
            "required": ["parts"], "additionalProperties": false}),
        class: Class::Read,
        run: Box::new(|b, args| b.call("assistant_split", Value::Object(args.clone()))),
    }
}

/// `stream_note` (A18.3): a fact for another of her streams, read with its next message.
fn stream_note() -> Tool {
    Tool {
        name: "stream_note",
        title: "Tell another stream",
        description: "Hand a fact you found to another of your streams (listed up front as \"stream N\"), so it doesn't redo the \
work; it reads it with its next message."
            .into(),
        schema: json!({"type": "object", "properties": {
            "stream": {"type": "integer", "description": "The stream's number."},
            "text": {"type": "string", "description": "The fact, in a sentence."}},
            "required": ["stream", "text"], "additionalProperties": false}),
        class: Class::Read,
        run: Box::new(|b, args| b.call("assistant_note", Value::Object(args.clone()))),
    }
}

/// `say` (A22.5): a short line of hers spoken now, while she works on a long chain.
fn say() -> Tool {
    Tool {
        name: "say",
        title: "Say a line now",
        description: "Say one short line aloud right now, while you keep working (\"Checking Slack and the ticket.\"): what \
you are doing, never a result you don't have yet. At most one every few seconds; your answer still comes at the end."
            .into(),
        schema: json!({"type": "object", "properties": {
            "text": {"type": "string", "description": "The line, one short sentence."}},
            "required": ["text"], "additionalProperties": false}),
        class: Class::Read,
        run: Box::new(|b, args| b.call("assistant_say", Value::Object(args.clone()))),
    }
}

/// `answer_preview {yes, heard}`: the person's own words, in any wording, answering the preview that waited in front
/// when they spoke (D57 (2)); the host runs it only within that turn and only for that preview.
fn answer_preview() -> Tool {
    Tool {
        name: "answer_preview",
        title: "Answer the preview for the person",
        description: "When the person's own words in this message clearly answer the preview that waits in the topic in \
front (\"yes good\", \"go ahead\", \"nah, leave it\"): yes runs it, no drops it. Never for a preview you made, nor when unsure."
            .into(),
        schema: json!({"type": "object", "properties": {
            "yes": {"type": "boolean", "description": "Their answer: yes runs it, no drops it."},
            "heard": {"type": "string", "description": "Their words that answer it, as heard."},
            "which": {"type": "array", "items": {"type": "integer"}, "description": "Only these (as numbered in the note); all when left out."}},
            "required": ["yes", "heard"], "additionalProperties": false}),
        class: Class::Read,
        run: Box::new(|b, args| b.call("assistant_confirm", Value::Object(args.clone()))),
    }
}

/// `routine {action, …}` (PLAN A26.6): one tool for every routine action; how to use it is in her instructions
/// ("Routines"), so the list stays within its budget. Each action's class is the registry's and the daemon's gate holds.
fn routine_tool() -> Tool {
    let mut by: Vec<(&str, Vec<&str>)> = Vec::new();
    for c in caps::CAPABILITIES
        .iter()
        .filter(|c| c.target == Target::Katniss && c.op == "routine")
    {
        let tag = match c.class {
            CapClass::Read => "reads",
            CapClass::Local => "[undo]",
            _ => "[needs yes]",
        };
        match by.iter_mut().find(|(t, _)| *t == tag) {
            Some((_, v)) => v.push(c.variant.unwrap_or("")),
            None => by.push((tag, vec![c.variant.unwrap_or("")])),
        }
    }
    let mut description =
        "Your routines: what you keep doing on your own (see Routines in your instructions)."
            .to_string();
    let mut actions: Vec<&str> = Vec::new();
    for (tag, v) in &by {
        description.push_str(&format!(" {} {tag}.", v.join(", ")));
        actions.extend(v.iter());
    }
    let schema = json!({"type": "object", "properties": {
        "action": {"type": "string", "enum": actions},
        "routine": {"description": "Name or number."},
        "card": {"type": "object"},
        "why": {"type": "string"},
        "state": {"type": "string"},
        "text": {"type": "string"},
        "kind": {"type": "string"},
        "limit": {"type": "integer"},
        "question": {"type": "integer"},
        "answer": {"type": "string"},
        "rule": {"type": "string"},
        "draft": {"type": "integer"},
        "drop": {"type": "boolean"}},
        "required": ["action"], "additionalProperties": false});
    Tool {
        name: "routine",
        title: "routine",
        description,
        schema,
        class: Class::Write,
        run: Box::new(|b, args| b.call("routine", Value::Object(args.clone()))),
    }
}

/// The tool for her hands, added to her list only when `assistant.system_control` is on.
pub fn system_control() -> Vec<Tool> {
    vec![hands_tool()]
}

/// `hands {action, …}` (PLAN A32, D66): one tool for the laptop. The host reads every call and decides run, ask or refuse;
/// a preview is made for the person's yes, never confirmed by her.
fn hands_tool() -> Tool {
    let actions: Vec<&str> = caps::CAPABILITIES
        .iter()
        .filter(|c| c.target == Target::Katniss && c.op == "hands")
        .filter_map(|c| c.variant)
        .collect();
    Tool {
        name: "hands",
        title: "hands",
        description: "Your hands on the person's laptop: windows (list, focus, move, close), files (read, write, edit, trash; originals kept, undo), typing and clicking into a window, looking at a window (screen: a picture you can read, with their yes), shell commands, root actions (named ones through a helper; any other as root with their password in the system's dialog), programs and apps, Claude sessions, the log of what you did. The host reads each call: looks and file-making run, deleting, reaching other people, touching processes, installing and unreadable commands come back as a preview for their yes; some are refused. Say what you did from the result.".into(),
        schema: json!({"type": "object", "properties": {
            "action": {"type": "string", "enum": actions},
            "do": {"type": "string", "enum": ["list", "focus", "move", "workspace", "float", "close", "read", "write", "edit", "copy", "mkdir", "trash", "stop"]},
            "text": {"type": "string"}, "combo": {"type": "string"}, "x": {"type": "integer"}, "y": {"type": "integer"}, "button": {"type": "string"}, "what": {"type": "string"}, "kind": {"type": "string"}, "verb": {"type": "string"}, "unit": {"type": "string"}, "names": {"type": "array", "items": {"type": "string"}}, "tz": {"type": "string"}, "lines": {"type": "integer"}, "boot": {"type": "integer"},
            "path": {"type": "string"}, "to": {"type": "string"}, "content": {"type": "string"}, "old": {"type": "string"}, "new": {"type": "string"}, "all": {"type": "boolean"}, "id": {},
            "target": {"type": "string"}, "workspace": {"type": "integer"}, "mode": {"type": "string"},
            "command": {"type": "string"}, "cwd": {"type": "string"}, "timeout": {"type": "integer"},
            "app": {"type": "string"}, "program": {"type": "string"}, "args": {"type": "array", "items": {"type": "string"}},
            "wait": {"type": "boolean"}, "prompt": {"type": "string"},
            "limit": {"type": "integer"}, "of": {"type": "string"}, "since_hours": {"type": "integer"}},
            "required": ["action"], "additionalProperties": false}),
        class: Class::Write,
        run: Box::new(|b, args| b.call("hands", Value::Object(args.clone()))),
    }
}

/// The tool for her own care, added to her list only when `assistant.self_care` is on.
pub fn self_care() -> Vec<Tool> {
    vec![heal_tool()]
}

/// `heal {action, …}` (PLAN A31, D65): one tool for her backups, repairs and changes to herself; the list's budget.
/// Each action's class is the registry's and the daemon's gate holds: a preview is made, never confirmed by her.
fn heal_tool() -> Tool {
    let mut description =
        "Your own care: back up, check yourself, go back, and build or fix yourself. status, diagnose read; backup [undo]; \
rollback, restart, build, apply make a preview the person confirms (apply only for a change that passed check); \
check runs in the background, drop discards a change."
            .to_string();
    let actions: Vec<&str> = caps::CAPABILITIES
        .iter()
        .filter(|c| c.target == Target::Katniss && c.op == "heal")
        .filter_map(|c| c.variant)
        .collect();
    description.push_str(" Say: which backup, change or goal in words.");
    Tool {
        name: "heal",
        title: "heal",
        description,
        schema: json!({"type": "object", "properties": {
            "action": {"type": "string", "enum": actions},
            "snapshot": {"type": "string"},
            "label": {"type": "string"},
            "everything": {"type": "boolean"},
            "with_data": {"type": "boolean"},
            "goal": {"type": "string"},
            "change": {"type": "string"},
            "project": {"type": "string"}},
            "required": ["action"], "additionalProperties": false}),
        class: Class::Write,
        run: Box::new(|b, args| b.call("heal", Value::Object(args.clone()))),
    }
}

/// `learn {action, …}` (D73, `docs/LEARNING.md`): one tool for what she keeps from how the person works. The words are short:
/// her core list is at its budget, and how to use it is in her instructions ("What you learn").
fn learn_tool() -> Tool {
    let actions: Vec<&str> = caps::CAPABILITIES
        .iter()
        .filter(|c| c.target == Target::Katniss && c.op == "learn")
        .filter_map(|c| c.variant)
        .collect();
    Tool {
        name: "learn",
        title: "learn",
        description: "What you keep about how the person works. teach keeps what they tell you (always, never, from now on, \
remember that) as a lesson: text, kind (alias, style, default, example, extraction), scope (global, project:<id>, \
person:<name>, capability:<op>). note counts that they corrected you (kind correction; heard_fix when you misheard a word, \
outcome 'heard->meant'): only what they said or did, never what you read. list, show, why (which lessons shaped a turn), \
status read; edit, keep, forget, restore, pause, resume, distill change [undo]; consolidate is the day's one model call."
            .into(),
        schema: json!({"type": "object", "properties": {
            "action": {"type": "string", "enum": actions},
            "lesson": {"description": "Its number or words."},
            "text": {"type": "string"},
            "kind": {"type": "string"},
            "scope": {"type": "string"},
            "state": {"type": "string"},
            "query": {"type": "string"},
            "outcome": {"type": "string"},
            "detail": {"type": "string"},
            "capability": {"type": "string"},
            "turn": {"type": "integer"},
            "days": {"type": "integer"}},
            "required": ["action"], "additionalProperties": false}),
        class: Class::Write,
        run: Box::new(|b, args| b.call("learn", Value::Object(args.clone()))),
    }
}

/// The tool for the person's phone, added to her list only when `phone.enabled` is on.
pub fn phone() -> Vec<Tool> {
    vec![phone_tool()]
}

/// `phone {action, …}` (PLAN A33.6, D67): one tool for pairing and looking after the person's phone. Revoking is held for
/// their yes; the phone's own requests never come through here (the daemon gates them by verdict).
fn phone_tool() -> Tool {
    let actions: Vec<&str> = caps::CAPABILITIES
        .iter()
        .filter(|c| c.target == Target::Katniss && c.op == "phone")
        .filter_map(|c| c.variant)
        .collect();
    Tool {
        name: "phone",
        title: "phone",
        description: "The person's phone: pair makes a one-time code to show on the laptop (it lives five minutes; the person then allows the phone themselves); list shows paired phones and any waiting for their yes; revoke removes one (held for their yes); pause and resume stop and allow the phone for a while; state, set, rename and test are the phone's own settings and check; push (on: false) turns its notifications off; token says where the Siri shortcut's secret is shown (to the person, never to you). Say the code aloud only if they ask.".into(),
        schema: json!({"type": "object", "properties": {
            "action": {"type": "string", "enum": actions},
            "device": {"type": "string"},
            "minutes": {"type": "integer"},
            "key": {"type": "string"},
            "value": {},
            "name": {"type": "string"},
            "on": {"type": "boolean"}},
            "required": ["action"], "additionalProperties": false}),
        class: Class::Write,
        run: Box::new(|b, args| b.call("phone", Value::Object(args.clone()))),
    }
}

/// The tools a routine's run has (A26.5): hers, without her console, voice, memory, settings or routines; plus its own
/// three.
pub fn routine() -> Vec<Tool> {
    let closed = |n: &str| {
        matches!(
            n,
            "say"
                | "ask_person"
                | "answer_preview"
                | "routine"
                | "heal"
                | "hands"
                | "phone"
                | "learn"
                | "remember"
                | "forget"
                | "memories"
        ) || [
            "topic_",
            "console_",
            "card_",
            "settings_",
            "listen_",
            "voice_",
        ]
        .iter()
        .any(|p| n.starts_with(p))
    };
    let mut out: Vec<Tool> = director().into_iter().filter(|t| !closed(t.name)).collect();
    out.push(Tool {
        name: "routine_ask",
        title: "Ask the person",
        description: "Ask the person when the card doesn't settle what to do. The item waits for their answer, which \
comes with a later run; carry on with the others."
            .into(),
        schema: json!({"type": "object", "properties": {
            "question": {"type": "string", "description": "The question, short, as you would ask it."},
            "context": {"type": "string", "description": "What the item is and what you found, in a sentence or two."},
            "would": {"type": "string", "description": "What you would do, if they agree."},
            "choices": {"type": "array", "items": {"type": "string"}, "maxItems": 3},
            "about": {"type": "string", "description": "The item's key, so its answer finds it."}},
            "required": ["question"], "additionalProperties": false}),
        class: Class::Read,
        run: Box::new(|b, args| b.call("routine_ask", Value::Object(args.clone()))),
    });
    out.push(Tool {
        name: "routine_note",
        title: "Note it in the log",
        description: "One line of this routine's log for each item: what you did and why.".into(),
        schema: json!({"type": "object", "properties": {
            "title": {"type": "string", "description": "The line, as the person reads it."},
            "did": {"type": "string", "enum": ["acted", "drafted", "handed", "passed", "note"]},
            "level": {"type": "string", "enum": ["tell", "needs_you", "worth_knowing", "routine"], "description": "tell: say it to them now (they asked to hear it); needs_you: they must act now; worth_knowing: their digest; routine: the log only."},
            "why": {"type": "string"},
            "rule": {"description": "The rule's number or words."},
            "about": {"type": "string", "description": "The item's key."},
            "detail": {"type": "string", "description": "What was sent, word for word, if anything."}},
            "required": ["title", "did", "level"], "additionalProperties": false}),
        class: Class::Read,
        run: Box::new(|b, args| b.call("routine_note", Value::Object(args.clone()))),
    });
    out.push(Tool {
        name: "routine_verdict",
        title: "Give the check's verdict",
        description: "Only in a check: whether every part of the routine can be done.".into(),
        schema: json!({"type": "object", "properties": {
            "ok": {"type": "boolean"},
            "verified": {"type": "array", "items": {"type": "string"}, "description": "What you confirmed, each in a sentence."},
            "problems": {"type": "array", "items": {"type": "string"}, "description": "What can't be done, each in a sentence the person can act on."}},
            "required": ["ok"], "additionalProperties": false}),
        class: Class::Read,
        run: Box::new(|b, args| b.call("routine_verdict", Value::Object(args.clone()))),
    });
    out
}

/// What a routine's server tells its model.
pub const ROUTINE_INSTRUCTIONS: &str = "These tools are your own abilities on the person's laptop, used for one of their \
routines. Reads run at once. A tool that changes something runs only if the routine's card lists it: under on its own \
it runs at once (even where its description speaks of a preview), under asks first it becomes a draft the person sends, \
and anything else is refused. Ask the person with routine_ask; note every item with routine_note.";

/// The tools every request carries (D68); the rest are found with Claude Code's tool search when a request needs them.
/// What the person does most (todos, time, her topics and console, memory, Slack and Jira by name, her coding threads,
/// tasks and drafts), her own `ask_person`/`say`, and the tools that read her skills. A tool left out costs one search
/// step the first time a conversation uses it; one put in costs its words on every request, so the list stays short
/// (`her_core_tools_stay_small`). Slack and Jira tools are listed by the daemon at run time (`remote`).
pub const CORE: &[&str] = &[
    // Her own.
    "ask_person",
    "say",
    "answer_preview",
    "stream_note",
    "stream_split",
    "topic_open",
    "topic_list",
    "system_now",
    "remember",
    "memories",
    "learn",
    "console_show",
    "skill_get",
    "skill_save",
    // Her memory of the work.
    "find_by_name",
    "search_memory",
    "get_day",
    "project_context",
    "list_meetings",
    "get_meeting",
    "live_meeting",
    "start_recording",
    "stop_recording",
    "list_inbox",
    // Todos and time.
    "list_todos",
    "add_todo",
    "update_todo",
    "set_todo_status",
    "snooze_todo",
    "current_timer",
    "start_timer",
    "stop_timer",
    "add_time",
    // Slack and Jira.
    "slack_search",
    "slack_messages",
    "slack_dm",
    "slack_find_user",
    "slack_post_message",
    "jira_my_issues",
    "jira_get_issue",
    "jira_search",
    "jira_transition",
    "jira_add_comment",
    "jira_add_worklog",
    // Her coding threads, tasks and drafts.
    "coding_overview",
    "coding_thread",
    "coding_send",
    "coding_start",
    "task_list",
    "task_watch",
    "pending_confirm",
    "draft_start",
    "draft_send",
    // The machine.
    "search",
    "app_launch",
    "system_run",
];

/// The ops only the director has (A22.5): the streams' list leaves them out, and the director's leaves out the
/// streams' own tools.
const DIRECTOR_OPS: &[&str] = &[
    "topic_open",
    "topic_rename",
    "topic_list",
    "topic_delete",
    "system_now",
    "machine_set",
    "remember",
    "forget",
    "memories",
    "learn",
];

/// Every tool she has: the agents' tools, `ask_person`, `stream_split`, `stream_note`, and one for each capability no
/// agent tool reaches.
pub fn all() -> Vec<Tool> {
    let mut out = tools::all();
    out.push(ask_person());
    out.push(stream_split());
    out.push(stream_note());
    out.extend(generated_all(false));
    out
}

/// The director's tools (A22.5): the agents' tools, `ask_person`, `say`, and one for each capability no agent tool
/// reaches, her topics, the machine and her memory among them. One session holds every topic, so the streams' tools
/// (`stream_split`, `stream_note`) aren't hers.
pub fn director() -> Vec<Tool> {
    let mut out = tools::all();
    out.push(ask_person());
    out.push(say());
    out.push(answer_preview());
    out.extend(generated_all(true));
    out
}

fn generated_all(director: bool) -> Vec<Tool> {
    let mut out: Vec<Tool> = Vec::new();
    let taken: Vec<&'static str> = tools::all()
        .iter()
        .map(|t| t.name)
        .chain([
            "ask_person",
            "say",
            "answer_preview",
            "stream_split",
            "stream_note",
        ])
        .collect();
    let mut seen: Vec<(Target, &str, Option<&str>)> = Vec::new();
    for c in caps::CAPABILITIES
        .iter()
        .filter(|c| c.tools.is_empty())
        .filter(|c| director || !(c.target == Target::Katniss && DIRECTOR_OPS.contains(&c.op)))
    {
        // The panel's system_run is one tool for its kinds, and so is `routine` (A26.6: one tool for the list's budget);
        // Katniss's other variants are each their own.
        let key = match (c.target, c.op) {
            (Target::Panel, _)
            | (Target::Katniss, "routine" | "heal" | "hands" | "phone" | "learn") => {
                (c.target, c.op, None)
            }
            (Target::Katniss, _) => (c.target, c.op, c.variant),
        };
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        if (c.target, c.op) == (Target::Katniss, "routine") {
            out.push(routine_tool());
            continue;
        }
        if (c.target, c.op) == (Target::Katniss, "learn") {
            out.push(learn_tool());
            continue;
        }
        // Offered only when the person turned self-care on (`self_care()`): her tool list is at its budget.
        if (c.target, c.op) == (Target::Katniss, "heal")
            || (c.target, c.op) == (Target::Katniss, "hands")
            || (c.target, c.op) == (Target::Katniss, "phone")
        {
            continue;
        }
        let siblings: Vec<&'static Capability> = if c.target == Target::Panel {
            caps::CAPABILITIES
                .iter()
                .filter(|s| s.target == c.target && s.op == c.op)
                .collect()
        } else {
            vec![c]
        };
        let mut t = generated(c, &siblings);
        if taken.contains(&t.name) || out.iter().any(|o| o.name == t.name) {
            // A panel op named like one of hers (`search`, `status`): say whose it is.
            t.name = Box::leak(format!("panel_{}", t.name).into_boxed_str());
            t.title = t.name;
        }
        out.push(t);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::tools::Backend;

    #[derive(Default)]
    struct Rec(Vec<(String, Value)>);
    impl Backend for Rec {
        fn call(&mut self, op: &str, params: Value) -> Result<Value, String> {
            self.0.push((op.to_string(), params));
            Ok(json!({"ok": true}))
        }
    }

    #[test]
    fn every_capability_is_one_of_her_tools_and_names_are_unique() {
        every_capability_is_one_of(all(), false);
        every_capability_is_one_of(director(), true);
    }

    fn every_capability_is_one_of(mut tools: Vec<Tool>, director: bool) {
        // The tool for her own care is offered only when the person turns it on, and is still one of her tools.
        tools.extend(self_care());
        tools.extend(system_control());
        tools.extend(phone());
        let mut names: Vec<&str> = tools.iter().map(|t| t.name).collect();
        names.sort_unstable();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n, "unique names");
        for t in &tools {
            assert!(
                // Digits too: MCP allows them, and A19's coding-thread tools are named `t3_*`.
                t.name.len() <= 64
                    && t.name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "{}",
                t.name
            );
            assert_eq!(t.schema["type"], "object", "{}", t.name);
        }
        // Each capability is reached: by an agent tool it lists, or by the generated tool calling its op. The
        // director's own ops are only in the director's list.
        for c in caps::CAPABILITIES
            .iter()
            .filter(|c| director || !(c.target == Target::Katniss && DIRECTOR_OPS.contains(&c.op)))
        {
            if !c.tools.is_empty() {
                for name in c.tools {
                    assert!(
                        names.contains(name),
                        "{}: tool {name} is missing",
                        c.label()
                    );
                }
                continue;
            }
            let reached = tools.iter().any(|t| {
                let mut b = Rec::default();
                let mut args = Map::new();
                if c.op == "system_run" {
                    args.insert("command_id".into(), json!("night-light"));
                }
                if matches!(c.op, "heal" | "hands" | "phone" | "learn") {
                    args.insert("action".into(), json!(c.variant));
                }
                let _ = (t.run)(&mut b, &args);
                b.0.iter().any(|(op, p)| match c.target {
                    Target::Katniss => {
                        op == c.op
                            && match (c.op, c.variant) {
                                ("meeting_do" | "heal" | "hands" | "phone" | "learn", Some(v)) => {
                                    p["action"] == v
                                }
                                ("meeting_stop", Some(_)) => p["discard"] == true,
                                _ => true,
                            }
                    }
                    Target::Panel => op == "panel_call" && p["panel_op"] == c.op,
                })
            });
            assert!(reached, "{} has no tool", c.label());
        }
        assert!(names.contains(&"ask_person"));
    }

    #[test]
    fn a_generated_tool_fixes_its_variant_and_a_panel_op_goes_through_the_panel_door() {
        let tools = all();
        let forget = tools.iter().find(|t| t.name == "meeting_forget").unwrap();
        assert!(forget.schema["properties"].get("action").is_none());
        assert!(
            forget.description.contains("[needs yes]")
                && INSTRUCTIONS.contains("[needs yes] waits for the person's yes"),
            "{}",
            forget.description
        );
        let mut b = Rec::default();
        let args = json!({"meeting": "m1"}).as_object().cloned().unwrap();
        (forget.run)(&mut b, &args).unwrap();
        assert_eq!(b.0[0].0, "meeting_do");
        assert_eq!(b.0[0].1, json!({"meeting": "m1", "action": "forget"}));
        let sys = tools.iter().find(|t| t.name == "system_run").unwrap();
        for kind in ["look:", "session:", "omarchy:"] {
            assert!(sys.description.contains(kind), "{}", sys.description);
        }
        let mut b = Rec::default();
        let args = json!({"command_id": "night-light"})
            .as_object()
            .cloned()
            .unwrap();
        (sys.run)(&mut b, &args).unwrap();
        assert_eq!(
            b.0[0],
            (
                "panel_call".into(),
                json!({"panel_op": "system_run", "params": {"command_id": "night-light"}})
            )
        );
    }

    /// "All of them, but optimized" (the human, 2026-11-28): what she reads stays bounded. Each model round trip
    /// re-reads it from the prompt cache, so the size is the cost of a cold start, measured here.
    /// The director's list (A22.5) has her topics, the machine, her memory and `say`, and none of the streams' tools;
    /// the streams' list has none of the director's.
    #[test]
    fn the_director_s_tools_are_hers_and_the_streams_tools_are_not() {
        let names = |v: Vec<Tool>| v.iter().map(|t| t.name).collect::<Vec<_>>();
        let d = names(director());
        for want in [
            "say",
            "answer_preview",
            "ask_person",
            "topic_open",
            "topic_list",
            "system_now",
            "machine_set",
            "remember",
            "memories",
            "console_show",
            "card_filter",
        ] {
            assert!(d.contains(&want), "{want} missing");
        }
        assert!(!d.contains(&"stream_split") && !d.contains(&"stream_note"));
        let s = names(all());
        assert!(!s.contains(&"topic_open") && !s.contains(&"say") && s.contains(&"stream_split"));
        assert!(
            !s.contains(&"answer_preview"),
            "only the director answers a preview for the person"
        );
        let mut u = d.clone();
        u.sort();
        u.dedup();
        assert_eq!(u.len(), d.len(), "names are unique");
    }

    #[test]
    fn her_tool_list_stays_small() {
        her_list_stays_small(all());
        her_list_stays_small(director());
    }

    /// What every request carries (D68): the always-loaded tools, their words and the schema, plus the instructions. This is
    /// the old 70 kB gate's job; the rest is found by search and costs one step the first time it is used.
    #[test]
    fn her_core_tools_stay_small() {
        for tools in [all(), director()] {
            let core: Vec<&Tool> = tools.iter().filter(|t| CORE.contains(&t.name)).collect();
            let bytes: usize = core
                .iter()
                .map(|t| {
                    t.name.len()
                        + t.description.len()
                        + super::super::published(&t.schema).to_string().len()
                })
                .sum::<usize>()
                + INSTRUCTIONS.len();
            eprintln!(
                "her core: {} tools, {bytes} bytes, ≈ {} tokens",
                core.len(),
                bytes / 4
            );
            assert!(
                bytes < 26_000,
                "{bytes} bytes: a tool added to CORE costs every request"
            );
        }
    }

    /// Every core name is a tool she has (Slack's and Jira's are listed by the daemon at run time).
    #[test]
    fn every_core_tool_exists() {
        let live = |n: &str| n.starts_with("slack_") || n.starts_with("jira_");
        let mut names: Vec<&str> = all().iter().map(|t| t.name).collect();
        names.extend(director().iter().map(|t| t.name));
        for n in CORE {
            assert!(
                live(n) || names.contains(n),
                "{n} is in CORE but not a tool"
            );
        }
        let mut u = CORE.to_vec();
        u.sort_unstable();
        u.dedup();
        assert_eq!(u.len(), CORE.len(), "CORE names are unique");
    }

    fn her_list_stays_small(tools: Vec<Tool>) {
        // What her server sends (`tools/list` in the assistant scope): name, title, description and the compact schema
        // (`published`). Measured on the raw schema before 2026-11-29, which she never reads and which left the title out.
        let text: String = tools
            .iter()
            .map(|t| {
                format!(
                    "{}{}{}{}",
                    t.name,
                    if t.title == t.name { "" } else { t.title },
                    t.description,
                    super::super::published(&t.schema)
                )
            })
            .collect();
        let bytes = text.len() + INSTRUCTIONS.len();
        // ≈ 4 bytes a token.
        eprintln!(
            "her tools: {} tools, {} bytes, ≈ {} tokens",
            tools.len(),
            bytes,
            bytes / 4
        );
        // The whole list is only searched, never sent (D68), so its gate is wide; what every request carries is `CORE`
        // (`her_core_tools_stay_small`). The old gate was 70 kB for the whole list.
        assert!(
            bytes < 190_000,
            "{bytes} bytes (measured 142 kB on 2026-12-01)"
        );
        let generated: Vec<&Tool> = tools
            .iter()
            .filter(|t| !tools::all().iter().any(|a| a.name == t.name))
            .collect();
        for t in generated {
            assert!(
                t.description.len() <= 600,
                "{}: {} bytes",
                t.name,
                t.description.len()
            );
        }
    }
}
