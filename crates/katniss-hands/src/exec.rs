//! Running things on the machine, behind a trait so every action is tested with a fake.

use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::{Error, Result};

#[derive(Debug, Clone, Default)]
pub struct Run {
    pub argv: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub timeout: Option<Duration>,
    /// Starts it and returns at once (a program that stays open).
    pub detach: bool,
    /// Standard input.
    pub stdin: Option<Vec<u8>>,
    /// Throws the output away instead of capturing it, and waits only for the program itself. For one that leaves a
    /// server behind holding its output open (`wl-copy` stays alive to serve the clipboard): capturing it would block until
    /// that server exits.
    pub null_output: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Out {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub bytes_out: usize,
}

impl Out {
    pub fn ok(&self) -> bool {
        self.code == Some(0) && !self.timed_out
    }
}

pub trait Exec: Send + Sync {
    fn run(&self, r: &Run) -> Result<Out>;
}

/// The real machine. Output is read to `cap` bytes; the rest is dropped (the count says how much there was).
pub struct Real {
    pub cap: usize,
}

impl Default for Real {
    fn default() -> Self {
        Self { cap: 64 * 1024 }
    }
}

impl Exec for Real {
    fn run(&self, r: &Run) -> Result<Out> {
        let (prog, args) = r
            .argv
            .split_first()
            .ok_or_else(|| Error::Invalid("no command".into()))?;
        let mut c = Command::new(prog);
        c.args(args);
        if let Some(d) = &r.cwd {
            c.current_dir(d);
        }
        c.envs(r.env.iter().cloned());
        if r.detach {
            let mut c = Command::new("setsid");
            c.arg("-f")
                .args(&r.argv)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            if let Some(d) = &r.cwd {
                c.current_dir(d);
            }
            c.envs(r.env.iter().cloned());
            c.spawn().map_err(|e| Error::Io(format!("{prog}: {e}")))?;
            return Ok(Out {
                code: Some(0),
                ..Out::default()
            });
        }
        c.stdin(if r.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        if r.null_output {
            c.stdout(Stdio::null()).stderr(Stdio::null());
        } else {
            c.stdout(Stdio::piped()).stderr(Stdio::piped());
        }
        let mut child = c.spawn().map_err(|e| Error::Io(format!("{prog}: {e}")))?;
        if let (Some(input), Some(mut si)) = (&r.stdin, child.stdin.take()) {
            use std::io::Write;
            let _ = si.write_all(input);
        }
        let cap = self.cap;
        let mut so = child.stdout.take();
        let mut se = child.stderr.take();
        let t1 = std::thread::spawn(move || {
            let mut b = Vec::new();
            let mut total = 0usize;
            if let Some(s) = so.as_mut() {
                let mut buf = [0u8; 8192];
                while let Ok(n) = s.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    total += n;
                    if b.len() < cap {
                        b.extend_from_slice(&buf[..n.min(cap - b.len())]);
                    }
                }
            }
            (b, total)
        });
        let t2 = std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(s) = se.as_mut() {
                let mut buf = [0u8; 8192];
                while let Ok(n) = s.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    if b.len() < cap {
                        b.extend_from_slice(&buf[..n.min(cap - b.len())]);
                    }
                }
            }
            b
        });
        let end = r.timeout.map(|t| Instant::now() + t);
        let mut timed_out = false;
        let status = loop {
            match child.try_wait().map_err(|e| Error::Io(e.to_string()))? {
                Some(s) => break Some(s),
                None => {
                    if end.is_some_and(|e| Instant::now() >= e) {
                        let _ = child.kill();
                        let _ = child.wait();
                        timed_out = true;
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        };
        let (out, total) = t1.join().unwrap_or_default();
        let err = t2.join().unwrap_or_default();
        Ok(Out {
            code: status.and_then(|s| s.code()),
            stdout: String::from_utf8_lossy(&out).into_owned(),
            stderr: String::from_utf8_lossy(&err).into_owned(),
            timed_out,
            bytes_out: total,
        })
    }
}

/// A recorded machine: answers from `answers` by the first word of the command (or its whole line), logs every call.
#[derive(Default)]
pub struct Fake {
    pub calls: std::sync::Mutex<Vec<Run>>,
    pub answers: std::sync::Mutex<HashMap<String, Out>>,
}

impl Fake {
    pub fn answer(&self, key: &str, out: Out) {
        self.answers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_string(), out);
    }
    pub fn ran(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|r| r.argv.join(" "))
            .collect()
    }
}

impl Exec for Fake {
    fn run(&self, r: &Run) -> Result<Out> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(r.clone());
        let line = r.argv.join(" ");
        let answers = self.answers.lock().unwrap_or_else(|e| e.into_inner());
        Ok(answers
            .iter()
            .find(|(k, _)| line.starts_with(k.as_str()))
            .map(|(_, o)| o.clone())
            .unwrap_or(Out {
                code: Some(0),
                ..Out::default()
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_leaves_a_server_holding_its_output_does_not_block_the_call() {
        // Like wl-copy: the program exits at once and a background child keeps the inherited output open (it ends by
        // itself after 4 s, so a regression shows as a slow call, never a hang).
        let began = Instant::now();
        let out = Real::default()
            .run(&Run {
                argv: vec!["sh".into(), "-c".into(), "(sleep 4 &) ; echo hello".into()],
                timeout: Some(Duration::from_secs(10)),
                null_output: true,
                ..Run::default()
            })
            .unwrap();
        assert!(out.ok());
        assert!(
            began.elapsed() < Duration::from_secs(3),
            "waited for the child: {:?}",
            began.elapsed()
        );
    }
}
