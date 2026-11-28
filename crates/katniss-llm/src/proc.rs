//! Runs a child process to completion with the prompt on stdin, killing it on a timeout or when the machine
//! is going to sleep. Shared by every agent that is a program (`claude`, `opencode`).

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub code: Option<i32>,
    pub elapsed: Duration,
}

pub enum Stopped {
    /// `stop` was set: the machine is going to sleep.
    Interrupted,
    Failed(String),
}

/// `name` is only for messages ("claude", "opencode").
pub fn run(
    mut cmd: Command,
    name: &str,
    stdin_text: &str,
    timeout: Duration,
    stop: Option<&AtomicBool>,
) -> Result<Output, Stopped> {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        Stopped::Failed(format!(
            "can't run `{}`: {e}",
            cmd.get_program().to_string_lossy()
        ))
    })?;
    let mut stdin = child.stdin.take().expect("piped");
    let input = stdin_text.to_owned();
    let writer = std::thread::spawn(move || {
        // A process that exits early closes the pipe; its output explains why.
        let _ = stdin.write_all(input.as_bytes());
    });
    let mut out = child.stdout.take().expect("piped");
    let mut err = child.stderr.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {}
            Err(e) => return Err(Stopped::Failed(format!("waiting for {name} failed: {e}"))),
        }
        if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Stopped::Interrupted);
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Stopped::Failed(format!(
                "{name} didn't answer within {} s",
                timeout.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let _ = writer.join();
    Ok(Output {
        stdout: reader.join().unwrap_or_default(),
        stderr: err_reader.join().unwrap_or_default(),
        code: status.code(),
        elapsed: started.elapsed(),
    })
}
