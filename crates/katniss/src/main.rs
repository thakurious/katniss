//! `katniss`: the CLI (PLAN A1.5). Talks to `katnissd` over its socket; `doctor` and `config check`
//! also work with the daemon down. Every command takes `--json`.

mod assistant;
mod assistant_eval;
mod backfill;
mod client;
mod connect;
mod doctor;
mod features;
mod hands_cli;
mod heal;
mod keep_cmd;
mod knowledge;
mod learn;
mod mcp;
mod meeting;
mod panel_blocks;
mod panel_connect;
mod panel_ext;
mod panel_jira;
mod panel_learned;
mod panel_meetings;
mod panel_posts;
mod panel_routines;
mod panel_settings;
mod panel_todos;
mod panel_worklog;
mod phone;
mod search;
mod settings;
mod setup;
mod skills;
mod social;
mod time;
mod todo;
mod trace;
mod usage;
mod voice;

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use katniss_core::config::Config;
use katniss_core::paths::Paths;
use serde_json::{json, Value};

#[derive(Parser)]
#[command(
    name = "katniss",
    version,
    about = "Katniss: your work and meetings, remembered"
)]
struct Cli {
    /// Print machine-readable JSON instead of text.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum SetupCmd {
    /// Show the work views in the panel (writes ~/.config/katniss-panel/extensions/katniss.toml after asking).
    Panel {
        /// Don't ask.
        #[arg(long)]
        yes: bool,
    },
    /// Show how to register Katniss's MCP server in Claude Code, Codex, Cursor or opencode; with `--agent X --apply` it does it (asks first, backs the file up).
    Mcp {
        /// claude, codex, cursor or opencode.
        #[arg(long)]
        agent: Option<String>,
        /// Make the change (without it nothing is touched).
        #[arg(long)]
        apply: bool,
        /// Don't ask.
        #[arg(long)]
        yes: bool,
    },
    /// Install (or `--remove`) her root helper: one root-owned program and one sudoers line, so named root actions (restart
    /// Bluetooth, install a repo package, set the time zone, read the journal) need no password. Shows the script and stops
    /// unless `--yes`; with it, the system's own password dialog asks you once (docs/SELF-CARE.md §10.5).
    Root {
        /// Run the script (through pkexec).
        #[arg(long)]
        yes: bool,
        /// Take the helper and the sudoers line away again.
        #[arg(long)]
        remove: bool,
        /// The katniss-root binary to install (default: the one beside this katniss).
        #[arg(long)]
        helper: Option<std::path::PathBuf>,
    },
    /// Bind SUPER+ALT+R (record) and SUPER+ALT+M (mark a moment) in Hyprland (writes ~/.config/hypr/katniss.lua and one line in bindings.lua after asking).
    Keys {
        /// Don't ask.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)] // parsed once per run: boxing the eval's options would only add noise
enum AssistantCmd {
    /// How she has sounded, measured from what she said: repetition, acknowledgements, timings, model requests.
    Stats {
        /// How many days back.
        #[arg(long, default_value_t = 7)]
        days: u32,
        /// Only these conversations.
        #[arg(long = "conversation")]
        conversations: Vec<i64>,
    },
    /// The live evaluation (D49): a fixed set of requests against a temporary daemon of this build, on her account,
    /// as try-outs. Calls the real model: needs --live or KATNISS_LIVE=1.
    Eval {
        #[arg(long)]
        live: bool,
        /// The request set (default: the built-in evals/assistant/requests.json).
        #[arg(long)]
        set: Option<std::path::PathBuf>,
        /// Where the run goes (default ~/.cache/katniss-build/eval/<label>-<time>).
        #[arg(long)]
        out: Option<std::path::PathBuf>,
        /// A name for the run (before, after, …).
        #[arg(long, default_value = "run")]
        label: String,
        /// Only these request ids.
        #[arg(long)]
        only: Vec<String>,
        /// Her voice for the run (a voice id); default the chosen one.
        #[arg(long)]
        voice: Option<String>,
        /// Play her voice instead of throwing it away at its pace.
        #[arg(long)]
        aloud: bool,
        /// Spike P1 (A18.10): how many streams think at once, e.g. 1,2,4,6. Runs sets of that many requests at the
        /// same time (try-outs, no voice) and reports memory, time and the subscription's use instead of the talk eval.
        #[arg(long, value_delimiter = ',')]
        streams: Vec<usize>,
        /// Sets per stream count in the spike (one stream: four single turns).
        #[arg(long, default_value_t = 3)]
        sets: usize,
        /// Don't start when the five-hour use is at or over this fraction.
        #[arg(long, default_value_t = 0.60)]
        max_use: f64,
        /// The katnissd to run (default: the one beside this katniss).
        #[arg(long)]
        katnissd: Option<std::path::PathBuf>,
        /// A katniss-tts build to speak with (default: the installed one).
        #[arg(long)]
        tts_bin: Option<std::path::PathBuf>,
        /// A Qwen voices directory with staged emotion banks (default: the installed one).
        #[arg(long)]
        qwen_voices: Option<std::path::PathBuf>,
        /// A katniss-say build (the warm Supertonic/Pocket helper) to speak with.
        #[arg(long)]
        say_bin: Option<std::path::PathBuf>,
        /// A Chatterbox folder (from native/chatterbox-tts.sh) to speak with.
        #[arg(long)]
        chatterbox_dir: Option<std::path::PathBuf>,
    },
    /// The live judge (D49): one batched model call per evaluation run scores how she talked (yes/no rubric).
    Judge {
        #[arg(long)]
        live: bool,
        /// Evaluation run directories.
        #[arg(long = "run", required = true)]
        runs: Vec<std::path::PathBuf>,
    },
    /// What she knows about your people and work, written by the model from what is indexed here (one model request;
    /// needs --live): ~/.local/share/katniss/knowledge.md, read into her prompt.
    Knowledge {
        #[arg(long)]
        live: bool,
        /// Print the facts the model would read, and stop (no model request).
        #[arg(long)]
        facts: bool,
    },
}

#[derive(Subcommand)]
enum McpCmd {
    /// What the server offers: every tool with what it can do.
    Tools,
}

#[derive(Subcommand)]
enum Cmd {
    /// What the daemon is doing.
    Status,
    /// Check everything Katniss depends on.
    Doctor,
    /// What she did with her hands (shell, programs, windows, files): the log, and undoing a file change.
    Actions {
        #[command(subcommand)]
        cmd: Option<hands_cli::ActionsCmd>,
        /// How many, newest first.
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Only this action (shell, run, windows, claude, files, keys, screen, sudo).
        #[arg(long)]
        of: Option<String>,
    },
    /// Backups, rollback and changes to herself (docs/SELF-CARE.md): works with the daemon down.
    Heal {
        #[command(subcommand)]
        cmd: heal::HealCmd,
    },
    /// The secrets keeper (D83): logins kept encrypted, imported from the browser. For you only: a password is never said
    /// to her model, so adding, importing and removing happen here.
    Keep {
        #[command(subcommand)]
        cmd: keep_cmd::KeepCmd,
    },
    /// Your task list (Katniss's own; Jira keys are only aliases).
    Todo {
        #[command(subcommand)]
        cmd: todo::TodoCmd,
    },
    /// Time on your todos: the timer, typed time and the day's work log.
    Time {
        #[command(subcommand)]
        cmd: time::TimeCmd,
    },
    /// Recorded calls: transcripts, notes, retries.
    Meeting {
        #[command(subcommand)]
        cmd: meeting::MeetingCmd,
    },
    /// Connect Katniss to other programs.
    Setup {
        #[command(subcommand)]
        cmd: SetupCmd,
    },
    /// Serve Katniss to any agent over MCP (stdio). Point a client at `katniss mcp`; `katniss mcp tools` lists what it offers.
    Mcp {
        #[command(subcommand)]
        cmd: Option<McpCmd>,
        /// Change nothing: reads are real, every write (Katniss's, Slack's, Jira's) answers what it would do.
        #[arg(long)]
        dry_run: bool,
        /// `assistant`: the voice assistant's tools (katnissd starts this for each conversation).
        #[arg(long, value_parser = ["agent", "assistant", "routine"], default_value = "agent", hide = true)]
        scope: String,
        /// The routine and its run (with `--scope routine`, A26.5).
        #[arg(long, hide = true)]
        routine: Option<i64>,
        #[arg(long, hide = true)]
        run: Option<i64>,
        /// The assistant's conversation (with `--scope assistant`).
        #[arg(long, hide = true)]
        conversation: Option<i64>,
    },
    /// Run as a Katniss extension (Katniss starts this itself once `katniss setup panel` has run).
    PanelExt,
    /// The gate on Claude's other tools in her session (a `PreToolUse` hook: reads stdin, answers on stdout; D81).
    #[command(hide = true)]
    OutsideGate,
    /// Talk to Katniss by typing: `katniss assistant "what's on my plate today?"`; with no words, a conversation here.
    #[command(args_conflicts_with_subcommands = true)]
    Assistant {
        #[command(subcommand)]
        cmd: Option<AssistantCmd>,
        /// What you'd say to her.
        words: Vec<String>,
        /// Carry on a conversation (its number is in every answer).
        #[arg(long)]
        conversation: Option<i64>,
        /// She says her answer aloud too.
        #[arg(long)]
        speak: bool,
        /// A try-out: reads are real, nothing is changed or sent.
        #[arg(long)]
        dry_run: bool,
    },
    /// Ask a question about your work; the answer streams with numbered sources.
    Ask {
        /// The question.
        #[arg(required = true)]
        question: Vec<String>,
    },
    /// Configuration.
    Config {
        #[command(subcommand)]
        cmd: ConfigCmd,
    },
    /// The job queue.
    Jobs {
        #[command(subcommand)]
        cmd: JobsCmd,
    },
    /// Projects: the only partition of your work (a repo's normalized remote URL).
    Projects {
        #[command(subcommand)]
        cmd: ProjectsCmd,
    },
    /// Days: close one (writes its Daybook), list them.
    Day {
        #[command(subcommand)]
        cmd: DayCmd,
    },
    /// The standup text of a day (default: the latest day that has one).
    Standup {
        /// YYYY-MM-DD.
        date: Option<String>,
    },
    /// The pieces of work Katniss has grouped (a branch or ticket: its sessions, commits and PRs).
    Features {
        /// Only this project (id, key or name).
        #[arg(long)]
        project: Option<String>,
        /// active, merged, stale or abandoned; repeatable.
        #[arg(long = "status")]
        status: Vec<String>,
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
    /// Keyword search over sessions, commits and PRs.
    Search {
        /// Words to find; all of them must match (as prefixes), else any.
        #[arg(required = true)]
        query: Vec<String>,
        /// Only this project (id, key or name).
        #[arg(long)]
        project: Option<String>,
        /// Only from this day on: YYYY-MM-DD or 7d.
        #[arg(long)]
        since: Option<String>,
        /// Only before this day: YYYY-MM-DD or 7d.
        #[arg(long)]
        until: Option<String>,
        /// session, commit or pr; repeatable.
        #[arg(long = "kind")]
        kinds: Vec<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Claude subscription use, where a call would go, and what Katniss has sent.
    Usage {
        /// Look back this many days.
        #[arg(long, default_value_t = 7)]
        days: u32,
    },
    /// Jira, Slack and Gmail: status, reading now, forgetting.
    Integrations {
        #[command(subcommand)]
        cmd: connect::IntegrationsCmd,
    },
    /// What waits for your ↵ before it is sent to Jira or Gmail.
    Pending {
        #[command(subcommand)]
        cmd: connect::PendingCmd,
    },
    /// Write mail (a preview that waits for your ↵).
    Mail {
        #[command(subcommand)]
        cmd: connect::MailCmd,
    },
    /// Gmail sign-in.
    Gmail {
        #[command(subcommand)]
        cmd: connect::GmailCmd,
    },
    /// T3 Code: sign in, status, its tools.
    T3 {
        #[command(subcommand)]
        cmd: connect::T3Cmd,
    },
    /// Jira: propose a comment (a preview that waits for your ↵).
    Jira {
        #[command(subcommand)]
        cmd: connect::JiraCmd,
    },
    /// LinkedIn: connect, see the account, pick the public projects (A15).
    Social {
        #[command(subcommand)]
        cmd: social::SocialCmd,
    },
    /// Post to LinkedIn: `katniss post "text" [--media file]…` shows it exactly and asks before anything goes out;
    /// `katniss post list|show|send|retry|discard|delete` for the rest.
    #[command(args_conflicts_with_subcommands = true)]
    Post {
        #[command(subcommand)]
        cmd: Option<social::PostCmd>,
        #[command(flatten)]
        new: social::NewPost,
    },
    /// Agents and options (the same as the "Agents and integrations"); saved in settings.toml, never in config.toml.
    Settings {
        #[command(subcommand)]
        cmd: settings::SettingsCmd,
    },
    /// Your phone (A33): pair it, see it, remove it. Needs `phone.enabled` and the gateway service (docs/PHONE.md).
    Phone {
        #[command(subcommand)]
        cmd: phone::PhoneCmd,
    },
    /// What she has learned about how you work: lessons, why she did something, how often she is corrected.
    Learn {
        #[command(subcommand)]
        cmd: learn::LearnCmd,
    },
    /// Her skills: the ways you do things that she loads when a request is about one.
    Skills {
        #[command(subcommand)]
        cmd: skills::SkillsCmd,
    },
    /// Katniss's voices: list, hear one, choose one.
    Voice {
        #[command(subcommand)]
        cmd: voice::VoiceCmd,
    },
    /// The talk key: `katniss listen start` while it is held, `katniss listen stop` when it is let go.
    Listen {
        #[command(subcommand)]
        cmd: voice::ListenCmd,
    },
    /// Import older history. `--dry-run` shows what it would cost without spending anything.
    Backfill {
        /// How many days back (default: `backfill.days` from config.toml).
        #[arg(long)]
        days: Option<u32>,
        /// Count and estimate only: no import, no `claude -p` calls.
        #[arg(long)]
        dry_run: bool,
        /// Don't ask for confirmation (you have approved the call count shown by `--dry-run`).
        #[arg(long)]
        yes: bool,
        /// Show which collectors still have a backfill to finish.
        #[arg(long, conflicts_with_all = ["dry_run", "yes"])]
        status: bool,
    },
}

#[derive(Subcommand)]
enum DayCmd {
    /// Write a day's Daybook now (one Sonnet call). Default: today.
    Close {
        /// YYYY-MM-DD.
        date: Option<String>,
    },
    /// Recent days and whether they are closed.
    List {
        #[arg(long, default_value_t = 14)]
        limit: i64,
    },
}

#[derive(Subcommand)]
enum ProjectsCmd {
    /// Every project with its activity.
    List,
    /// Change a project's display name.
    Rename {
        /// Id, key (github.com/owner/repo) or name.
        project: String,
        name: String,
    },
    /// Stop collecting a project (existing data stays until `katniss forget`, which arrives later).
    Exclude {
        project: String,
        /// Collect it again.
        #[arg(long)]
        include: bool,
    },
    /// Make a project public or private (D27): posts about your work use only public projects.
    Public {
        project: String,
        /// on or off.
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    /// Validate config.toml and print the effective configuration.
    Check,
    /// Print the config file's path.
    Path,
}

#[derive(Subcommand)]
enum JobsCmd {
    /// Recent jobs, newest first.
    List {
        /// Only these states (queued, running, done, failed, dead, cancelled); repeatable.
        #[arg(long = "state")]
        states: Vec<String>,
        #[arg(long, default_value_t = 30)]
        limit: i64,
    },
    /// Run a failed, dead or cancelled job again.
    Retry { id: i64 },
    /// Cancel a queued job.
    Cancel { id: i64 },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let paths = Paths::from_env();
    match run(&cli, &paths) {
        Ok(code) => code,
        Err(e) => {
            if cli.json {
                println!("{}", json!({"ok": false, "error": format!("{e:#}")}));
            } else {
                eprintln!("katniss: {e:#}");
            }
            ExitCode::FAILURE
        }
    }
}

fn print(json_out: bool, value: &Value, text: impl FnOnce() -> String) {
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(value).unwrap_or_default()
        );
    } else {
        print!("{}", text());
    }
}

fn run(cli: &Cli, paths: &Paths) -> anyhow::Result<ExitCode> {
    match &cli.cmd {
        Cmd::Status => {
            let mut c = client::Client::connect(&paths.socket())?;
            let s = c.call("status", json!({}))?;
            print(cli.json, &s, || status_text(&s));
        }
        Cmd::Doctor => {
            let checks = doctor::run(paths);
            let failed = checks.iter().any(|c| c.status == doctor::Status::Fail);
            let v = json!(checks);
            print(cli.json, &v, || doctor::text(&checks));
            if failed {
                return Ok(ExitCode::FAILURE);
            }
        }
        Cmd::Config {
            cmd: ConfigCmd::Path,
        } => {
            let p = paths.config_file();
            print(cli.json, &json!({"path": p}), || {
                format!("{}\n", p.display())
            });
        }
        Cmd::Config {
            cmd: ConfigCmd::Check,
        } => {
            let file = paths.config_file();
            let c = katniss_core::settings::load(paths)?;
            let tz = c.timezone().map_err(anyhow::Error::msg)?;
            let v = json!({"ok": true, "path": file, "exists": file.exists(), "timezone": tz.name(), "config": c});
            print(cli.json, &v, || {
                let source = if file.exists() {
                    format!("{} is valid", file.display())
                } else {
                    format!("{} doesn't exist; using the defaults", file.display())
                };
                let body = toml_text(&c);
                format!("{source} (time zone {}).\n\n{body}", tz.name())
            });
        }
        Cmd::Projects { cmd } => {
            let mut c = client::Client::connect(&paths.socket())?;
            match cmd {
                ProjectsCmd::List => {
                    let r = c.call("projects_list", json!({}))?;
                    print(cli.json, &r, || projects_text(&r["projects"]));
                }
                ProjectsCmd::Rename { project, name } => {
                    let r = c.call("projects_rename", json!({"project": project, "name": name}))?;
                    print(cli.json, &r, || {
                        format!(
                            "{} is now called {name:?}.\n",
                            r["project"]["key"].as_str().unwrap_or("?")
                        )
                    });
                }
                ProjectsCmd::Public { project, state } => {
                    let r = c.call(
                        "social_project_public",
                        json!({"project": project, "on": state == "on"}),
                    )?;
                    print(cli.json, &r, || {
                        format!(
                            "{} is {}.\n",
                            r["project"]["name"].as_str().unwrap_or("?"),
                            if state == "on" {
                                "public: posts may draw on it"
                            } else {
                                "private"
                            }
                        )
                    });
                }
                ProjectsCmd::Exclude { project, include } => {
                    let r = c.call(
                        "projects_exclude",
                        json!({"project": project, "excluded": !include}),
                    )?;
                    print(cli.json, &r, || {
                        let key = r["project"]["key"].as_str().unwrap_or("?");
                        if *include {
                            format!("{key} is collected again.\n")
                        } else {
                            format!(
                                "{key} is excluded: nothing new is collected. Data collected earlier is still stored.\n"
                            )
                        }
                    });
                }
            }
        }
        Cmd::Todo { cmd } => return todo::run(cli, paths, cmd),
        Cmd::Time { cmd } => return time::run(cli, paths, cmd),
        Cmd::Meeting { cmd } => return meeting::run(cli, paths, cmd),
        Cmd::Setup {
            cmd: SetupCmd::Panel { yes },
        } => return setup::panel(paths, *yes),
        Cmd::Setup {
            cmd: SetupCmd::Keys { yes },
        } => return setup::keys(paths, *yes),
        Cmd::Setup {
            cmd:
                SetupCmd::Root {
                    yes,
                    remove,
                    helper,
                },
        } => return hands_cli::setup_root(cli, *yes, *remove, helper.as_deref()),
        Cmd::Setup {
            cmd: SetupCmd::Mcp { agent, apply, yes },
        } => return mcp::setup::run(paths, agent.as_deref(), *apply, *yes),
        Cmd::PanelExt => {
            panel_ext::run(paths)?;
        }
        Cmd::OutsideGate => return Ok(outside_gate(paths)),
        Cmd::Ask { question } => return ask(cli, paths, &question.join(" ")),
        Cmd::Assistant {
            cmd: Some(AssistantCmd::Knowledge { live, facts }),
            ..
        } => {
            if *facts {
                let db = katniss_core::db::open(&paths.db_file())?;
                println!(
                    "{}",
                    katniss_core::redact::redact(&knowledge::facts(&db)).text
                );
                return Ok(std::process::ExitCode::SUCCESS);
            }
            if !*live && std::env::var("KATNISS_LIVE").as_deref() != Ok("1") {
                anyhow::bail!("this asks the model once on your account: run with --live");
            }
            return knowledge::build(paths);
        }
        Cmd::Assistant {
            cmd:
                Some(AssistantCmd::Stats {
                    days,
                    conversations,
                }),
            ..
        } => return assistant::stats(cli, paths, *days, conversations),
        Cmd::Assistant {
            cmd:
                Some(AssistantCmd::Eval {
                    live,
                    set,
                    out,
                    label,
                    only,
                    voice,
                    aloud,
                    streams,
                    sets,
                    max_use,
                    katnissd,
                    tts_bin,
                    qwen_voices,
                    say_bin,
                    chatterbox_dir,
                }),
            ..
        } => {
            return assistant_eval::run(
                paths,
                &assistant_eval::Opts {
                    live: *live,
                    set: set.clone(),
                    out: out.clone(),
                    label: label.clone(),
                    only: only.clone(),
                    voice: voice.clone(),
                    aloud: *aloud,
                    streams: streams.clone(),
                    sets: *sets,
                    max_use: *max_use,
                    katnissd: katnissd.clone(),
                    tts_bin: tts_bin.clone(),
                    qwen_voices: qwen_voices.clone(),
                    say_bin: say_bin.clone(),
                    chatterbox_dir: chatterbox_dir.clone(),
                },
            )
        }
        Cmd::Assistant {
            cmd: Some(AssistantCmd::Judge { live, runs }),
            ..
        } => return assistant_eval::judge(paths, runs, *live),
        Cmd::Assistant {
            cmd: None,
            words,
            conversation,
            speak,
            dry_run,
        } => {
            return assistant::run(
                cli,
                paths,
                &assistant::Opts {
                    words: words.clone(),
                    conversation: *conversation,
                    speak: *speak,
                    dry_run: *dry_run,
                },
            )
        }
        Cmd::Search {
            query,
            project,
            since,
            until,
            kinds,
            limit,
        } => {
            return search::run(
                cli,
                paths,
                search::Args {
                    query: query.join(" "),
                    project: project.clone(),
                    since: since.clone(),
                    until: until.clone(),
                    kinds: kinds.clone(),
                    limit: *limit,
                },
            )
        }
        Cmd::Features {
            project,
            status,
            limit,
        } => return features::run(cli, paths, project.clone(), status.clone(), *limit),
        Cmd::Usage { days } => return usage::run(cli, paths, *days),
        Cmd::Settings { cmd } => return settings::run(cli, paths, cmd),
        Cmd::Learn { cmd } => return learn::run(cli, paths, cmd),
        Cmd::Skills { cmd } => return skills::run(cli, paths, cmd),
        Cmd::Phone { cmd } => return phone::run(cli, paths, cmd),
        Cmd::Heal { cmd } => return heal::run(cli, paths, cmd),
        Cmd::Keep { cmd } => return keep_cmd::run(cli, paths, cmd),
        Cmd::Actions { cmd, limit, of } => {
            return hands_cli::run(cli, paths, cmd.as_ref(), *limit, of.as_deref())
        }
        Cmd::Voice { cmd } => return voice::run(cli, paths, cmd),
        Cmd::Listen { cmd } => return voice::listen(cli, paths, cmd),
        Cmd::Mcp {
            cmd: None,
            dry_run,
            scope,
            conversation,
            routine,
            run,
        } => {
            let assistant = (scope == "assistant").then(|| conversation.unwrap_or(0));
            let routine = (scope == "routine").then(|| (routine.unwrap_or(0), run.unwrap_or(0)));
            return mcp::run(paths, *dry_run, assistant, routine);
        }
        Cmd::Mcp {
            cmd: Some(McpCmd::Tools),
            ..
        } => return mcp::list(cli),
        Cmd::Social { cmd } => return social::social(cli, paths, cmd),
        Cmd::Post { cmd: Some(cmd), .. } => return social::post(cli, paths, cmd),
        Cmd::Post { cmd: None, new } => return social::new_post(cli, paths, new),
        Cmd::Integrations { cmd } => return connect::integrations(cli, paths, cmd),
        Cmd::Pending { cmd } => return connect::pending(cli, paths, cmd),
        Cmd::Mail { cmd } => return connect::mail(cli, paths, cmd),
        Cmd::Gmail { cmd } => return connect::gmail(cli, paths, cmd),
        Cmd::T3 { cmd } => return connect::t3(cli, paths, cmd),
        Cmd::Jira { cmd } => return connect::jira(cli, paths, cmd),
        Cmd::Backfill {
            days,
            dry_run,
            yes,
            status,
        } => return backfill::run(cli, paths, *days, *dry_run, *yes, *status),
        Cmd::Day { cmd } => {
            let mut c = client::Client::connect(&paths.socket())?;
            match cmd {
                DayCmd::Close { date } => {
                    let params = date
                        .as_ref()
                        .map_or_else(|| json!({}), |d| json!({"day": d}));
                    let r = c.call("day_close", params)?;
                    print(cli.json, &r, || {
                        format!(
                            "Closing {}: the Daybook is written within a minute or two (watch `katniss jobs list`).\n",
                            r["day"].as_str().unwrap_or("?")
                        )
                    });
                }
                DayCmd::List { limit } => {
                    let r = c.call("days_list", json!({"limit": limit}))?;
                    print(cli.json, &r, || {
                        let mut t = String::new();
                        for d in r["days"].as_array().into_iter().flatten() {
                            t.push_str(&format!(
                                "{}  {}\n",
                                d["day"].as_str().unwrap_or("?"),
                                d["state"].as_str().unwrap_or("?")
                            ));
                        }
                        if t.is_empty() {
                            t.push_str("No days recorded yet.\n");
                        }
                        t
                    });
                }
            }
        }
        Cmd::Standup { date } => {
            let mut c = client::Client::connect(&paths.socket())?;
            let r = c.call("days_list", json!({"limit": 60}))?;
            let days = r["days"].as_array().cloned().unwrap_or_default();
            let found = days.iter().find(|d| {
                d["standup"].is_string()
                    && date.as_deref().is_none_or(|x| d["day"].as_str() == Some(x))
            });
            match found {
                Some(d) => print(cli.json, d, || {
                    format!(
                        "{}\n{}\n",
                        d["day"].as_str().unwrap_or(""),
                        d["standup"].as_str().unwrap_or("")
                    )
                }),
                None => {
                    eprintln!("No standup yet: a day gets one when its Daybook is written (`katniss day close`).");
                    return Ok(ExitCode::FAILURE);
                }
            }
        }
        Cmd::Jobs { cmd } => {
            let mut c = client::Client::connect(&paths.socket())?;
            match cmd {
                JobsCmd::List { states, limit } => {
                    let r = c.call("jobs_list", json!({"states": states, "limit": limit}))?;
                    print(cli.json, &r, || jobs_text(&r["jobs"]));
                }
                JobsCmd::Retry { id } | JobsCmd::Cancel { id } => {
                    let op = if matches!(cmd, JobsCmd::Retry { .. }) {
                        "jobs_retry"
                    } else {
                        "jobs_cancel"
                    };
                    let r = c.call(op, json!({"job": id}))?;
                    print(cli.json, &r, || {
                        let was = r["was"].as_str().unwrap_or("?");
                        if r["changed"] == json!(true) {
                            format!("Job {id} ({was}): done.\n")
                        } else {
                            format!("Job {id} is {was}; nothing to do.\n")
                        }
                    });
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn toml_text(c: &Config) -> String {
    toml::to_string_pretty(c).unwrap_or_else(|e| format!("(can't print: {e})\n"))
}

fn ago(ts: &Value) -> String {
    let Some(ts) = ts.as_i64() else {
        return "never".into();
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let s = (now - ts).max(0);
    match s {
        0..=59 => format!("{s}s ago"),
        60..=3599 => format!("{}m ago", s / 60),
        3600..=86_399 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86_400),
    }
}

fn status_text(s: &Value) -> String {
    let d = &s["daemon"];
    let sys = &s["system"];
    let yn = |v: &Value, yes: &str, no: &str| match v.as_bool() {
        Some(true) => yes.to_string(),
        Some(false) => no.to_string(),
        None => "unknown".to_string(),
    };
    let power = match (sys["on_battery"].as_bool(), sys["battery_pct"].as_f64()) {
        (Some(true), Some(p)) => format!("battery {p:.0}%"),
        (Some(false), Some(p)) => format!("AC (battery {p:.0}%)"),
        (Some(b), None) => yn(&Value::Bool(b), "battery", "AC"),
        _ => "unknown".into(),
    };
    let queue: Vec<String> = s["queue"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|q| {
                    format!(
                        "{} {} {}",
                        q["lane"].as_str().unwrap_or("?"),
                        q["count"],
                        q["state"].as_str().unwrap_or("?")
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let flush = &sys["last_flush"];
    let flush = if flush.is_null() {
        "none yet".to_string()
    } else {
        format!(
            "{} ({} ms, {})",
            ago(&flush["at"]),
            flush["took_ms"],
            flush["reason"].as_str().unwrap_or("?")
        )
    };
    format!(
        "katnissd {} · pid {} · up {}s\n\
         Day        {} ({}, starts {} {})\n\
         Queue      {}\n\
         System     bus {} · {} · {} · {} · sleep inhibitor {}\n\
         Idle       {}\n\
         Last flush {}\n\
         Today      {}\n\
         Collectors\n{}\
         Meetings   {}\n",
        d["version"].as_str().unwrap_or("?"),
        d["pid"],
        d["uptime_s"],
        s["day"]["today"].as_str().unwrap_or("?"),
        s["day"]["state"].as_str().unwrap_or("?"),
        s["day"]["starts_at"].as_str().unwrap_or("?"),
        s["day"]["timezone"].as_str().unwrap_or("?"),
        if queue.is_empty() {
            "empty".into()
        } else {
            queue.join(", ")
        },
        sys["bus"].as_str().unwrap_or("?"),
        power,
        yn(&sys["online"], "online", "offline"),
        yn(&sys["locked"], "locked", "unlocked"),
        yn(&sys["inhibitor"], "held", "not held"),
        doctor::idle_summary(&s["idle"]).1,
        flush,
        events_today(&s["events_today"]),
        doctor::collector_lines(&s["collectors"]),
        s["meeting"]["why"].as_str().unwrap_or("?"),
    )
}

/// `3 commits · 1 push · 2 sessions`, or "nothing recorded yet".
fn events_today(events: &Value) -> String {
    let Some(map) = events.as_object().filter(|m| !m.is_empty()) else {
        return "nothing recorded yet".into();
    };
    map.iter()
        .map(|(k, n)| {
            let n = n.as_i64().unwrap_or(0);
            let label = k.replace('_', " ");
            let plural = match (n, label.ends_with("sh")) {
                (1, _) => "",
                (_, true) => "es",
                _ => "s",
            };
            format!("{n} {label}{plural}")
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn projects_text(projects: &Value) -> String {
    let Some(list) = projects.as_array().filter(|a| !a.is_empty()) else {
        return "No projects yet: katnissd finds them as collectors run.\n".into();
    };
    let mut out = format!(
        "{:>4}  {:<24} {:>7} {:>8} {:>4}  {:<10} {}\n",
        "id", "name", "commits", "sessions", "PRs", "last", "key"
    );
    let n = |v: &Value| v.as_i64().unwrap_or(0);
    for p in list {
        out.push_str(&format!(
            "{:>4}  {:<24} {:>7} {:>8} {:>4}  {:<10} {}{}\n",
            n(&p["id"]),
            p["name"]
                .as_str()
                .unwrap_or("?")
                .chars()
                .take(24)
                .collect::<String>(),
            n(&p["commits"]),
            n(&p["sessions"]),
            n(&p["prs"]),
            ago(&p["last_ts"]),
            p["key"].as_str().unwrap_or("?"),
            if p["excluded"] == json!(true) {
                "  [excluded]"
            } else {
                ""
            },
        ));
    }
    out
}

fn jobs_text(jobs: &Value) -> String {
    let Some(list) = jobs.as_array().filter(|a| !a.is_empty()) else {
        return "No jobs.\n".into();
    };
    let mut out = String::new();
    for j in list {
        out.push_str(&format!(
            "{:>6}  {:<9} {:<4} try {}  {}{}\n",
            j["id"],
            j["state"].as_str().unwrap_or("?"),
            j["lane"].as_str().unwrap_or("?"),
            j["attempts"],
            j["key"].as_str().unwrap_or("?"),
            j["error"]
                .as_str()
                .map(|e| format!("  ({e})"))
                .unwrap_or_default(),
        ));
    }
    out
}

/// `katniss ask`: the same answer Katniss's `?` shows, streamed to the terminal.
fn ask(cli: &Cli, paths: &Paths, question: &str) -> anyhow::Result<ExitCode> {
    use std::io::Write;
    let mut c = client::Client::connect(&paths.socket())?;
    let mut done: Option<serde_json::Value> = None;
    let mut failure: Option<String> = None;
    let mut out = std::io::stdout();
    c.call_events(
        "ask",
        serde_json::json!({"question": question}),
        std::time::Duration::from_secs(120),
        &mut |ev| match ev["event"].as_str() {
            Some("ask_delta") if !cli.json => {
                let _ = write!(out, "{}", ev["delta"].as_str().unwrap_or(""));
                let _ = out.flush();
                true
            }
            Some("ask_done") => {
                done = Some(ev.clone());
                false
            }
            Some("ask_waiting") => {
                failure = Some(format!(
                    "Claude isn't available now: {}",
                    ev["why"].as_str().unwrap_or("")
                ));
                false
            }
            Some("ask_error") => {
                failure = Some(ev["message"].as_str().unwrap_or("failed").to_string());
                false
            }
            _ => true,
        },
    )?;
    if let Some(m) = failure {
        anyhow::bail!("{m}");
    }
    let Some(d) = done else {
        anyhow::bail!("katnissd ended the answer early");
    };
    if cli.json {
        print(true, &d, String::new);
    } else {
        println!(
            "{}",
            panel_ext::sources_footer(
                d["citations"].as_array().map_or(&[][..], Vec::as_slice),
                d["mode"].as_str().unwrap_or("")
            )
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// Claude's `PreToolUse` hook for the person's other tools (D81): the tool and its input come in on stdin, the daemon
/// decides (a read at once, a change when the person has said yes), and the answer goes out as the hook's JSON. If the
/// daemon can't be asked, nothing is allowed.
fn outside_gate(paths: &katniss_core::paths::Paths) -> ExitCode {
    use std::io::Read;
    let mut text = String::new();
    let _ = std::io::stdin().read_to_string(&mut text);
    let hook: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let asked = client::Client::connect(&paths.socket()).and_then(|mut c| {
        c.call_slow(
            "outside_gate",
            json!({"tool": hook["tool_name"], "input": hook["tool_input"]}),
            std::time::Duration::from_secs(85),
        )
    });
    let (decision, reason) = match asked {
        Ok(v) => (
            v["decision"].as_str().unwrap_or("deny").to_string(),
            v["reason"].as_str().unwrap_or("").to_string(),
        ),
        Err(e) => ("deny".into(), format!("I couldn't ask the person: {e}")),
    };
    println!(
        "{}",
        json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": decision, "permissionDecisionReason": reason}})
    );
    ExitCode::SUCCESS
}
