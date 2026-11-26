//! The LLM client: one call in, one validated JSON value out (PLAN §1.7, A3.1). It redacts the input,
//! asks the usage guard where the call may go (Claude on the subscription, the LiteLLM fallback, or
//! "wait for the window"), validates the answer against the schema (one retry), and records every
//! attempt in `llm_usage`.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use almanac_core::config::Llm;
use almanac_core::paths::Paths;
use almanac_core::redact::redact;
use rusqlite::{params, Connection};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::usage::{self, Class, Guard, Route, Utilization};
use crate::{claude, litellm, opencode, schema};

pub struct Client {
    pub cfg: Llm,
    pub paths: Paths,
    /// `claude` on `PATH`; tests point it at a fake.
    pub claude_bin: String,
    pub usage_url: String,
    pub opencode_json: PathBuf,
    /// `opencode` on `PATH`; tests point it at a fake.
    pub opencode_bin: String,
    pub timeout: Duration,
    /// Shared by every copy made with [`Client::with_cfg`]: one reading of the subscription for the process.
    pub guard: Arc<Guard>,
}

pub struct Call<'a> {
    /// What the call is for (`summarize-sessions`, …): the `llm_usage.purpose`.
    pub purpose: &'a str,
    pub class: Class,
    pub system: &'a str,
    pub input: &'a str,
    pub schema: &'a Value,
    /// `low` or `medium` (§1.7 routing table).
    pub effort: &'a str,
    /// How long the work has been waiting; bulk work older than 12 h may use the fallback.
    pub age_secs: i64,
}

pub struct TextCall<'a> {
    pub purpose: &'a str,
    pub system: &'a str,
    pub input: &'a str,
    pub effort: &'a str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextReply {
    pub text: String,
    pub provider: &'static str,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TestReply {
    pub provider: &'static str,
    pub model: String,
    pub ms: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub value: Value,
    /// `claude`, `litellm` (the opencode agent through its endpoint) or `opencode` (through `opencode run`).
    pub provider: &'static str,
    pub model: String,
}

/// The agents Almanac can ask (`llm.primary`, `llm.backup`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Opencode,
}

impl Agent {
    pub fn of(kind: &str) -> Self {
        if kind == "opencode" {
            Agent::Opencode
        } else {
            Agent::Claude
        }
    }

    pub fn kind(self) -> &'static str {
        match self {
            Agent::Claude => "claude-code",
            Agent::Opencode => "opencode",
        }
    }
}

enum OpencodeTarget {
    /// An OpenAI-compatible endpoint, called with `reqwest`.
    Direct(litellm::Endpoint),
    /// `provider/model` for `opencode run --standalone`.
    Cli(String),
}

enum Step {
    Wait(i64),
    Run(Agent),
}

/// What one agent did with a call (the attempt is already recorded in `llm_usage`).
enum Attempt {
    Done {
        provider: &'static str,
        model: String,
        value: Value,
    },
    Interrupted,
    RateLimited {
        resets_at: Option<i64>,
        detail: String,
    },
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Not now: run the job again at this time (epoch seconds).
    Wait {
        until: i64,
        why: String,
    },
    /// The machine is going to sleep; the job goes back to the queue unharmed.
    Interrupted,
    Failed(String),
}

impl Client {
    pub fn new(cfg: &Llm, paths: &Paths) -> Self {
        Self {
            cfg: cfg.clone(),
            paths: paths.clone(),
            claude_bin: "claude".into(),
            usage_url: usage::USAGE_URL.into(),
            opencode_json: paths.home.join(".config/opencode/opencode.json"),
            opencode_bin: "opencode".into(),
            timeout: Duration::from_secs(300),
            guard: Arc::new(Guard::default()),
        }
    }

    /// The same client with other agent settings (Settings changed them): everything else, including the
    /// usage reading, is kept.
    pub fn with_cfg(&self, cfg: &Llm) -> Self {
        Self {
            cfg: cfg.clone(),
            paths: self.paths.clone(),
            claude_bin: self.claude_bin.clone(),
            usage_url: self.usage_url.clone(),
            opencode_json: self.opencode_json.clone(),
            opencode_bin: self.opencode_bin.clone(),
            timeout: self.timeout,
            guard: self.guard.clone(),
        }
    }

    pub fn config_dir(&self) -> PathBuf {
        self.paths.expand(&self.cfg.claude_config_dir)
    }

    fn model(&self, class: Class) -> &str {
        match class {
            Class::Bulk => &self.cfg.models.bulk,
            Class::Synth | Class::Interactive => &self.cfg.models.synth,
            Class::Act => &self.cfg.models.act,
        }
    }

    pub fn utilization(&self, now: i64) -> Option<Utilization> {
        self.guard.current(now, || {
            usage::fetch_endpoint(&self.usage_url, &self.config_dir(), now)
        })
    }

    /// Which agent a kind name stands for (the config is validated, so anything else is `claude-code`).
    fn primary_agent(&self) -> Agent {
        Agent::of(&self.cfg.primary)
    }

    /// The agent behind the primary, or why there is none.
    fn backup_agent(&self) -> Result<Agent, String> {
        match self.cfg.backup.as_str() {
            "none" => Err("no backup agent is set".into()),
            "opencode" => self.opencode_target().map(|_| Agent::Opencode),
            _ => Ok(Agent::Claude),
        }
    }

    /// How the opencode agent is reached: an OpenAI-compatible provider is called directly (its key is read
    /// from opencode's config now, never copied); any other provider through `opencode run --standalone`.
    fn opencode_target(&self) -> Result<OpencodeTarget, String> {
        if !self.cfg.fallback.enabled {
            return Err("the opencode agent is disabled in the config".into());
        }
        let provider = &self.cfg.fallback.opencode_provider;
        match litellm::resolve(&self.opencode_json, provider, &self.paths) {
            Ok(ep) => Ok(OpencodeTarget::Direct(ep)),
            Err(e) if litellm::provider_exists(&self.opencode_json, provider) => {
                // A provider without an endpoint of its own (Bedrock, …): opencode itself talks to it.
                let _ = e;
                Ok(OpencodeTarget::Cli(format!(
                    "{provider}/{}",
                    self.cfg.fallback.model
                )))
            }
            Err(e) => Err(e),
        }
    }

    /// How an agent would be reached right now, in words for Settings, or why it can't be.
    pub fn describe(&self, agent: Agent) -> Result<String, String> {
        match agent {
            Agent::Claude => {
                let dir = self.config_dir();
                if dir.join(".credentials.json").is_file() {
                    Ok(format!(
                        "`claude -p`, models {} / {}, account {}",
                        self.cfg.models.bulk,
                        self.cfg.models.synth,
                        dir.display()
                    ))
                } else {
                    Err(format!("no Claude login in {}", dir.display()))
                }
            }
            Agent::Opencode => self.opencode_target().map(|t| match t {
                OpencodeTarget::Direct(ep) => format!(
                    "{}/{} through its endpoint {}",
                    self.cfg.fallback.opencode_provider, self.cfg.fallback.model, ep.base_url
                ),
                OpencodeTarget::Cli(pm) => format!("{pm} through `opencode run`"),
            }),
        }
    }

    /// One tiny call to one agent, bypassing the routing, so Settings can say which agent answered and how
    /// long it took. It is recorded like any call (`settings-test`) and costs one model call.
    pub fn test(
        &self,
        conn: &Connection,
        agent: Agent,
        stop: &AtomicBool,
        now: i64,
    ) -> Result<TestReply, Error> {
        let schema = serde_json::json!({
            "type": "object",
            "properties": {"ok": {"type": "boolean"}},
            "required": ["ok"],
            "additionalProperties": false
        });
        let system =
            "You check that a connection works. Answer with the JSON object {\"ok\": true}.";
        let input = "ping";
        let started = std::time::Instant::now();
        let u = self.utilization(now);
        let attempt = match agent {
            Agent::Claude => {
                let call = Call {
                    purpose: "settings-test",
                    class: Class::Bulk,
                    system,
                    input,
                    schema: &schema,
                    effort: "low",
                    age_secs: 0,
                };
                let model = self.model(Class::Bulk).to_string();
                self.attempt_claude(conn, &call, input, &model, u.as_ref(), stop, now)
            }
            Agent::Opencode => self.attempt_opencode(
                conn,
                "settings-test",
                system,
                input,
                &schema,
                u.as_ref(),
                stop,
                now,
            ),
        };
        match attempt {
            Attempt::Done {
                provider,
                model,
                value,
            } if value["ok"] == true => Ok(TestReply {
                provider,
                model,
                ms: started.elapsed().as_millis() as i64,
            }),
            Attempt::Done { value, .. } => Err(Error::Failed(format!(
                "the agent answered, but not as asked: {value}"
            ))),
            Attempt::Interrupted => Err(Error::Interrupted),
            Attempt::RateLimited { detail, .. } => {
                Err(Error::Failed(format!("rate limited: {detail}")))
            }
            Attempt::Failed(e) => Err(Error::Failed(e)),
        }
    }

    /// Who runs the call now. `primary_down`: the primary failed outright in this call.
    #[allow(clippy::too_many_arguments)]
    fn step(
        &self,
        class: Class,
        u: Option<&Utilization>,
        backup: &Result<Agent, String>,
        age_secs: i64,
        rate_limited: bool,
        primary_down: bool,
        now: i64,
    ) -> Step {
        let backup_ok = backup.is_ok();
        match (self.primary_agent(), primary_down) {
            (Agent::Claude, false) => {
                match usage::route(class, u, &self.cfg, backup_ok, age_secs, rate_limited, now) {
                    Route::Claude => Step::Run(Agent::Claude),
                    Route::Fallback => Step::Run(backup.clone().unwrap_or(Agent::Opencode)),
                    Route::Wait(until) => Step::Wait(until),
                }
            }
            (Agent::Claude, true) => Step::Run(backup.clone().unwrap_or(Agent::Opencode)),
            (Agent::Opencode, false) => Step::Run(Agent::Opencode),
            // The backup is Claude: its usage guard applies.
            (Agent::Opencode, true) => {
                match usage::route(class, u, &self.cfg, false, age_secs, rate_limited, now) {
                    Route::Wait(until) => Step::Wait(until),
                    _ => Step::Run(Agent::Claude),
                }
            }
        }
    }

    /// The system prompt as a file (`claude --system-prompt-file`), named by its hash so a repeated
    /// call rewrites nothing.
    fn system_file(&self, system: &str) -> Result<PathBuf, String> {
        let dir = self.paths.llm_runs_dir();
        almanac_core::paths::ensure_private_dir(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let hash = Sha256::digest(system.as_bytes());
        let name: String = hash.iter().take(6).map(|b| format!("{b:02x}")).collect();
        let file = dir.join(format!("prompt-{name}.md"));
        if std::fs::read_to_string(&file).ok().as_deref() != Some(system) {
            std::fs::write(&file, system).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        Ok(file)
    }

    pub fn call(
        &self,
        conn: &Connection,
        call: &Call<'_>,
        stop: &AtomicBool,
        now: i64,
    ) -> Result<Reply, Error> {
        // §1.6: nothing leaves the machine unredacted, whatever the caller did before.
        let input = redact(call.input).text;
        let mut rate_limited = false;
        let mut primary_down = false;
        let mut validation_failures = 0;
        loop {
            let backup = self.backup_agent();
            let u = self.utilization(now);
            let agent = match self.step(
                call.class,
                u.as_ref(),
                &backup,
                call.age_secs,
                rate_limited,
                primary_down,
                now,
            ) {
                Step::Wait(until) => {
                    return Err(Error::Wait {
                        until,
                        why: wait_reason(u.as_ref(), rate_limited, &backup),
                    })
                }
                Step::Run(a) => a,
            };
            let attempt = match agent {
                Agent::Claude => {
                    let model = self.model(call.class).to_string();
                    self.attempt_claude(conn, call, &input, &model, u.as_ref(), stop, now)
                }
                Agent::Opencode => self.attempt_opencode(
                    conn,
                    call.purpose,
                    call.system,
                    &input,
                    call.schema,
                    u.as_ref(),
                    stop,
                    now,
                ),
            };
            let (provider, model, mut value) = match attempt {
                Attempt::Done {
                    provider,
                    model,
                    value,
                } => (provider, model, value),
                Attempt::Interrupted => return Err(Error::Interrupted),
                Attempt::RateLimited { resets_at, detail } => {
                    if rate_limited {
                        // Refused twice in one call: don't spin.
                        return Err(Error::Wait {
                            until: resets_at.filter(|&t| t > now).unwrap_or(now + 1800),
                            why: format!("Claude is rate limited: {detail}"),
                        });
                    }
                    rate_limited = true;
                    continue;
                }
                Attempt::Failed(e) => {
                    // The primary failing outright hands the call to the backup, once (A12.1).
                    if agent == self.primary_agent() && !primary_down && backup.is_ok() {
                        primary_down = true;
                        continue;
                    }
                    return Err(Error::Failed(e));
                }
            };
            // A key left out where the schema allows null means null: the backup agent drops such keys.
            schema::fill_nulls(call.schema, &mut value);
            match schema::validate(call.schema, &value) {
                Ok(()) => {
                    return Ok(Reply {
                        value,
                        provider,
                        model,
                    })
                }
                Err(e) => {
                    validation_failures += 1;
                    if validation_failures >= 2 {
                        return Err(Error::Failed(format!(
                            "the answer doesn't match the schema: {e}"
                        )));
                    }
                }
            }
        }
    }

    /// A free-text answer (Ask): `on_delta` gets each piece as Claude writes it. From the opencode agent the
    /// whole text arrives at once. Interactive class: it never waits for a bulk threshold.
    pub fn stream_text(
        &self,
        conn: &Connection,
        call: &TextCall<'_>,
        on_delta: &mut dyn FnMut(&str),
        stop: &AtomicBool,
        now: i64,
    ) -> Result<TextReply, Error> {
        let input = redact(call.input).text;
        let answer_schema = serde_json::json!({
            "type": "object",
            "properties": {"answer": {"type": "string"}},
            "required": ["answer"]
        });
        let mut rate_limited = false;
        let mut primary_down = false;
        loop {
            let backup = self.backup_agent();
            let u = self.utilization(now);
            let agent = match self.step(
                Class::Interactive,
                u.as_ref(),
                &backup,
                0,
                rate_limited,
                primary_down,
                now,
            ) {
                Step::Wait(until) => {
                    return Err(Error::Wait {
                        until,
                        why: wait_reason(u.as_ref(), rate_limited, &backup),
                    })
                }
                Step::Run(a) => a,
            };
            let failed = match agent {
                Agent::Claude => {
                    match self.stream_claude(conn, call, &input, u.as_ref(), on_delta, stop, now) {
                        Ok(r) => return Ok(r),
                        Err(Attempt::Interrupted) => return Err(Error::Interrupted),
                        Err(Attempt::RateLimited { resets_at, detail }) => {
                            if backup.is_err() || rate_limited {
                                return Err(Error::Wait {
                                    until: resets_at.filter(|&t| t > now).unwrap_or(now + 1800),
                                    why: format!("Claude is rate limited: {detail}"),
                                });
                            }
                            rate_limited = true;
                            continue;
                        }
                        Err(Attempt::Failed(e)) => e,
                        Err(Attempt::Done { .. }) => unreachable!("an error is never `Done`"),
                    }
                }
                Agent::Opencode => match self.attempt_opencode(
                    conn,
                    call.purpose,
                    call.system,
                    &input,
                    &answer_schema,
                    u.as_ref(),
                    stop,
                    now,
                ) {
                    Attempt::Done {
                        provider,
                        model,
                        value,
                    } => {
                        let text = value["answer"].as_str().unwrap_or("").to_string();
                        on_delta(&text);
                        return Ok(TextReply {
                            text,
                            provider,
                            model,
                        });
                    }
                    Attempt::Interrupted => return Err(Error::Interrupted),
                    Attempt::RateLimited { .. } => unreachable!("opencode has no usage guard"),
                    Attempt::Failed(e) => e,
                },
            };
            if agent == self.primary_agent() && !primary_down && backup.is_ok() {
                primary_down = true;
                continue;
            }
            return Err(Error::Failed(failed));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn attempt_claude(
        &self,
        conn: &Connection,
        call: &Call<'_>,
        input: &str,
        model: &str,
        u: Option<&Utilization>,
        stop: &AtomicBool,
        now: i64,
    ) -> Attempt {
        match self.run_claude(call, input, model, stop, now) {
            Ok(done) => {
                if let Some(u) = done.utilization {
                    self.guard.observe(u);
                }
                self.record(
                    conn,
                    call.purpose,
                    model,
                    "claude",
                    &done_stats(&done),
                    done.utilization.as_ref().or(u),
                    true,
                    now,
                );
                Attempt::Done {
                    provider: "claude",
                    model: model.to_string(),
                    value: done.value,
                }
            }
            Err(claude::Error::Interrupted) => Attempt::Interrupted,
            Err(claude::Error::RateLimited {
                resets_at,
                detail,
                utilization,
            }) => {
                if let Some(u) = utilization {
                    self.guard.observe(u);
                }
                self.record(
                    conn,
                    call.purpose,
                    model,
                    "claude",
                    &Stats::default(),
                    u,
                    false,
                    now,
                );
                Attempt::RateLimited { resets_at, detail }
            }
            Err(claude::Error::Failed(e)) => {
                self.record(
                    conn,
                    call.purpose,
                    model,
                    "claude",
                    &Stats::default(),
                    u,
                    false,
                    now,
                );
                Attempt::Failed(e)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn stream_claude(
        &self,
        conn: &Connection,
        call: &TextCall<'_>,
        input: &str,
        u: Option<&Utilization>,
        on_delta: &mut dyn FnMut(&str),
        stop: &AtomicBool,
        now: i64,
    ) -> Result<TextReply, Attempt> {
        let model = self.model(Class::Interactive).to_string();
        let system_file = self.system_file(call.system).map_err(Attempt::Failed)?;
        let config_dir = self.config_dir();
        let cwd = self.paths.llm_runs_dir();
        let run = claude::run_text(
            &claude::TextRun {
                bin: &self.claude_bin,
                config_dir: &config_dir,
                cwd: &cwd,
                model: &model,
                effort: call.effort,
                system_file: &system_file,
                input,
                timeout: self.timeout,
                stop: Some(stop),
            },
            on_delta,
            || now,
        );
        match run {
            Ok(done) => {
                if let Some(u) = done.utilization {
                    self.guard.observe(u);
                }
                let stats = Stats {
                    input: done.input_tokens,
                    output: done.output_tokens,
                    ms: done.duration_ms,
                };
                self.record(
                    conn,
                    call.purpose,
                    &model,
                    "claude",
                    &stats,
                    done.utilization.as_ref().or(u),
                    true,
                    now,
                );
                Ok(TextReply {
                    text: done.text,
                    provider: "claude",
                    model,
                })
            }
            Err(claude::Error::Interrupted) => Err(Attempt::Interrupted),
            Err(claude::Error::RateLimited {
                resets_at,
                detail,
                utilization,
            }) => {
                if let Some(u) = utilization {
                    self.guard.observe(u);
                }
                self.record(
                    conn,
                    call.purpose,
                    &model,
                    "claude",
                    &Stats::default(),
                    u,
                    false,
                    now,
                );
                Err(Attempt::RateLimited { resets_at, detail })
            }
            Err(claude::Error::Failed(e)) => {
                self.record(
                    conn,
                    call.purpose,
                    &model,
                    "claude",
                    &Stats::default(),
                    u,
                    false,
                    now,
                );
                Err(Attempt::Failed(e))
            }
        }
    }

    /// One call to the opencode agent. `llm_usage.provider` says how it was reached: `litellm` for a direct
    /// OpenAI-compatible call (as before this phase), `opencode` for `opencode run`.
    #[allow(clippy::too_many_arguments)]
    fn attempt_opencode(
        &self,
        conn: &Connection,
        purpose: &str,
        system: &str,
        input: &str,
        schema: &Value,
        u: Option<&Utilization>,
        stop: &AtomicBool,
        now: i64,
    ) -> Attempt {
        let target = match self.opencode_target() {
            Ok(t) => t,
            Err(e) => return Attempt::Failed(e),
        };
        let model = self.cfg.fallback.model.clone();
        let (provider, result) = match &target {
            OpencodeTarget::Direct(ep) => (
                "litellm",
                litellm::call(ep, &model, system, input, schema, self.timeout),
            ),
            OpencodeTarget::Cli(provider_model) => {
                let dir = self.paths.llm_runs_dir();
                if let Err(e) = almanac_core::paths::ensure_private_dir(&dir) {
                    return Attempt::Failed(format!("{}: {e}", dir.display()));
                }
                match opencode::run(&opencode::Run {
                    bin: &self.opencode_bin,
                    dir: &dir,
                    model: provider_model,
                    system,
                    input,
                    schema,
                    timeout: self.timeout,
                    stop: Some(stop),
                }) {
                    Ok(r) => ("opencode", Ok(r)),
                    Err(opencode::Error::Interrupted) => return Attempt::Interrupted,
                    Err(opencode::Error::Failed(e)) => ("opencode", Err(e)),
                }
            }
        };
        match result {
            Ok(r) => {
                let stats = Stats {
                    input: r.input_tokens,
                    output: r.output_tokens,
                    ms: r.duration_ms,
                };
                self.record(conn, purpose, &model, provider, &stats, u, true, now);
                Attempt::Done {
                    provider,
                    model,
                    value: r.value,
                }
            }
            Err(e) => {
                self.record(
                    conn,
                    purpose,
                    &model,
                    provider,
                    &Stats::default(),
                    u,
                    false,
                    now,
                );
                Attempt::Failed(e)
            }
        }
    }

    fn run_claude(
        &self,
        call: &Call<'_>,
        input: &str,
        model: &str,
        stop: &AtomicBool,
        now: i64,
    ) -> Result<claude::Done, claude::Error> {
        let system_file = self
            .system_file(call.system)
            .map_err(claude::Error::Failed)?;
        let config_dir = self.config_dir();
        let cwd = self.paths.llm_runs_dir();
        claude::run(
            &claude::Run {
                bin: &self.claude_bin,
                config_dir: &config_dir,
                cwd: &cwd,
                model,
                effort: call.effort,
                system_file: &system_file,
                schema: call.schema,
                input,
                timeout: self.timeout,
                stop: Some(stop),
            },
            || now,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn record(
        &self,
        conn: &Connection,
        purpose: &str,
        model: &str,
        provider: &str,
        s: &Stats,
        u: Option<&Utilization>,
        ok: bool,
        now: i64,
    ) {
        let r = conn.execute(
            "INSERT INTO llm_usage(ts, purpose, model, input, output, provider, duration_ms, utilization, ok)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![now, purpose, model, s.input, s.output, provider, s.ms, u.and_then(Utilization::max), ok],
        );
        if let Err(e) = r {
            eprintln!("almanac-llm: recording usage failed: {e}");
        }
    }
}

#[derive(Default)]
struct Stats {
    input: i64,
    output: i64,
    ms: i64,
}

fn done_stats(d: &claude::Done) -> Stats {
    Stats {
        input: d.input_tokens,
        output: d.output_tokens,
        ms: d.duration_ms,
    }
}

fn wait_reason(
    u: Option<&Utilization>,
    rate_limited: bool,
    backup: &Result<Agent, String>,
) -> String {
    let level = u
        .and_then(Utilization::max)
        .map_or("unknown".to_string(), |l| format!("{:.0} %", l * 100.0));
    let why = if rate_limited {
        "Claude refused the call".to_string()
    } else {
        format!("Claude usage is {level}")
    };
    match backup {
        Ok(_) => format!("{why}; waiting for the window to reset"),
        Err(e) => format!("{why}, and the backup agent is unavailable ({e})"),
    }
}
