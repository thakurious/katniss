//! Her model process (PLAN A17.3): one long-lived `claude -p` per conversation, started when the person starts talking
//! (`assistant_begin`) or at the first turn, fed one user message per turn and read line by line. It runs in the
//! account's `CLAUDE_CONFIG_DIR` (the assistant's own, `assistant.claude_config_dir`), with cwd `llm-runs/` (the
//! collector ignores it), no API key in its environment, and an MCP config that holds only her own server for this
//! conversation. It exits when told to or after `assistant.idle_secs` without a turn (the engine's reaper).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use katniss_llm::assistant as model;

pub struct Spec {
    pub claude_bin: String,
    pub config_dir: PathBuf,
    /// `llm-runs/`.
    pub cwd: PathBuf,
    pub model: String,
    pub effort: String,
    /// A private directory for this conversation's system prompt and MCP config.
    pub dir: PathBuf,
    pub katniss_bin: PathBuf,
    pub conversation: i64,
    pub dry_run: bool,
    /// Her styled sentences can be spoken ([sarcastic], [happy], …): her prompt says so.
    pub styles: bool,
    /// Her voice plays sounds ([sigh], [chuckle], …, D63): her prompt says so.
    pub sounds: bool,
}

pub struct Brain {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    stderr: Arc<Mutex<Vec<String>>>,
}

/// The `katniss` binary her MCP server runs as: `KATNISS_BIN`, else the one installed beside `katnissd`.
pub fn katniss_bin() -> PathBuf {
    if let Some(p) = std::env::var_os("KATNISS_BIN") {
        return PathBuf::from(p);
    }
    std::env::current_exe()
        .ok()
        .map(|e| e.with_file_name("katniss"))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("katniss"))
}

pub(crate) fn write_private(path: &Path, text: &str) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("can't write {}: {e}", path.display()))?;
    f.write_all(text.as_bytes())
        .map_err(|e| format!("can't write {}: {e}", path.display()))
}

impl Brain {
    pub fn start(s: &Spec) -> Result<Self, String> {
        katniss_core::paths::ensure_private_dir(&s.dir).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&s.cwd).map_err(|e| e.to_string())?;
        let system_file = s.dir.join("system.md");
        let mcp_file = s.dir.join("mcp.json");
        let mut system = model::SYSTEM.to_string();
        system.push_str(&model::samples(super::ack::roll()));
        if s.dry_run {
            system.push_str(model::TRY_OUT);
        }
        if s.styles {
            system.push_str(model::STYLES);
        }
        if s.sounds {
            system.push_str(model::SOUNDS);
        }
        write_private(&system_file, &system)?;
        write_private(
            &mcp_file,
            &model::mcp_config(&s.katniss_bin, s.conversation, s.dry_run).to_string(),
        )?;
        let args = model::args(&model::Brain {
            model: &s.model,
            effort: &s.effort,
            system_file: &system_file,
            mcp_config: &mcp_file,
        });
        Self::spawn(&s.claude_bin, &s.config_dir, &s.cwd, &args)
    }

    /// Starts `claude` with these arguments in the assistant's account, without an API key, in `cwd`.
    pub fn spawn(
        claude_bin: &str,
        config_dir: &Path,
        cwd: &Path,
        args: &[String],
    ) -> Result<Self, String> {
        std::fs::create_dir_all(cwd).map_err(|e| e.to_string())?;
        let mut child = Command::new(claude_bin)
            .args(args)
            .current_dir(cwd)
            .env("CLAUDE_CONFIG_DIR", config_dir)
            // Tool search on, so the tools her server defers stay deferred (D68).
            .envs(model::ENV)
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("ANTHROPIC_AUTH_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("can't start `{claude_bin}`: {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let stderr_pipe = child.stderr.take().ok_or("no stderr")?;
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let keep = stderr.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr_pipe).lines().map_while(Result::ok) {
                let mut k = keep.lock().unwrap_or_else(|e| e.into_inner());
                k.push(line);
                let n = k.len();
                if n > 20 {
                    k.drain(..n - 20);
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            lines,
            stderr,
        })
    }

    /// Sends one user message.
    pub fn send(&mut self, text: &str) -> Result<(), String> {
        writeln!(self.stdin, "{}", model::user_message(text))
            .and_then(|_| self.stdin.flush())
            .map_err(|_| self.why_gone())
    }

    /// Sends one user message with parts (what the person attached, A24).
    pub fn send_parts(&mut self, text: &str, parts: &[serde_json::Value]) -> Result<(), String> {
        writeln!(self.stdin, "{}", model::user_message_parts(text, parts))
            .and_then(|_| self.stdin.flush())
            .map_err(|_| self.why_gone())
    }

    /// Sends one raw line (a control request: the interrupt, A22.8).
    pub fn send_line(&mut self, line: &str) -> Result<(), String> {
        writeln!(self.stdin, "{line}")
            .and_then(|_| self.stdin.flush())
            .map_err(|_| self.why_gone())
    }

    /// The next line within `timeout`: `Ok(None)` on a timeout, `Err` when the process ended.
    pub fn next(&self, timeout: Duration) -> Result<Option<String>, String> {
        match self.lines.recv_timeout(timeout) {
            Ok(l) => Ok(Some(l)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(self.why_gone()),
        }
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn why_gone(&self) -> String {
        let tail = self
            .stderr
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .rev()
            .take(3)
            .rev()
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        if tail.trim().is_empty() {
            "my thinking process stopped".into()
        } else {
            format!("my thinking process stopped: {}", tail.trim())
        }
    }

    /// Kills the process now (it stopped answering); the next turn starts a new one.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Ends the process: stdin closes (it exits by itself, A17.0: 0.62 s), then it is killed if it lingers.
    pub fn stop(self) {
        let Brain {
            mut child, stdin, ..
        } = self;
        drop(stdin);
        std::thread::spawn(move || {
            let end = Instant::now() + Duration::from_secs(3);
            while Instant::now() < end {
                if !matches!(child.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}
