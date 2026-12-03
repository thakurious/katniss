//! `config.toml` (PLAN A1.1). Every key has a default, so a missing file is a valid config. Unknown keys
//! are errors: a typo must not silently fall back to a default. `katnissd` refuses to start on any error
//! and `katniss config check` / `doctor` print the same message.

use std::path::Path;

use chrono::NaiveTime;
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("can't read {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("{path}: {message}")]
    Parse { path: String, message: String },
    #[error("{path}: {key}: {message}")]
    Invalid {
        path: String,
        key: &'static str,
        message: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub general: General,
    pub vault: Vault,
    pub projects: Projects,
    pub sources: Sources,
    pub git: Git,
    pub llm: Llm,
    pub meetings: Meetings,
    pub backfill: Backfill,
    pub worklog: Worklog,
    pub jira: Jira,
    pub slack: Slack,
    pub gmail: Gmail,
    pub mcp: Mcp,
    pub assistant: Assistant,
    pub routines: Routines,
    pub phone: Phone,
    pub hands: Hands,
    pub social: Social,
    pub t3: T3,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    /// Local time at which a day starts (§1.3); work before it belongs to the previous day.
    pub day_starts_at: String,
    /// `auto` (from `/etc/localtime`) or an IANA zone name.
    pub timezone: String,
    /// Seconds without keyboard or pointer input before Katniss counts you as idle (D15).
    pub idle_after_secs: u64,
}

impl Default for General {
    fn default() -> Self {
        Self {
            day_starts_at: "04:00".into(),
            timezone: "auto".into(),
            idle_after_secs: 300,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Vault {
    pub enabled: bool,
    pub path: String,
    pub root: String,
    pub daybook_dir: String,
}

impl Default for Vault {
    fn default() -> Self {
        Self {
            enabled: true,
            path: "~/Documents/Obsidian Vault".into(),
            root: "Katniss".into(),
            daybook_dir: "Daybook".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Projects {
    pub code_roots: Vec<String>,
    /// Project keys never collected (§1.5).
    pub exclude: Vec<String>,
}

impl Default for Projects {
    fn default() -> Self {
        Self {
            code_roots: vec![
                "~/Projects".into(),
                "~/Work".into(),
                "~/.t3/worktrees".into(),
            ],
            exclude: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Git {
    /// Extra author e-mails that count as yours; every repo's and the global `user.email` are added
    /// automatically (PLAN A2.1).
    pub my_emails: Vec<String>,
}

/// `"auto"` or an explicit list of Claude Code config dirs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DirList {
    Keyword(String),
    List(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sources {
    pub git: bool,
    pub github: bool,
    pub claude_code_dirs: DirList,
    pub codex: bool,
    pub opencode: bool,
    pub cursor: bool,
    pub screenshots_dir: String,
    pub window_tracking: bool,
    pub terminal_hook: bool,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            git: true,
            github: true,
            claude_code_dirs: DirList::Keyword("auto".into()),
            codex: true,
            opencode: true,
            cursor: true,
            screenshots_dir: "~/Pictures".into(),
            window_tracking: true,
            terminal_hook: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Llm {
    /// Master switch for A3's background LLM work (session summaries). Off until the human has seen the
    /// call count and said yes (CLAUDE.md): turning it on starts spending the subscription.
    pub enabled: bool,
    /// The agent that answers first: `claude-code` (`claude -p`, the subscription) or `opencode` (a provider/model
    /// from opencode's config, see `fallback`). D24 amendment 2: Claude is the primary.
    pub primary: String,
    /// The agent that answers when the primary fails, is rate limited or is above the usage thresholds: `opencode`,
    /// `claude-code` or `none`. `fallback.enabled = false` also turns it off.
    pub backup: String,
    /// Which subscription account `claude -p` runs as (D17).
    pub claude_config_dir: String,
    /// Bulk jobs wait above this utilization (§1.7).
    pub bulk_max_utilization: f64,
    /// Everything moves to the fallback at or above this utilization.
    pub fallback_at_utilization: f64,
    pub models: Models,
    pub fallback: Fallback,
}

impl Default for Llm {
    fn default() -> Self {
        Self {
            enabled: false,
            primary: "claude-code".into(),
            backup: "opencode".into(),
            claude_config_dir: "~/.local/state/omarchy/agents/accounts/claude/personal".into(),
            bulk_max_utilization: 0.60,
            fallback_at_utilization: 0.90,
            models: Models::default(),
            fallback: Fallback::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Models {
    pub bulk: String,
    pub synth: String,
    /// Change with AI (proposing changes to a todo and, later, other items from a request in words).
    pub act: String,
    /// The voice assistant's conversations (A17.3): Sonnet, made fast by fewer round trips, not a smaller model.
    pub assistant: String,
}

impl Default for Models {
    fn default() -> Self {
        Self {
            bulk: "haiku".into(),
            synth: "sonnet".into(),
            act: "sonnet".into(),
            assistant: "sonnet".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Fallback {
    pub enabled: bool,
    /// Provider name in `~/.config/opencode/opencode.json`; the key is read from there at call time.
    pub opencode_provider: String,
    pub model: String,
}

impl Default for Fallback {
    fn default() -> Self {
        Self {
            enabled: true,
            opencode_provider: "acme-litellm".into(),
            model: "grok-4.7".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Meetings {
    pub keep_audio_days: u32,
    /// Delete the recording of a finished, reviewed meeting once it is `keep_audio_days` old. Off unless the person
    /// turns it on: Katniss never deletes their recordings on its own (D20).
    pub delete_old_audio: bool,
    pub record_mic: bool,
    /// `ask` (say a call was detected), `auto` (start recording when an app opens the microphone for a call)
    /// or `off`.
    pub auto_detect: String,
    /// Apps whose running microphone stream means a call (matched on the binary or application name).
    pub detect_apps: Vec<String>,
    /// Whisper language hint: `auto` or a two-letter code.
    pub language: String,
    /// `roman`, `devanagari` or `as-spoken`.
    pub output_script: String,
    /// Speech model (D13).
    pub model: String,
    pub vad_model: String,
    /// whisper.cpp's `whisper-cli` (D13); its shared libraries sit beside it.
    pub whisper_bin: String,
    /// Tell the voices on the other side of a call apart (A6.5, D21).
    pub diarize: bool,
    /// `katniss-diarize` (native/, built against sherpa-onnx); the libraries sit beside it.
    pub diarize_bin: String,
    pub diarize_segmentation: String,
    pub diarize_embedding: String,
    /// Clustering distance: lower splits voices more eagerly.
    pub diarize_threshold: f32,
}

impl Default for Meetings {
    fn default() -> Self {
        Self {
            keep_audio_days: 14,
            delete_old_audio: false,
            record_mic: true,
            auto_detect: "ask".into(),
            detect_apps: [
                "chrome",
                "chromium",
                "google-chrome",
                "brave",
                "firefox",
                "zen",
                "vivaldi",
                "msedge",
                "slack",
                "zoom",
                "teams",
                "discord",
            ]
            .map(String::from)
            .to_vec(),
            language: "auto".into(),
            output_script: "roman".into(),
            model: "~/.local/share/katniss/models/ggml-large-v3-turbo-q5_0.bin".into(),
            vad_model: "~/.local/share/katniss/models/ggml-silero-v5.1.2.bin".into(),
            whisper_bin: "~/.local/share/katniss/whisper/whisper-cli".into(),
            diarize: true,
            diarize_bin: "~/.local/share/katniss/sherpa/katniss-diarize".into(),
            diarize_segmentation: "~/.local/share/katniss/sherpa/segmentation.onnx".into(),
            diarize_embedding: "~/.local/share/katniss/sherpa/embedding.onnx".into(),
            diarize_threshold: 0.5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Backfill {
    /// Default depth of `katniss backfill` (D17).
    pub days: u32,
}

impl Default for Backfill {
    fn default() -> Self {
        Self { days: 120 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Worklog {
    /// A running timer is stopped (at the last input) once the keyboard and pointer have been still this long and
    /// no call is being recorded; `0` never stops it (D22). A timer also stops when the laptop sleeps.
    pub idle_stop_minutes: u32,
}

impl Default for Worklog {
    fn default() -> Self {
        Self {
            idle_stop_minutes: 15,
        }
    }
}

/// Jira (A12.2). Off until the person turns it on; credentials are read at call time from the file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Jira {
    pub enabled: bool,
    /// The issues that become todos. The default is the clear assignment to you.
    pub jql: String,
    /// Only issues in an active sprint (`sprint in openSprints()` is added to the JQL).
    pub active_sprint_only: bool,
    /// The `jira-mcp` credentials file (host, email, api_token, daily_worklog_limit_hours).
    pub credentials: String,
    pub sync_minutes: u32,
    /// Offer to send worklogs, transitions and comments (always as a preview that waits for ↵).
    pub write_back: bool,
    /// Your own worklogs of the last this many days are read into the work log.
    pub worklog_days: u32,
    /// The human's `jira-mcp` project folder, for full Jira control (D42): `uv run --directory … jira-mcp-server`.
    pub mcp_dir: String,
    pub uv_bin: String,
}

impl Default for Jira {
    fn default() -> Self {
        Self {
            enabled: false,
            jql: "assignee = currentUser()".into(),
            active_sprint_only: true,
            credentials: "~/.config/jira-mcp/credentials.json".into(),
            sync_minutes: 10,
            write_back: false,
            worklog_days: 14,
            mcp_dir: "~/.local/share/jira-mcp".into(),
            uv_bin: "uv".into(),
        }
    }
}

/// Slack (A12.3, A12.3b): through Katniss's own instance of the human's `slack-mcp`, read tools only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Slack {
    pub enabled: bool,
    /// The `slack-mcp` project folder (`uv run --directory … slack-mcp-server`).
    pub server_dir: String,
    pub uv_bin: String,
    pub sync_minutes: u32,
    /// The first read of a conversation goes back this many days.
    pub first_days: u32,
    /// Offer to post a reply (a preview that waits for ↵).
    pub write_back: bool,
}

impl Default for Slack {
    fn default() -> Self {
        Self {
            enabled: false,
            server_dir: "~/.local/share/slack-mcp".into(),
            uv_bin: "uv".into(),
            sync_minutes: 5,
            first_days: 3,
            write_back: false,
        }
    }
}

/// Gmail (A12.4): `gmail.readonly`, plus `gmail.compose` once you allow composing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Gmail {
    pub enabled: bool,
    pub client_file: String,
    pub sync_minutes: u32,
    /// A desktop notification for each important mail.
    pub notify: bool,
    /// The first read goes back this many days.
    pub first_days: u32,
    /// Compose and send from Katniss (and, later, from any agent through Katniss's MCP; always a preview that
    /// waits for ↵). Needs the `gmail.compose` permission, asked for separately.
    pub compose: bool,
}

impl Default for Gmail {
    fn default() -> Self {
        Self {
            enabled: false,
            client_file: "~/.config/katniss/google_client.json".into(),
            sync_minutes: 5,
            notify: true,
            first_days: 2,
            compose: false,
        }
    }
}

/// What agents may do through `katniss mcp` (A8). Reading is always allowed; an agent can never confirm a send,
/// change a setting or start a sign-in, whatever these say.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mcp {
    /// Agents may change Katniss's own data (todos, timers, time entries) and ask for previews of mail and Jira
    /// comments (which still wait for your ↵).
    pub allow_writes: bool,
    /// Agents may start, stop and mark call recordings (off: recording is yours to start).
    pub allow_recording: bool,
    /// The most bytes one tool result carries.
    pub max_result_bytes: u32,
}

impl Default for Mcp {
    fn default() -> Self {
        Self {
            allow_writes: true,
            allow_recording: false,
            max_result_bytes: 20_480,
        }
    }
}

/// Katniss, the voice assistant (A17.11, D45).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Assistant {
    /// Her voice: one of `voices::IDS`.
    pub voice: String,
    /// The Claude Code config directory her conversations run on (the human chose `personal-team-2`, 2026-11-28);
    /// empty: `llm.claude_config_dir`.
    pub claude_config_dir: String,
    /// `low`, `medium` or `high` (A17.3: low).
    pub effort: String,
    /// Conversations are kept this many days, redacted, then deleted (D36); never in the vault or the index.
    pub keep_days: u32,
    /// Her model process exits after this long without a turn (A17.3: 3 minutes).
    pub idle_secs: u64,
    /// She speaks her replies (voice and the panel); the CLI asks for it with `--speak`. Off: text only.
    pub speak: bool,
    /// Her console stays minimized in her pill until the pointer is on it (A28.3); answers and questions don't open it.
    pub console_mini: bool,
    /// She may back herself up, go back, and build changes to herself (A31, D65). Off until the person turns it on:
    /// the `heal` tool isn't offered to her and the daemon refuses its ops.
    pub self_care: bool,
    /// She may act on the laptop: shell, programs, windows, files, keys, screen, root (A32, D66). Off until the person
    /// turns it on: the `hands` tool isn't offered to her and the daemon refuses its ops.
    pub system_control: bool,
    /// Only the person's own voice is acted on (A17.11 part 2): a request whose voice isn't theirs is dropped, one
    /// that is close is asked again, and a spoken yes in another voice confirms nothing. Needs a voiceprint
    /// (`katniss voice enroll`); off until the person turns it on.
    pub voice_check: bool,
    /// Her name starts listening, as the talk key does (A17.9): an always-open mic, so the person's switch, never a
    /// default. Off while a call is recorded, the screen is locked or the laptop sleeps.
    pub wake_word: bool,
    /// The wake word listens only on AC power.
    pub wake_ac_only: bool,
    /// After she finishes speaking to a spoken request, the mic stays open this many seconds for the next request
    /// without her name (D79); 0 turns it off. Only while the wake word is on.
    pub follow_up_secs: u64,
    /// The follow-up window is for requests started by her name; on, a request started by holding the talk key opens it too.
    pub follow_up_after_key: bool,
    /// Claude's other tools she uses directly (D81): the names of servers in the account's Claude config, comma separated.
    /// Empty: none (each one's tools enter her prompt on a new session, and their results reach her unredacted).
    pub outside_mcp: String,
    /// In a request started by her name: how many seconds of quiet she waits for the person to carry on when what they
    /// said so far isn't a finished sentence (D79). A finished sentence ends the request after one second.
    pub think_secs: u64,
    /// In a request started by her name: how many seconds of quiet end it when what the person said so far is a
    /// finished sentence.
    pub sentence_pause_secs: u64,
    /// In a request started by her name: nothing said this many seconds after her name closes it without a model call.
    pub name_grace_secs: u64,
    /// The talk key and her name record at most this many seconds of one request (the speech helpers refuse over 120).
    pub hold_max_secs: u64,
    /// How many streams of conversation may think at once (A18.3; spike P1 measures it). A request over the limit
    /// waits for the next free one.
    pub streams_max: usize,
    /// A watch ends after this many hours if its subject hasn't settled (A18.6).
    pub watch_hours: u64,
    /// `director` (A22, D56: one session a day in which the model decides what was meant, the topic, the tools and
    /// the console; the host relays and keeps the rails) or `streams` (A18's routing by the host, until A22's
    /// acceptance removes it).
    pub mode: String,
    /// The director's session is compacted (a carry-over she writes, a fresh session) once a request's context passes
    /// this many tokens (A22.3). Her prompt and tool list alone are ~70 k of it, so 120 k left room for ~50 k of
    /// conversation: 24 compactions in the day of 2026-12-01 (audit), each one losing detail. 140 k keeps ~60 k of headroom
    /// below a 200 k window for a big tool result and for the carry-over request itself (D74).
    pub compact_tokens: u64,
    /// The speech-to-text for her ears (D77): `parakeet` (NVIDIA Parakeet through transcribe.cpp, names boosted from a
    /// word list) or `whisper` (large-v3-turbo, D39). Read at every request, so a change is live; Parakeet that isn't
    /// installed falls back to whisper.
    pub ears: String,
    /// Names and terms the ears should hear right, added to those she already knows (people, projects, Jira keys, the
    /// glossary): separated by commas or new lines. Parakeet only.
    pub ears_words: String,
    /// Parakeet's GGUF and the Silero VAD in transcribe.cpp's format (`native/hear-parakeet.sh` puts both here).
    pub parakeet_model: String,
    pub parakeet_vad: String,
}

impl Default for Assistant {
    fn default() -> Self {
        Self {
            voice: crate::voices::DEFAULT.into(),
            claude_config_dir: "~/.local/state/omarchy/agents/accounts/claude/personal-team-2"
                .into(),
            // D56 (8): Sonnet at high effort for good.
            effort: "high".into(),
            keep_days: 7,
            idle_secs: 180,
            speak: true,
            console_mini: false,
            self_care: false,
            system_control: false,
            voice_check: false,
            wake_word: false,
            wake_ac_only: false,
            follow_up_secs: 8,
            follow_up_after_key: false,
            outside_mcp: String::new(),
            think_secs: 3,
            sentence_pause_secs: 1,
            name_grace_secs: 4,
            hold_max_secs: 120,
            streams_max: 4,
            watch_hours: 24,
            mode: "director".into(),
            compact_tokens: 140_000,
            ears: "parakeet".into(),
            ears_words: String::new(),
            parakeet_model: "~/.local/share/katniss/models/parakeet-unified-en-0.6b-Q8_0.gguf"
                .into(),
            parakeet_vad: "~/.local/share/katniss/models/silero-vad-v6.2-F32.gguf".into(),
        }
    }
}

/// Her hands (A32, D66): which rails ask for the person's yes. `ask` or `run`; the three the person named start at `ask`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hands {
    /// Deleting or overwriting something that was there.
    pub rail_delete: String,
    /// Stopping, restarting or signalling a process, a unit or a window.
    pub rail_process: String,
    /// Reaching other people or services: sending, posting, pushing, connecting.
    pub rail_outside: String,
    /// Installing software.
    pub rail_install: String,
    /// Running other code (scripts, `make`, `cargo run`).
    pub rail_exec: String,
    /// A command or program she can't read.
    pub rail_unknown: String,
    /// Making or changing files (inside the sandbox).
    pub rail_write: String,
    /// How long one yes to look at a window lasts (minutes); 0 asks every time.
    pub look_minutes: u32,
}

impl Default for Hands {
    fn default() -> Self {
        Self {
            rail_delete: "ask".into(),
            rail_process: "ask".into(),
            rail_outside: "ask".into(),
            rail_install: "ask".into(),
            rail_exec: "ask".into(),
            rail_unknown: "ask".into(),
            rail_write: "run".into(),
            look_minutes: 10,
        }
    }
}

/// The phone (A33, D67): off until the person turns it on; the gateway is a separate service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Phone {
    /// The phone may reach her at all. Off: every phone call is refused, pairing included.
    pub enabled: bool,
    /// The name `tailscale serve` answers to (`laptop.tailnet.ts.net`); the gateway refuses any other `Host` and `Origin`.
    /// Empty: only `localhost` and `127.0.0.1` (a local trial).
    pub host: String,
    /// More names the gateway answers to (a second tailnet name, `localhost` for a trial through a unix socket): the same
    /// checks as `host`, so the list is also what `Origin` may be.
    pub allow_hosts: Vec<String>,
    /// Where the web app's files are served from. Empty: `<data>/phone`.
    pub static_dir: String,
    /// `Tailscale-User-Login` against the login recorded at pairing: `required` (the header must come and match),
    /// `optional` (it must match when it comes: spike P0 has not shown it comes on a unix target), `off`.
    pub login_header: String,
    /// A typed phone request follows D58 (runs what it asks at once) instead of D64's narrower rule.
    pub text_runs: bool,
    /// The paired phone app has full control (the human's decision, 2026-12-01): whatever can be done at the laptop runs from the app
    /// with no phone-only check (no "needs your laptop", no slide); the laptop's own rules (previews the person confirms, redaction,
    /// secrets never read) are the same as at the laptop, and a tap on a preview is the person's yes. A Siri Shortcut's token and the watch
    /// keep their narrower verdicts whatever this says.
    pub full_control: bool,
    /// A device token is replaced on use once it is this many days old (the old one lives five minutes more).
    pub token_days: u32,
    /// Web Push (A33.7): who the push service may write to about this server (VAPID's `sub`, RFC 8292: `mailto:` or `https:`).
    /// It is sent to Apple with every push, so the default names nobody; put a real contact here only if you want one.
    pub push_subject: String,
    /// Push services a subscription may name besides Apple's, Google's, Mozilla's and Microsoft's (a host or a host suffix).
    /// A subscription is the phone's word, so the daemon posts only to these (and never follows a redirect). `127.0.0.1` here
    /// is how the tests reach their fake push service over plain http.
    pub push_hosts: Vec<String>,
    /// `classic` (a payload the service worker shows: iOS 16.4 and later) or `declarative` (Declarative Web Push, iOS 18.4 and
    /// later: the phone shows it itself, and the service worker's handler is a fallback). Not verified on a real iPhone.
    pub push_format: String,
    /// How long an item waits on the laptop, unanswered, before a push may go out (she says it at a pause first, A33.7).
    pub push_wait_secs: u32,
    /// How long a Siri Shortcut's request waits for her before it says it is still working and pushes the answer later (A33.12).
    pub shortcut_wait_secs: u32,
}

impl Default for Phone {
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            allow_hosts: Vec::new(),
            static_dir: String::new(),
            login_header: "optional".into(),
            text_runs: false,
            full_control: false,
            token_days: 7,
            push_subject: "mailto:katniss@example.com".into(),
            push_hosts: Vec::new(),
            push_format: "classic".into(),
            push_wait_secs: 20,
            shortcut_wait_secs: 25,
        }
    }
}

/// Routines (A26, D62): what she keeps doing on her own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Routines {
    /// Every routine holds (a holiday, a demo); nothing runs until it is off again.
    pub paused: bool,
    /// Model requests a day for all routines together; at the limit they hold until tomorrow.
    pub daily_requests: u32,
    /// The model a routine runs on, and how hard it thinks.
    pub model: String,
    pub effort: String,
    /// Routines running at the same time.
    pub max_running: u32,
    /// A run is cut after this long.
    pub run_secs: u64,
    /// The log is kept this many days.
    pub log_days: u32,
    /// A question a routine asked lapses after this many hours unanswered (0: never); it also lapses once the person
    /// has written in the conversation it is about.
    pub question_hours: u32,
}

impl Default for Routines {
    fn default() -> Self {
        Self {
            paused: false,
            daily_requests: 150,
            model: "sonnet".into(),
            effort: "medium".into(),
            max_running: 2,
            run_secs: 300,
            log_days: 30,
            question_hours: 3,
        }
    }
}

/// T3 Code through its outside-agents MCP (A19, D50). The token is in the secret store (`t3-token`), never here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct T3 {
    /// Off until the person signs in.
    pub enabled: bool,
    /// The server's origin; empty: the one in `~/.t3/userdata/server-runtime.json`.
    pub url: String,
    /// Seconds between two reads of T3's events (the event stream is A19.2's).
    pub poll_secs: u64,
}

impl Default for T3 {
    fn default() -> Self {
        Self {
            enabled: false,
            url: String::new(),
            poll_secs: 5,
        }
    }
}

/// Social publishing (A15; LinkedIn only for now, D26 amendment 2). Every post waits for your ↵.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Social {
    /// The profile posts are written for (its persona, its accounts).
    pub default_profile: String,
    /// The loopback port of the sign-in redirect (`http://127.0.0.1:<port>/callback`, registered on the app).
    pub oauth_port: u16,
    /// Where "Recent media" looks for images and videos.
    pub media_dirs: Vec<String>,
    /// Hosts a public post shouldn't name (the leak check warns).
    pub private_hosts: Vec<String>,
    /// Where the app's client id and secret and the tokens are kept: `keyring` (`secret-tool`) or `file` (0600 files
    /// under `~/.config/katniss/secrets/`, for a machine without a keyring).
    pub secrets: String,
    pub linkedin: LinkedIn,
}

impl Default for Social {
    fn default() -> Self {
        Self {
            default_profile: "dev".into(),
            oauth_port: 47823,
            media_dirs: vec!["~/Pictures".into(), "~/Videos".into()],
            private_hosts: Vec::new(),
            secrets: "keyring".into(),
            linkedin: LinkedIn::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LinkedIn {
    /// `Linkedin-Version` sent with every REST call (YYYYMM; each is supported about a year).
    pub version: String,
    /// Who sees a new post unless you pick otherwise: `PUBLIC` or `CONNECTIONS`.
    pub visibility: String,
    pub api_base: String,
    pub oauth_base: String,
}

impl Default for LinkedIn {
    fn default() -> Self {
        Self {
            version: "202611".into(),
            visibility: "PUBLIC".into(),
            api_base: "https://api.linkedin.com".into(),
            oauth_base: "https://www.linkedin.com/oauth/v2".into(),
        }
    }
}

impl Config {
    /// Reads and validates `path`. A missing file gives the defaults.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let shown = path.display().to_string();
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(source) => {
                return Err(ConfigError::Read {
                    path: shown,
                    source,
                })
            }
        };
        Self::parse(&text, &shown)
    }

    /// Parses and validates config text; `origin` names it in error messages.
    pub fn parse(text: &str, origin: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(text).map_err(|e| ConfigError::Parse {
            path: origin.into(),
            message: e.to_string().trim_end().to_string(),
        })?;
        config.validate(origin)?;
        Ok(config)
    }

    fn validate(&self, origin: &str) -> Result<(), ConfigError> {
        let bad = |key: &'static str, message: String| ConfigError::Invalid {
            path: origin.into(),
            key,
            message,
        };
        one_of(
            "assistant.voice",
            &self.assistant.voice,
            crate::voices::IDS,
            origin,
        )?;
        one_of(
            "assistant.ears",
            &self.assistant.ears,
            &["parakeet", "whisper"],
            origin,
        )?;
        one_of(
            "assistant.effort",
            &self.assistant.effort,
            &["low", "medium", "high"],
            origin,
        )?;
        if self.routines.question_hours > 168 {
            return Err(bad(
                "routines.question_hours",
                "expected 0 (never) to 168 hours".into(),
            ));
        }
        if self.assistant.follow_up_secs > 60 {
            return Err(bad(
                "assistant.follow_up_secs",
                "expected 0 (off) to 60 seconds".into(),
            ));
        }
        if !(1..=20).contains(&self.assistant.think_secs) {
            return Err(bad(
                "assistant.think_secs",
                "expected 1 to 20 seconds".into(),
            ));
        }
        if !(1..=5).contains(&self.assistant.sentence_pause_secs) {
            return Err(bad(
                "assistant.sentence_pause_secs",
                "expected 1 to 5 seconds".into(),
            ));
        }
        if !(2..=30).contains(&self.assistant.name_grace_secs) {
            return Err(bad(
                "assistant.name_grace_secs",
                "expected 2 to 30 seconds".into(),
            ));
        }
        if !(10..=120).contains(&self.assistant.hold_max_secs) {
            return Err(bad(
                "assistant.hold_max_secs",
                "expected 10 to 120 seconds (her ears refuse more)".into(),
            ));
        }
        if !(1..=90).contains(&self.assistant.keep_days) {
            return Err(bad("assistant.keep_days", "expected 1 to 90 days".into()));
        }
        if !(30..=3600).contains(&self.assistant.idle_secs) {
            return Err(bad(
                "assistant.idle_secs",
                "expected 30 to 3600 seconds".into(),
            ));
        }
        if self.llm.models.assistant.trim().is_empty() {
            return Err(bad("llm.models.assistant", "is empty".into()));
        }
        parse_hhmm(&self.general.day_starts_at).ok_or_else(|| {
            bad(
                "general.day_starts_at",
                "expected HH:MM, e.g. \"04:00\"".into(),
            )
        })?;
        if self.general.timezone != "auto" && self.general.timezone.parse::<Tz>().is_err() {
            return Err(bad(
                "general.timezone",
                format!(
                    "unknown time zone {:?} (use \"auto\" or an IANA name like \"Asia/Kolkata\")",
                    self.general.timezone
                ),
            ));
        }
        if !(10..=86_400).contains(&self.general.idle_after_secs) {
            return Err(bad(
                "general.idle_after_secs",
                "expected 10 to 86400 seconds".into(),
            ));
        }
        if self.vault.enabled && self.vault.path.trim().is_empty() {
            return Err(bad(
                "vault.path",
                "is empty while the vault is enabled".into(),
            ));
        }
        for (key, value) in [
            ("vault.root", &self.vault.root),
            ("vault.daybook_dir", &self.vault.daybook_dir),
        ] {
            let key: &'static str = key;
            if value.is_empty()
                || value.starts_with('/')
                || value.split('/').any(|part| part == "..")
            {
                return Err(bad(
                    key,
                    format!("{value:?} must be a folder inside the vault"),
                ));
            }
        }
        if let DirList::Keyword(k) = &self.sources.claude_code_dirs {
            if k != "auto" {
                return Err(bad(
                    "sources.claude_code_dirs",
                    format!("expected \"auto\" or a list of paths, got {k:?}"),
                ));
            }
        }
        let (bulk, fallback) = (
            self.llm.bulk_max_utilization,
            self.llm.fallback_at_utilization,
        );
        if !(0.0..=1.0).contains(&bulk) || !(0.0..=1.0).contains(&fallback) || bulk >= fallback {
            return Err(bad(
                "llm",
                format!(
                    "need 0 ≤ bulk_max_utilization < fallback_at_utilization ≤ 1 (fractions, not percent); got {bulk} and {fallback}"
                ),
            ));
        }
        one_of(
            "llm.primary",
            &self.llm.primary,
            &["claude-code", "opencode"],
            origin,
        )?;
        one_of(
            "llm.backup",
            &self.llm.backup,
            &["claude-code", "opencode", "none"],
            origin,
        )?;
        if self.llm.backup == self.llm.primary {
            return Err(bad(
                "llm.backup",
                format!(
                    "is the same agent as llm.primary ({}); pick the other one or \"none\"",
                    self.llm.primary
                ),
            ));
        }
        if self.llm.models.bulk.trim().is_empty()
            || self.llm.models.synth.trim().is_empty()
            || self.llm.models.act.trim().is_empty()
        {
            return Err(bad("llm.models", "model names can't be empty".into()));
        }
        let uses_opencode = self.llm.primary == "opencode"
            || (self.llm.backup == "opencode" && self.llm.fallback.enabled);
        if uses_opencode && self.llm.fallback.model.trim().is_empty() {
            return Err(bad(
                "llm.fallback.model",
                "is empty while the fallback is enabled".into(),
            ));
        }
        if self.meetings.keep_audio_days == 0 {
            return Err(bad(
                "meetings.keep_audio_days",
                "must be at least 1 (audio is needed until transcription finishes)".into(),
            ));
        }
        one_of(
            "meetings.auto_detect",
            &self.meetings.auto_detect,
            &["ask", "auto", "off"],
            origin,
        )?;
        one_of(
            "meetings.output_script",
            &self.meetings.output_script,
            &["roman", "devanagari", "as-spoken"],
            origin,
        )?;
        let lang = &self.meetings.language;
        if lang != "auto" && !(lang.len() == 2 && lang.bytes().all(|c| c.is_ascii_lowercase())) {
            return Err(bad(
                "meetings.language",
                format!("expected \"auto\" or a two-letter code like \"hi\", got {lang:?}"),
            ));
        }
        if self.worklog.idle_stop_minutes > 1440 {
            return Err(bad(
                "worklog.idle_stop_minutes",
                "at most 1440 (a day), or 0 for never".into(),
            ));
        }
        for (key, minutes) in [
            ("jira.sync_minutes", self.jira.sync_minutes),
            ("slack.sync_minutes", self.slack.sync_minutes),
            ("gmail.sync_minutes", self.gmail.sync_minutes),
        ] {
            if !(1..=1440).contains(&minutes) {
                return Err(bad(key, "expected 1 to 1440 minutes".into()));
            }
        }
        if self.jira.enabled && self.jira.jql.trim().is_empty() {
            return Err(bad("jira.jql", "is empty while Jira is enabled".into()));
        }
        if !["required", "optional", "off"].contains(&self.phone.login_header.as_str()) {
            return Err(bad(
                "phone.login_header",
                "expected required, optional or off".into(),
            ));
        }
        if !["classic", "declarative"].contains(&self.phone.push_format.as_str()) {
            return Err(bad(
                "phone.push_format",
                "expected classic or declarative".into(),
            ));
        }
        let subject = self.phone.push_subject.as_str();
        if !(subject.starts_with("mailto:") || subject.starts_with("https://")) {
            return Err(bad(
                "phone.push_subject",
                "expected a mailto: or https: address".into(),
            ));
        }
        if !(1..=120).contains(&self.phone.shortcut_wait_secs) {
            return Err(bad(
                "phone.shortcut_wait_secs",
                "expected 1 to 120 seconds".into(),
            ));
        }
        if !(1..=3600).contains(&self.phone.push_wait_secs) {
            return Err(bad(
                "phone.push_wait_secs",
                "expected 1 to 3600 seconds".into(),
            ));
        }
        if !(1..=365).contains(&self.phone.token_days) {
            return Err(bad("phone.token_days", "expected 1 to 365 days".into()));
        }
        if !(1..=90).contains(&self.jira.worklog_days) {
            return Err(bad("jira.worklog_days", "expected 1 to 90 days".into()));
        }
        if !(1..=30).contains(&self.slack.first_days) || !(1..=30).contains(&self.gmail.first_days)
        {
            return Err(bad(
                "slack.first_days",
                "first_days (slack and gmail) expects 1 to 30 days".into(),
            ));
        }
        if !(2_000..=200_000).contains(&self.mcp.max_result_bytes) {
            return Err(bad(
                "mcp.max_result_bytes",
                "expected 2000 to 200000 bytes".into(),
            ));
        }
        one_of(
            "social.secrets",
            &self.social.secrets,
            &["keyring", "file"],
            origin,
        )?;
        one_of(
            "social.linkedin.visibility",
            &self.social.linkedin.visibility,
            &["PUBLIC", "CONNECTIONS"],
            origin,
        )?;
        let v = &self.social.linkedin.version;
        if v.len() != 6 || !v.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad(
                "social.linkedin.version",
                format!("expected YYYYMM like \"202611\", got {v:?}"),
            ));
        }
        if self.social.oauth_port < 1024 {
            return Err(bad("social.oauth_port", "expected a port from 1024".into()));
        }
        if self.social.default_profile.trim().is_empty() {
            return Err(bad("social.default_profile", "is empty".into()));
        }
        if self.backfill.days > 3650 {
            return Err(bad(
                "backfill.days",
                "more than 10 years; that's a typo".into(),
            ));
        }
        Ok(())
    }

    /// The configured day start, already validated.
    pub fn day_starts_at(&self) -> NaiveTime {
        parse_hhmm(&self.general.day_starts_at).unwrap_or(NaiveTime::MIN)
    }

    /// The configured zone; `auto` reads `/etc/localtime`.
    pub fn timezone(&self) -> Result<Tz, String> {
        if self.general.timezone == "auto" {
            zone_from_localtime(Path::new("/etc/localtime"))
        } else {
            self.general
                .timezone
                .parse()
                .map_err(|_| format!("unknown time zone {:?}", self.general.timezone))
        }
    }
}

fn one_of(
    key: &'static str,
    value: &str,
    allowed: &[&str],
    origin: &str,
) -> Result<(), ConfigError> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(ConfigError::Invalid {
            path: origin.into(),
            key,
            message: format!("{value:?} is not one of {}", allowed.join(", ")),
        })
    }
}

fn parse_hhmm(s: &str) -> Option<NaiveTime> {
    let (h, m) = s.split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    NaiveTime::from_hms_opt(h.parse().ok()?, m.parse().ok()?, 0)
}

/// The zone named by a `/etc/localtime` symlink (`…/zoneinfo/Asia/Kolkata`).
pub fn zone_from_localtime(link: &Path) -> Result<Tz, String> {
    let target = std::fs::read_link(link).map_err(|e| {
        format!(
            "{} is not a symlink to a zone ({e}); set general.timezone",
            link.display()
        )
    })?;
    let target = target.to_string_lossy();
    let name = target
        .rsplit_once("zoneinfo/")
        .map(|(_, n)| n)
        .ok_or_else(|| format!("can't find a zone name in {target}; set general.timezone"))?;
    name.parse().map_err(|_| {
        format!(
            "unknown time zone {name:?} from {}; set general.timezone",
            link.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(text: &str) -> String {
        Config::parse(text, "config.toml").unwrap_err().to_string()
    }

    #[test]
    fn empty_file_gives_the_documented_defaults() {
        let c = Config::parse("", "x").unwrap();
        assert_eq!(c, Config::default());
        assert_eq!(c.general.day_starts_at, "04:00");
        assert_eq!(c.backfill.days, 120);
        assert_eq!(c.llm.models.bulk, "haiku");
        assert!(!c.llm.enabled, "no LLM calls until the human turns them on");
        assert!(c
            .llm
            .claude_config_dir
            .ends_with("accounts/claude/personal"));
        assert!(c.meetings.model.ends_with("ggml-large-v3-turbo-q5_0.bin"));
    }

    #[test]
    fn missing_file_is_the_default_config() {
        let c = Config::load(Path::new("/nonexistent/katniss/config.toml")).unwrap();
        assert_eq!(c, Config::default());
    }

    #[test]
    fn plan_example_parses() {
        let text = r#"
[general]
day_starts_at = "05:30"
timezone = "Asia/Kolkata"
[vault]
enabled = false
[projects]
code_roots = ["~/Projects"]
exclude = ["github.com/someorg/secret-repo"]
[sources]
claude_code_dirs = ["~/.claude", "~/.claude_personal"]
[llm]
bulk_max_utilization = 0.5
fallback_at_utilization = 0.95
[llm.models]
bulk = "claude-haiku-5-5"
[llm.fallback]
enabled = false
model = ""
[meetings]
language = "hi"
output_script = "devanagari"
[backfill]
days = 30
"#;
        let c = Config::parse(text, "x").unwrap();
        assert_eq!(
            c.day_starts_at(),
            NaiveTime::from_hms_opt(5, 30, 0).unwrap()
        );
        assert_eq!(c.timezone().unwrap(), chrono_tz::Asia::Kolkata);
        assert_eq!(
            c.sources.claude_code_dirs,
            DirList::List(vec!["~/.claude".into(), "~/.claude_personal".into()])
        );
        assert_eq!(
            c.llm.models.synth, "sonnet",
            "unset keys keep their default"
        );
        assert_eq!(c.backfill.days, 30);
    }

    #[test]
    fn unknown_keys_are_rejected_with_their_name() {
        let e = err("[general]\nday_start_at = \"04:00\"\n");
        assert!(e.contains("day_start_at"), "{e}");
        assert!(err("[genral]\n").contains("genral"));
    }

    #[test]
    fn invalid_values_name_the_key() {
        let cases = [
            (
                "[general]\nday_starts_at = \"4am\"",
                "general.day_starts_at",
            ),
            (
                "[general]\nday_starts_at = \"24:00\"",
                "general.day_starts_at",
            ),
            ("[general]\ntimezone = \"Mars/Olympus\"", "general.timezone"),
            ("[assistant]\nvoice = \"robot\"", "assistant.voice"),
            ("[assistant]\nears = \"vosk\"", "assistant.ears"),
            ("[general]\nidle_after_secs = 5", "general.idle_after_secs"),
            (
                "[general]\nidle_after_secs = 90000",
                "general.idle_after_secs",
            ),
            ("[vault]\nroot = \"../outside\"", "vault.root"),
            ("[vault]\ndaybook_dir = \"/abs\"", "vault.daybook_dir"),
            ("[vault]\npath = \"\"", "vault.path"),
            (
                "[sources]\nclaude_code_dirs = \"all\"",
                "sources.claude_code_dirs",
            ),
            ("[llm]\nbulk_max_utilization = 60.0", "llm"),
            ("[llm]\nbulk_max_utilization = 0.95", "llm"),
            ("[llm.models]\nsynth = \" \"", "llm.models"),
            (
                "[meetings]\nkeep_audio_days = 0",
                "meetings.keep_audio_days",
            ),
            ("[meetings]\nauto_detect = \"yes\"", "meetings.auto_detect"),
            (
                "[meetings]\noutput_script = \"latin\"",
                "meetings.output_script",
            ),
            ("[meetings]\nlanguage = \"hindi\"", "meetings.language"),
            ("[backfill]\ndays = 100000", "backfill.days"),
        ];
        for (text, key) in cases {
            let e = err(text);
            assert!(e.contains(key), "{text:?} gave {e:?}");
        }
    }

    #[test]
    fn type_errors_carry_a_line_number() {
        let e = err("[backfill]\n\ndays = \"many\"\n");
        assert!(e.contains("line 3"), "{e}");
    }

    #[test]
    fn localtime_symlink_resolves_to_a_zone() {
        let dir = std::env::temp_dir().join(format!("katniss-tz-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let link = dir.join("localtime");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink("/usr/share/zoneinfo/Asia/Kolkata", &link).unwrap();
        assert_eq!(
            zone_from_localtime(&link).unwrap(),
            chrono_tz::Asia::Kolkata
        );
        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, "TZif").unwrap();
        assert!(zone_from_localtime(&link)
            .unwrap_err()
            .contains("general.timezone"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
