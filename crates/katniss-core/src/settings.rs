//! Settings (PLAN A12.1): an overlay `settings.toml` that wins over the hand-edited `config.toml` key by key.
//! `config.toml` has comments and is never rewritten; Settings (the "Agents and integrations" view, `katniss
//! settings`) only writes the overlay. Only the keys in [`KEYS`] can be set; a value is validated by building
//! the merged config exactly as `katnissd` will, so a bad value is refused with the reason and never saved.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;
use toml::{Table, Value as Toml};

use crate::config::{Config, ConfigError};
use crate::paths::Paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Ty {
    Text,
    Bool,
    /// A whole number.
    Int,
    /// A fraction or other decimal.
    Float,
    /// One of `Key::choices`.
    Choice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Applies {
    /// The daemon picks the value up when it is saved.
    Live,
    /// The daemon reads it at start.
    Restart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Default,
    #[serde(rename = "config.toml")]
    ConfigFile,
    #[serde(rename = "settings.toml")]
    Settings,
}

pub struct Key {
    pub path: &'static str,
    pub section: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub ty: Ty,
    pub choices: &'static [&'static str],
    /// How each choice is shown, in the same order (empty: the choice itself).
    pub choice_labels: &'static [&'static str],
    pub applies: Applies,
}

const fn key(
    path: &'static str,
    section: &'static str,
    label: &'static str,
    help: &'static str,
    ty: Ty,
    applies: Applies,
) -> Key {
    Key {
        path,
        section,
        label,
        help,
        ty,
        choices: &[],
        choice_labels: &[],
        applies,
    }
}

pub const KEYS: &[Key] = &[
    Key {
        choices: &["claude-code", "opencode"],
        ..key(
            "llm.primary",
            "agents",
            "Primary agent",
            "Answers first. claude-code is `claude -p` on your subscription (the only one with a usage guard).",
            Ty::Choice,
            Applies::Live,
        )
    },
    Key {
        choices: &["opencode", "claude-code", "none"],
        ..key(
            "llm.backup",
            "agents",
            "Backup agent",
            "Used when the primary fails, is rate limited or is above the usage thresholds.",
            Ty::Choice,
            Applies::Live,
        )
    },
    key(
        "llm.enabled",
        "agents",
        "Background understanding",
        "Session summaries, features, Daybooks and meeting notes. Off means no model call is ever made in the background.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "llm.models.bulk",
        "agents",
        "Claude model, bulk work",
        "Summaries, grouping, cleanup (a Claude Code alias or id).",
        Ty::Text,
        Applies::Live,
    ),
    key(
        "llm.models.synth",
        "agents",
        "Claude model, writing",
        "Daybook, feature and meeting notes, Ask.",
        Ty::Text,
        Applies::Live,
    ),
    key(
        "llm.models.act",
        "agents",
        "Model for Change with AI",
        "Proposes the changes you ask for on a todo (a Claude Code alias or id; sonnet is Sonnet 5.5).",
        Ty::Text,
        Applies::Live,
    ),
    key(
        "llm.models.assistant",
        "agents",
        "Model for Katniss's conversations",
        "What answers when you talk to Katniss (a Claude Code alias or id; sonnet is Sonnet 5.5).",
        Ty::Text,
        Applies::Live,
    ),
    key(
        "llm.claude_config_dir",
        "agents",
        "Claude account directory",
        "The Claude Code config directory whose subscription is used.",
        Ty::Text,
        Applies::Live,
    ),
    key(
        "llm.fallback.opencode_provider",
        "agents",
        "opencode provider",
        "A provider name from ~/.config/opencode/opencode.json, e.g. acme-litellm.",
        Ty::Text,
        Applies::Live,
    ),
    key(
        "llm.fallback.model",
        "agents",
        "opencode model",
        "The model of that provider, e.g. grok-4.7.",
        Ty::Text,
        Applies::Live,
    ),
    key(
        "llm.fallback.enabled",
        "agents",
        "Allow the opencode agent",
        "Off makes opencode unusable as primary or backup.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "llm.bulk_max_utilization",
        "agents",
        "Claude usage: bulk work waits above",
        "A fraction of the 5-hour or 7-day window, 0 to 1.",
        Ty::Float,
        Applies::Live,
    ),
    key(
        "llm.fallback_at_utilization",
        "agents",
        "Claude usage: everything moves to the backup at",
        "A fraction, 0 to 1, above the value before.",
        Ty::Float,
        Applies::Live,
    ),
    key(
        "jira.enabled",
        "integrations",
        "Jira",
        "Reads the issues the JQL below finds into your todos, and your worklogs into the work log. Nothing is read while this is off.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "jira.jql",
        "integrations",
        "Jira: which issues become todos",
        "A JQL query. The default is every issue assigned to you (narrowed to the active sprint below).",
        Ty::Text,
        Applies::Live,
    ),
    key(
        "jira.active_sprint_only",
        "integrations",
        "Jira: only the active sprint",
        "Only issues of yours in a sprint that is running now become todos; an issue that leaves the sprint is dropped from the list (done, if Jira says so).",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "jira.write_back",
        "integrations",
        "Jira: offer to send worklogs, transitions and comments",
        "Each one is a preview in the Inbox that is sent only when you press \u{21b5}.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "jira.sync_minutes",
        "integrations",
        "Jira: look every (minutes)",
        "How often Katniss asks Jira for changes.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "jira.worklog_days",
        "integrations",
        "Jira: read my worklogs of the last (days)",
        "Your own worklogs, matched to todos by issue key.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "slack.enabled",
        "integrations",
        "Slack",
        "Follows only the conversations you pick, through your slack-mcp with its write tools switched off.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "slack.sync_minutes",
        "integrations",
        "Slack: look every (minutes)",
        "Only what is new is read.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "slack.first_days",
        "integrations",
        "Slack: first read goes back (days)",
        "How far back a newly picked conversation is read once.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "slack.write_back",
        "integrations",
        "Slack: offer to post replies",
        "A reply is a preview that is sent only when you press \u{21b5}.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "gmail.enabled",
        "integrations",
        "Gmail",
        "Reads only the labels you pick (read-only permission). Sign in first: `katniss gmail connect`.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "gmail.notify",
        "integrations",
        "Gmail: notify me about important mail",
        "A desktop notification for each mail Katniss judges important (not marketing, not automated).",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "gmail.sync_minutes",
        "integrations",
        "Gmail: look every (minutes)",
        "How often Katniss asks Gmail for new mail.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "gmail.first_days",
        "integrations",
        "Gmail: first read goes back (days)",
        "How far back the first read of a label goes.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "t3.enabled",
        "integrations",
        "T3 Code",
        "Katniss reads and runs your coding threads in T3 through its outside-agents connection. Turned on when you sign in; every prompt she sends is a preview you confirm.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "gmail.compose",
        "integrations",
        "Gmail: compose and send from Katniss",
        "Needs one more Google permission (compose). Every mail is a preview that is sent only when you press \u{21b5}.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "mcp.allow_writes",
        "agents",
        "Agents may change todos, timers and time entries, and ask for previews",
        "Through `katniss mcp`. A mail or a Jira comment an agent writes is only a preview that waits for your ↵; an agent can never send it, change a setting or sign in.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "mcp.allow_recording",
        "agents",
        "Agents may start and stop call recordings",
        "Off by default: recording audio is yours to start.",
        Ty::Bool,
        Applies::Live,
    ),
    Key {
        choices: crate::voices::IDS,
        choice_labels: crate::voices::LABELS,
        ..key(
            "assistant.voice",
            "agents",
            "Katniss's voice",
            "The voice Katniss answers in, all local: Delia by default and every Phonon voice (instant, on the CPU), Delia with emotion (sounds like a sigh or a laugh, and moods when they're ready in time), twenty Qwen personalities (on the GPU, slower), and one Supertonic backup that also speaks whenever the chosen voice can't start. Ctrl T plays the chosen one; `katniss voice preview <voice>` plays any, and so does asking Katniss.",
            Ty::Choice,
            Applies::Live,
        )
    },
    key(
        "assistant.speak",
        "agents",
        "Katniss speaks her replies",
        "Off: you still talk to her with the Copilot key, and she answers on screen only. Her voice model is never loaded, which saves memory and the GPU. She never speaks during a recorded call.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "assistant.console_mini",
        "agents",
        "Keep Katniss's console minimized",
        "Her console stays a pill under the bar: what she hears, does and says shows in it, and her questions are asked aloud. Point at the pill to open the console; it folds again when the pointer leaves. Also the button in the console's top strip, or say \u{201c}stay minimized\u{201d}.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "assistant.self_care",
        "agents",
        "Katniss may mend and change herself",
        "She can back herself up, check her own health, go back to a backup, and build changes to herself with a coding thread. Restoring, restarting, starting a change and applying one each wait for your yes; a change is checked before it is offered, applied only after a full backup, and goes back by itself if it isn't healthy. See docs/SELF-CARE.md. `katniss heal` always works, with this off.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "assistant.system_control",
        "agents",
        "Katniss may act on your laptop",
        "Her hands: run commands and programs, arrange windows, change files (originals kept for undo), type into apps, look at a window you let her look at, and ask for root through the system's own password dialog. Reaching other people, deleting and touching processes wait for your yes unless you move a rail below. Everything is logged (`katniss actions`). See docs/SELF-CARE.md §10.",
        Ty::Bool,
        Applies::Live,
    ),
    Key {
        choices: &["ask", "run"],
        ..key(
            "hands.rail_delete",
            "agents",
            "Deleting or overwriting: ask first, or just do it",
            "ask: a preview waits for your yes (default). run: she does it at once and says so in the receipt. Her hands must be on (assistant.system_control).",
            Ty::Choice,
            Applies::Live,
        )
    },
    Key {
        choices: &["ask", "run"],
        ..key(
            "hands.rail_process",
            "agents",
            "Stopping or signalling a process, unit or window: ask first, or just do it",
            "ask: a preview waits for your yes (default). run: she does it at once and says so in the receipt. Her hands must be on (assistant.system_control).",
            Ty::Choice,
            Applies::Live,
        )
    },
    Key {
        choices: &["ask", "run"],
        ..key(
            "hands.rail_outside",
            "agents",
            "Reaching other people or services: ask first, or just do it",
            "ask: a preview waits for your yes (default). run: she does it at once and says so in the receipt. Her hands must be on (assistant.system_control).",
            Ty::Choice,
            Applies::Live,
        )
    },
    Key {
        choices: &["ask", "run"],
        ..key(
            "hands.rail_install",
            "agents",
            "Installing software: ask first, or just do it",
            "ask: a preview waits for your yes (default). run: she does it at once and says so in the receipt. Her hands must be on (assistant.system_control).",
            Ty::Choice,
            Applies::Live,
        )
    },
    Key {
        choices: &["ask", "run"],
        ..key(
            "hands.rail_exec",
            "agents",
            "Running other code: ask first, or just do it",
            "ask: a preview waits for your yes (default). run: she does it at once and says so in the receipt. Her hands must be on (assistant.system_control).",
            Ty::Choice,
            Applies::Live,
        )
    },
    Key {
        choices: &["ask", "run"],
        ..key(
            "hands.rail_unknown",
            "agents",
            "Commands she can't read: ask first, or just do it",
            "ask: a preview waits for your yes (default). run: she does it at once and says so in the receipt. Her hands must be on (assistant.system_control).",
            Ty::Choice,
            Applies::Live,
        )
    },
    Key {
        choices: &["ask", "run"],
        ..key(
            "hands.rail_write",
            "agents",
            "Making or changing files: ask first, or just do it",
            "ask: a preview waits for your yes (default for this one is run). run: she does it at once and says so in the receipt. Her hands must be on (assistant.system_control).",
            Ty::Choice,
            Applies::Live,
        )
    },
    key(
        "hands.look_minutes",
        "agents",
        "How long one yes to look at a window lasts",
        "Her screenshots reach Claude, so each look needs your yes; one yes lets her look at that window, again and again, for this many minutes (to find her way around it). 0 asks every time.",
        Ty::Int,
        Applies::Live,
    ),
    Key {
        choices: &["parakeet", "whisper"],
        choice_labels: &["Parakeet", "Whisper"],
        ..key(
            "assistant.ears",
            "agents",
            "How Katniss hears you",
            "Parakeet (NVIDIA, English, names boosted from the words she knows) is quicker and loops less; Whisper (large-v3-turbo) is the earlier one. Takes effect on your next request; if Parakeet isn't installed she uses Whisper.",
            Ty::Choice,
            Applies::Live,
        )
    },
    key(
        "assistant.ears_words",
        "agents",
        "Names for her ears",
        "Names and terms you say that she mishears, separated by commas (PayCo, Keycloak, Paygate). Added to the people, projects, Jira keys and glossary she already knows. Parakeet only.",
        Ty::Text,
        Applies::Live,
    ),
    key(
        "assistant.voice_check",
        "agents",
        "Katniss acts only on your voice",
        "A request in another voice is dropped, one that sounds close is asked again, and someone else's spoken yes confirms nothing. Needs your voiceprint: `katniss voice enroll`.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "assistant.wake_word",
        "agents",
        "Say \u{201c}Katniss\u{201d} to talk",
        "Listens for her name with the mic open, on this laptop only: two seconds of sound are held in memory and never written or sent. Off during a recorded call, on the lock screen and while asleep.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "assistant.wake_ac_only",
        "agents",
        "Listen for her name only on AC power",
        "Saves battery: on battery, only the talk key starts her.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "assistant.follow_up_secs",
        "agents",
        "Keep listening after she answers",
        "Seconds. After she has spoken an answer to something you said, the mic stays open this long for your next request without saying her name; 0 turns it off. Only while \"Say Katniss to talk\" is on. Voice check recommended: anyone's speech nearby can start a request.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "assistant.follow_up_after_key",
        "agents",
        "Keep listening after the talk key too",
        "Off: the follow-up window above opens only after a request started by saying her name; a request you hold the key for is answered and the mic stays shut. On: it opens after those as well.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "assistant.outside_mcp",
        "agents",
        "Other connected tools she may use directly",
        "Names of your connected tool servers (for example figma, sentry), comma separated. She reads with them at once; anything that changes something waits for your yes. Empty: none. Each server's tools are added to her prompt when a new conversation starts (a few at a time is cheap; four big ones cost about 330,000 tokens), and what they read reaches her unredacted. A new conversation picks the list up.",
        Ty::Text,
        Applies::Live,
    ),
    key(
        "assistant.think_secs",
        "agents",
        "How long she waits when you pause to think",
        "Seconds, for a request started by her name: when what you said isn't a finished sentence she waits this long for you to carry on. A finished sentence ends the request after one second.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "assistant.sentence_pause_secs",
        "agents",
        "Quiet that ends a finished sentence",
        "Seconds, for a request started by her name: after you finish a sentence (it ends with a full stop or question mark) this much quiet ends the request.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "assistant.name_grace_secs",
        "agents",
        "How long she waits after her name",
        "Seconds. If you say her name and then nothing, she stops listening after this long without calling the model.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "assistant.hold_max_secs",
        "agents",
        "Longest request she records",
        "Seconds, from 10 to 120. The talk key and a request started by her name stop by themselves at this length and send what they heard.",
        Ty::Int,
        Applies::Live,
    ),
    Key {
        choices: &["director", "streams"],
        ..key(
            "assistant.mode",
            "agents",
            "How Katniss understands you",
            "director: one conversation a day in which she decides what you meant, which tab it belongs to, which tools to use and what the console shows. streams: the older way, where the laptop routes each request by its words first.",
            Ty::Choice,
            Applies::Live,
        )
    },
    Key {
        choices: &["low", "medium", "high"],
        ..key(
            "assistant.effort",
            "agents",
            "How hard Katniss thinks",
            "high understands best; low answers a little sooner.",
            Ty::Choice,
            Applies::Live,
        )
    },
    key(
        "assistant.streams_max",
        "agents",
        "Things Katniss thinks about at once",
        "How many requests she works on at the same time; one more waits for the next free one. Each uses the model subscription like a request of its own.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "assistant.watch_hours",
        "agents",
        "Watch things for at most",
        "Hours. Something Katniss watches for you (a reply, a ticket, a pull request) is let go after this long if nothing happens.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "assistant.keep_days",
        "agents",
        "Keep conversations with Katniss for",
        "Days. Kept redacted on this laptop so you can see what you asked; never in the vault or the search index.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "phone.enabled",
        "agents",
        "Let my phone reach Katniss",
        "Off: every phone request is refused, pairing too. It also needs the phone gateway service running (docs/PHONE.md). A phone can never turn this on.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "phone.text_runs",
        "agents",
        "Typed phone requests run at once",
        "Off: from the phone only Jira, Slack and your coding threads run when you ask (a thumb in a pocket costs more than a keypress); everything else waits for your tap. On: a typed phone request is treated like typing at the laptop.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "phone.full_control",
        "agents",
        "My phone has full control",
        "On: what you can do at the laptop you can do from the paired phone app, with no extra phone-only limit (shell, files, windows, root, settings, merges and deletes included; the laptop's own previews and privacy rules still apply, and a tap is your yes). A lost phone then holds the keys, so remove it at once (`katniss phone revoke`). A Siri Shortcut's token and the watch stay narrower.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "routines.paused",
        "agents",
        "Pause every routine",
        "Nothing a routine does runs while this is on (a holiday, a demo); what arrives meanwhile waits. Each routine is still paused or resumed on its own in Routines.",
        Ty::Bool,
        Applies::Live,
    ),
    key(
        "routines.daily_requests",
        "agents",
        "Model requests a day for routines",
        "For all routines together, on your Claude subscription. At the limit they hold until tomorrow and Katniss says so; a routine's own limit is on its card.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "routines.question_hours",
        "agents",
        "Hours a routine's question waits",
        "A question a routine asked you lapses after this many hours unanswered, or as soon as you have written in the conversation it is about (0: it waits until you answer). It stays in the routine's log as lapsed.",
        Ty::Int,
        Applies::Live,
    ),
    key(
        "assistant.claude_config_dir",
        "agents",
        "Claude account for Katniss",
        "The Claude Code config directory her conversations use. Empty: the one above.",
        Ty::Text,
        Applies::Live,
    ),
    Key {
        choices: &["ask", "auto", "off"],
        ..key(
            "meetings.auto_detect",
            "meetings",
            "When a call starts",
            "ask: say it was detected; auto: start recording; off: do nothing.",
            Ty::Choice,
            Applies::Restart,
        )
    },
    key(
        "meetings.record_mic",
        "meetings",
        "Record my microphone too",
        "Off records only what the other side says.",
        Ty::Bool,
        Applies::Restart,
    ),
    key(
        "meetings.keep_audio_days",
        "meetings",
        "Keep audio for (days)",
        "Audio older than this is deleted only if `meetings.delete_old_audio` is on in config.toml.",
        Ty::Int,
        Applies::Restart,
    ),
    key(
        "worklog.idle_stop_minutes",
        "meetings",
        "Stop the timer after idle minutes",
        "0 never stops it on idleness.",
        Ty::Int,
        Applies::Restart,
    ),
];

pub fn find(path: &str) -> Option<&'static Key> {
    KEYS.iter().find(|k| k.path == path)
}

pub fn overlay_file(paths: &Paths) -> PathBuf {
    paths.config_dir.join("settings.toml")
}

fn read_table(path: &Path) -> Result<Table, ConfigError> {
    let shown = path.display().to_string();
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Table::new()),
        Err(source) => {
            return Err(ConfigError::Read {
                path: shown,
                source,
            })
        }
    };
    text.parse::<Table>().map_err(|e| ConfigError::Parse {
        path: shown,
        message: e.to_string().trim_end().to_string(),
    })
}

fn lookup<'a>(table: &'a Table, path: &str) -> Option<&'a Toml> {
    let mut parts = path.split('.');
    let mut cur = table.get(parts.next()?)?;
    for p in parts {
        cur = cur.as_table()?.get(p)?;
    }
    Some(cur)
}

fn insert(table: &mut Table, path: &str, value: Toml) {
    let mut parts: Vec<&str> = path.split('.').collect();
    let last = parts.pop().unwrap_or_default();
    let mut cur = table;
    for p in parts {
        let entry = cur
            .entry(p.to_string())
            .or_insert_with(|| Toml::Table(Table::new()));
        if !entry.is_table() {
            *entry = Toml::Table(Table::new());
        }
        cur = entry.as_table_mut().expect("just made a table");
    }
    cur.insert(last.to_string(), value);
}

fn remove(table: &mut Table, path: &str) {
    fn go(table: &mut Table, parts: &[&str]) {
        match parts {
            [] => {}
            [last] => {
                table.remove(*last);
            }
            [head, rest @ ..] => {
                if let Some(Toml::Table(t)) = table.get_mut(*head) {
                    go(t, rest);
                    if t.is_empty() {
                        table.remove(*head);
                    }
                }
            }
        }
    }
    go(table, &path.split('.').collect::<Vec<_>>());
}

/// `over` wins over `base`, table by table, key by key.
fn merge(base: &mut Table, over: &Table) {
    for (k, v) in over {
        match (base.get_mut(k), v) {
            (Some(Toml::Table(b)), Toml::Table(o)) => merge(b, o),
            _ => {
                base.insert(k.clone(), v.clone());
            }
        }
    }
}

fn effective_table(paths: &Paths) -> Result<(Table, Table, Table), ConfigError> {
    let file = read_table(&paths.config_file())?;
    let overlay = read_table(&overlay_file(paths))?;
    let mut merged = file.clone();
    merge(&mut merged, &overlay);
    Ok((file, overlay, merged))
}

fn build(merged: &Table, origin: &str) -> Result<Config, ConfigError> {
    let text = toml::to_string(merged).map_err(|e| ConfigError::Parse {
        path: origin.into(),
        message: e.to_string(),
    })?;
    Config::parse(&text, origin)
}

/// `config.toml` with `settings.toml` laid over it. Both files are named in an error, because either can be
/// the one that is wrong.
pub fn load(paths: &Paths) -> Result<Config, ConfigError> {
    let (_, overlay, merged) = effective_table(paths)?;
    if overlay.is_empty() {
        return Config::load(&paths.config_file());
    }
    let origin = format!(
        "{} + {}",
        paths.config_file().display(),
        overlay_file(paths).display()
    );
    build(&merged, &origin)
}

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub key: &'static str,
    pub section: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub ty: Ty,
    pub choices: &'static [&'static str],
    pub choice_labels: &'static [&'static str],
    pub applies: Applies,
    pub value: Value,
    pub source: Source,
    /// What the value would be without the overlay.
    pub base: Value,
}

fn config_value(config: &Config, path: &str) -> Value {
    let whole = serde_json::to_value(config).unwrap_or(Value::Null);
    path.split('.')
        .try_fold(&whole, |cur, p| cur.get(p))
        .cloned()
        .unwrap_or(Value::Null)
}

/// Every settable key with its effective value and where it comes from.
pub fn items(paths: &Paths) -> Result<Vec<Item>, ConfigError> {
    let (file, overlay, merged) = effective_table(paths)?;
    let now = build(&merged, "settings")?;
    let base = build(&file, "config.toml")?;
    Ok(KEYS
        .iter()
        .map(|k| {
            let source = if lookup(&overlay, k.path).is_some() {
                Source::Settings
            } else if lookup(&file, k.path).is_some() {
                Source::ConfigFile
            } else {
                Source::Default
            };
            Item {
                key: k.path,
                section: k.section,
                label: k.label,
                help: k.help,
                ty: k.ty,
                choices: k.choices,
                choice_labels: k.choice_labels,
                applies: k.applies,
                value: config_value(&now, k.path),
                source,
                base: config_value(&base, k.path),
            }
        })
        .collect())
}

fn parse_value(k: &Key, raw: &str) -> Result<Toml, String> {
    let raw = raw.trim();
    match k.ty {
        Ty::Text => {
            if raw.is_empty() {
                Err("can't be empty".into())
            } else {
                Ok(Toml::String(raw.into()))
            }
        }
        Ty::Choice => {
            if k.choices.contains(&raw) {
                Ok(Toml::String(raw.into()))
            } else {
                Err(format!("{raw:?} is not one of {}", k.choices.join(", ")))
            }
        }
        Ty::Bool => match raw.to_ascii_lowercase().as_str() {
            "true" | "on" | "yes" => Ok(Toml::Boolean(true)),
            "false" | "off" | "no" => Ok(Toml::Boolean(false)),
            _ => Err(format!("{raw:?} is not on or off")),
        },
        Ty::Int => raw
            .parse::<u32>()
            .map(|n| Toml::Integer(n.into()))
            .map_err(|_| format!("{raw:?} is not a whole number")),
        Ty::Float => raw
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(Toml::Float)
            .ok_or_else(|| format!("{raw:?} is not a number")),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SetError {
    #[error("unknown setting {0:?}")]
    Unknown(String),
    #[error("{key}: {message}")]
    Refused { key: String, message: String },
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("can't write {path}: {source}")]
    Write {
        path: String,
        source: std::io::Error,
    },
}

/// Validates the whole merged config with the new value and, only if it holds, writes the overlay. A change
/// that is only valid together with another (the backup can't equal the primary) is made in the order that
/// keeps each step valid, or with [`set_many`].
pub fn set(paths: &Paths, key: &str, raw: &str) -> Result<Config, SetError> {
    set_many(paths, &[(key, Some(raw))])
}

/// Several keys at once, all or none; `None` removes the key from the overlay ("Reset to the config file").
pub fn set_many(paths: &Paths, changes: &[(&str, Option<&str>)]) -> Result<Config, SetError> {
    let (file, mut overlay, _) = effective_table(paths)?;
    for (path, raw) in changes {
        let k = find(path).ok_or_else(|| SetError::Unknown((*path).into()))?;
        match raw {
            Some(raw) => {
                let v = parse_value(k, raw).map_err(|message| SetError::Refused {
                    key: (*path).into(),
                    message,
                })?;
                insert(&mut overlay, path, v);
            }
            None => remove(&mut overlay, path),
        }
    }
    let mut merged = file;
    merge(&mut merged, &overlay);
    let config = build(&merged, "settings").map_err(|e| match e {
        ConfigError::Invalid { key, message, .. } => SetError::Refused {
            key: key.into(),
            message,
        },
        other => SetError::Config(other),
    })?;
    write_overlay(paths, &overlay)?;
    Ok(config)
}

fn write_overlay(paths: &Paths, overlay: &Table) -> Result<(), SetError> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let file = overlay_file(paths);
    let fail = |source| SetError::Write {
        path: file.display().to_string(),
        source,
    };
    if overlay.is_empty() {
        return match std::fs::remove_file(&file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(fail(e)),
        };
    }
    crate::paths::ensure_private_dir(&paths.config_dir).map_err(fail)?;
    let text = format!(
        "# Written by Katniss's Settings. config.toml is never changed by it; a key here wins over config.toml.\n# Remove a line (or use \"Reset\" in Settings) to go back to config.toml.\n\n{}",
        toml::to_string(overlay).map_err(|e| fail(std::io::Error::other(e)))?
    );
    let tmp = file.with_extension("toml.tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(fail)?;
    f.write_all(text.as_bytes()).map_err(fail)?;
    f.sync_all().map_err(fail)?;
    std::fs::rename(&tmp, &file).map_err(fail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn paths(name: &str) -> Paths {
        let root =
            std::env::temp_dir().join(format!("katniss-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = Paths::under(&root);
        std::fs::create_dir_all(&p.config_dir).unwrap();
        p
    }

    fn item(paths: &Paths, key: &str) -> Item {
        items(paths)
            .unwrap()
            .into_iter()
            .find(|i| i.key == key)
            .unwrap()
    }

    #[test]
    fn the_overlay_wins_key_by_key_and_config_toml_is_never_touched() {
        let p = paths("wins");
        let original =
            "# my comment\n[llm]\nenabled = true\n[llm.models]\nbulk = \"claude-haiku-5-5\"\n";
        std::fs::write(p.config_file(), original).unwrap();
        assert_eq!(item(&p, "llm.models.bulk").source, Source::ConfigFile);
        assert_eq!(item(&p, "llm.primary").source, Source::Default);

        set(&p, "llm.primary", "opencode").unwrap_err(); // backup is opencode too: refused as a pair
        set_many(
            &p,
            &[
                ("llm.primary", Some("opencode")),
                ("llm.backup", Some("claude-code")),
            ],
        )
        .unwrap();
        set(&p, "llm.models.synth", "opus").unwrap();

        let c = load(&p).unwrap();
        assert_eq!(c.llm.primary, "opencode");
        assert_eq!(c.llm.backup, "claude-code");
        assert_eq!(c.llm.models.synth, "opus");
        assert_eq!(
            c.llm.models.bulk, "claude-haiku-5-5",
            "untouched keys still come from config.toml"
        );
        assert!(c.llm.enabled);
        assert_eq!(item(&p, "llm.primary").source, Source::Settings);
        assert_eq!(item(&p, "llm.primary").base, json!("claude-code"));
        assert_eq!(std::fs::read_to_string(p.config_file()).unwrap(), original);
    }

    #[test]
    fn a_bad_value_is_refused_with_the_reason_and_nothing_is_saved() {
        let p = paths("bad");
        for (key, raw, needle) in [
            ("llm.primary", "gemini", "not one of"),
            ("llm.backup", "claude-code", "same agent"),
            ("llm.bulk_max_utilization", "60", "fractions"),
            ("worklog.idle_stop_minutes", "-3", "whole number"),
            ("worklog.idle_stop_minutes", "99999", "1440"),
            ("llm.models.bulk", "  ", "empty"),
            ("meetings.auto_detect", "sometimes", "not one of"),
            ("assistant.voice", "jennifer", "not one of"),
            ("assistant.hold_max_secs", "500", "10 to 120"),
            ("assistant.think_secs", "0", "1 to 20"),
            ("assistant.follow_up_secs", "600", "0 (off) to 60"),
            ("routines.question_hours", "999", "0 (never) to 168"),
            ("llm.enabled", "maybe", "on or off"),
        ] {
            let e = set(&p, key, raw).unwrap_err().to_string();
            assert!(e.contains(needle), "{key}={raw}: {e}");
        }
        assert!(
            matches!(set(&p, "vault.path", "/x"), Err(SetError::Unknown(_))),
            "only listed keys are settable"
        );
        assert!(!overlay_file(&p).exists());
    }

    #[test]
    fn the_list_of_other_tools_is_a_setting_she_can_change_by_voice() {
        let p = paths("outside");
        set(&p, "assistant.outside_mcp", "figma, sentry").unwrap();
        assert_eq!(load(&p).unwrap().assistant.outside_mcp, "figma, sentry");
        set_many(&p, &[("assistant.outside_mcp", None)]).unwrap();
        assert_eq!(load(&p).unwrap().assistant.outside_mcp, "");
    }

    #[test]
    fn reset_goes_back_to_the_config_file_and_an_empty_overlay_is_removed() {
        let p = paths("reset");
        std::fs::write(p.config_file(), "[worklog]\nidle_stop_minutes = 30\n").unwrap();
        set(&p, "worklog.idle_stop_minutes", "5").unwrap();
        assert_eq!(load(&p).unwrap().worklog.idle_stop_minutes, 5);
        let mode = std::fs::metadata(overlay_file(&p)).unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(mode.permissions().mode() & 0o777, 0o600);
        set_many(&p, &[("worklog.idle_stop_minutes", None)]).unwrap();
        assert_eq!(load(&p).unwrap().worklog.idle_stop_minutes, 30);
        assert!(!overlay_file(&p).exists());
    }

    #[test]
    fn a_broken_overlay_names_its_file() {
        let p = paths("broken");
        std::fs::write(overlay_file(&p), "[llm]\nprimary = \"gemini\"\n").unwrap();
        let e = load(&p).unwrap_err().to_string();
        assert!(
            e.contains("settings.toml") && e.contains("llm.primary"),
            "{e}"
        );
    }

    #[test]
    fn every_key_exists_in_the_config_and_its_choices_validate() {
        let p = paths("keys");
        let all = items(&p).unwrap();
        assert_eq!(all.len(), KEYS.len());
        for i in &all {
            assert_ne!(i.value, Value::Null, "{} isn't a real config key", i.key);
        }
    }
}
