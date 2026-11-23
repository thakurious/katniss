//! The LLM client: one call in, one validated JSON value out (PLAN §1.7, A3.1). It redacts the input,
//! asks the usage guard where the call may go (Claude on the subscription, the LiteLLM fallback, or
//! "wait for the window"), validates the answer against the schema (one retry), and records every
//! attempt in `llm_usage`.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use almanac_core::config::Llm;
use almanac_core::paths::Paths;
use almanac_core::redact::redact;
use rusqlite::{params, Connection};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::usage::{self, Class, Guard, Route, Utilization};
use crate::{claude, litellm, schema};

pub struct Client {
    pub cfg: Llm,
    pub paths: Paths,
    /// `claude` on `PATH`; tests point it at a fake.
    pub claude_bin: String,
    pub usage_url: String,
    pub opencode_json: PathBuf,
    pub timeout: Duration,
    pub guard: Guard,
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
pub struct Reply {
    pub value: Value,
    /// `claude` or `litellm`.
    pub provider: &'static str,
    pub model: String,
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
            timeout: Duration::from_secs(300),
            guard: Guard::default(),
        }
    }

    pub fn config_dir(&self) -> PathBuf {
        self.paths.expand(&self.cfg.claude_config_dir)
    }

    fn model(&self, class: Class) -> &str {
        match class {
            Class::Bulk => &self.cfg.models.bulk,
            Class::Synth | Class::Interactive => &self.cfg.models.synth,
        }
    }

    pub fn utilization(&self, now: i64) -> Option<Utilization> {
        self.guard.current(now, || {
            usage::fetch_endpoint(&self.usage_url, &self.config_dir(), now)
        })
    }

    fn fallback(&self) -> Result<litellm::Endpoint, String> {
        if !self.cfg.fallback.enabled {
            return Err("the fallback is disabled in the config".into());
        }
        litellm::resolve(
            &self.opencode_json,
            &self.cfg.fallback.opencode_provider,
            &self.paths,
        )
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
        let mut validation_failures = 0;
        loop {
            let fallback = self.fallback();
            let u = self.utilization(now);
            let route = usage::route(
                call.class,
                u.as_ref(),
                &self.cfg,
                fallback.is_ok(),
                call.age_secs,
                rate_limited,
                now,
            );
            let (provider, model, value) = match route {
                Route::Wait(until) => {
                    return Err(Error::Wait {
                        until,
                        why: wait_reason(u.as_ref(), rate_limited, &fallback),
                    })
                }
                Route::Claude => {
                    let model = self.model(call.class).to_string();
                    match self.run_claude(call, &input, &model, stop, now) {
                        Ok(done) => {
                            if let Some(u) = done.utilization {
                                self.guard.observe(u);
                            }
                            self.record(
                                conn,
                                call.purpose,
                                &model,
                                "claude",
                                &done_stats(&done),
                                done.utilization.as_ref().or(u.as_ref()),
                                true,
                                now,
                            );
                            ("claude", model, done.value)
                        }
                        Err(claude::Error::Interrupted) => return Err(Error::Interrupted),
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
                                u.as_ref(),
                                false,
                                now,
                            );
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
                        Err(claude::Error::Failed(e)) => {
                            self.record(
                                conn,
                                call.purpose,
                                &model,
                                "claude",
                                &Stats::default(),
                                u.as_ref(),
                                false,
                                now,
                            );
                            return Err(Error::Failed(e));
                        }
                    }
                }
                Route::Fallback => {
                    let ep = fallback.map_err(Error::Failed)?;
                    let model = self.cfg.fallback.model.clone();
                    let r =
                        litellm::call(&ep, &model, call.system, &input, call.schema, self.timeout);
                    match r {
                        Ok(r) => {
                            let stats = Stats {
                                input: r.input_tokens,
                                output: r.output_tokens,
                                ms: r.duration_ms,
                            };
                            self.record(
                                conn,
                                call.purpose,
                                &model,
                                "litellm",
                                &stats,
                                u.as_ref(),
                                true,
                                now,
                            );
                            ("litellm", model, r.value)
                        }
                        Err(e) => {
                            self.record(
                                conn,
                                call.purpose,
                                &model,
                                "litellm",
                                &Stats::default(),
                                u.as_ref(),
                                false,
                                now,
                            );
                            return Err(Error::Failed(e));
                        }
                    }
                }
            };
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

    /// A free-text answer (Ask): `on_delta` gets each piece as Claude writes it. On the LiteLLM fallback
    /// the whole text arrives at once. Interactive class: it never waits for a bulk threshold.
    pub fn stream_text(
        &self,
        conn: &Connection,
        call: &TextCall<'_>,
        on_delta: &mut dyn FnMut(&str),
        stop: &AtomicBool,
        now: i64,
    ) -> Result<TextReply, Error> {
        let input = redact(call.input).text;
        let fallback = self.fallback();
        let u = self.utilization(now);
        let route = usage::route(
            Class::Interactive,
            u.as_ref(),
            &self.cfg,
            fallback.is_ok(),
            0,
            false,
            now,
        );
        let use_fallback = match route {
            Route::Wait(until) => {
                return Err(Error::Wait {
                    until,
                    why: wait_reason(u.as_ref(), false, &fallback),
                })
            }
            Route::Claude => false,
            Route::Fallback => true,
        };
        if !use_fallback {
            let model = self.model(Class::Interactive).to_string();
            let system_file = self.system_file(call.system).map_err(Error::Failed)?;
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
                    input: &input,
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
                        done.utilization.as_ref().or(u.as_ref()),
                        true,
                        now,
                    );
                    return Ok(TextReply {
                        text: done.text,
                        provider: "claude",
                        model,
                    });
                }
                Err(claude::Error::Interrupted) => return Err(Error::Interrupted),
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
                        u.as_ref(),
                        false,
                        now,
                    );
                    if fallback.is_err() {
                        return Err(Error::Wait {
                            until: resets_at.filter(|&t| t > now).unwrap_or(now + 1800),
                            why: format!("Claude is rate limited: {detail}"),
                        });
                    }
                }
                Err(claude::Error::Failed(e)) => {
                    self.record(
                        conn,
                        call.purpose,
                        &model,
                        "claude",
                        &Stats::default(),
                        u.as_ref(),
                        false,
                        now,
                    );
                    return Err(Error::Failed(e));
                }
            }
        }
        let ep = fallback.map_err(Error::Failed)?;
        let model = self.cfg.fallback.model.clone();
        let schema = serde_json::json!({
            "type": "object",
            "properties": {"answer": {"type": "string"}},
            "required": ["answer"]
        });
        match litellm::call(&ep, &model, call.system, &input, &schema, self.timeout) {
            Ok(r) => {
                let stats = Stats {
                    input: r.input_tokens,
                    output: r.output_tokens,
                    ms: r.duration_ms,
                };
                self.record(
                    conn,
                    call.purpose,
                    &model,
                    "litellm",
                    &stats,
                    u.as_ref(),
                    true,
                    now,
                );
                let text = r.value["answer"].as_str().unwrap_or("").to_string();
                on_delta(&text);
                Ok(TextReply {
                    text,
                    provider: "litellm",
                    model,
                })
            }
            Err(e) => {
                self.record(
                    conn,
                    call.purpose,
                    &model,
                    "litellm",
                    &Stats::default(),
                    u.as_ref(),
                    false,
                    now,
                );
                Err(Error::Failed(e))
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
    fallback: &Result<litellm::Endpoint, String>,
) -> String {
    let level = u
        .and_then(Utilization::max)
        .map_or("unknown".to_string(), |l| format!("{:.0} %", l * 100.0));
    let why = if rate_limited {
        "Claude refused the call".to_string()
    } else {
        format!("Claude usage is {level}")
    };
    match fallback {
        Ok(_) => format!("{why}; waiting for the window to reset"),
        Err(e) => format!("{why}, and the fallback is unavailable ({e})"),
    }
}
