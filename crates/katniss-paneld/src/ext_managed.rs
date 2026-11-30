//! Managed extensions (Phase 12, EXTENSIONS.md): `~/.config/panel/extensions/<id>.toml` with
//! `exec = ["katniss", "panel-ext"]` and `autostart = true`. The daemon starts each one, hands
//! it the socket (`KATNISS_PANEL_SOCKET`), and restarts it with a backoff when it exits; after the last
//! backoff step it gives up and Settings shows it as failed. The daemon's own environment is
//! already clean of `LISTEN_FDS` (`take_systemd_listener`), so a child never inherits the socket
//! activation descriptors.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;

/// Waits between restarts: 1 s, 5 s, 30 s, then it stays down.
pub const BACKOFF: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(30),
];
/// A run this long counts as healthy: the next exit starts the backoff over.
const HEALTHY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Spec {
    #[serde(skip)]
    pub id: String,
    pub exec: Vec<String>,
    #[serde(default = "yes")]
    pub autostart: bool,
}

fn yes() -> bool {
    true
}

/// Every `*.toml` in `dir`: the file stem is the extension id. A bad file is skipped (the reason
/// is returned so the daemon can log it).
pub fn load_specs(dir: &Path) -> (Vec<Spec>, Vec<String>) {
    let mut specs = Vec::new();
    let mut problems = Vec::new();
    let Ok(read) = std::fs::read_dir(dir) else {
        return (specs, problems);
    };
    let mut files: Vec<PathBuf> = read
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    for file in files {
        let id = file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parsed = std::fs::read_to_string(&file)
            .map_err(|e| e.to_string())
            .and_then(|t| toml::from_str::<Spec>(&t).map_err(|e| e.to_string()));
        match parsed {
            Ok(mut spec) if !spec.exec.is_empty() => {
                spec.id = id;
                specs.push(spec);
            }
            Ok(_) => problems.push(format!("{id}.toml: exec is empty")),
            Err(err) => problems.push(format!("{id}.toml: {err}")),
        }
    }
    (specs, problems)
}

/// What the registry shows next to a managed extension that is not connected.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Starting,
    Running,
    Waiting(Duration),
    Failed(String),
}

struct Slot {
    spec: Spec,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}

pub struct Supervisor {
    socket: PathBuf,
    backoff: Vec<Duration>,
    slots: Mutex<HashMap<String, Slot>>,
}

impl Supervisor {
    pub fn new(socket: PathBuf, backoff: &[Duration]) -> Self {
        Self {
            socket,
            backoff: backoff.to_vec(),
            slots: Mutex::new(HashMap::new()),
        }
    }

    /// Starts every autostart spec not in `skip` (switched off in Settings).
    pub fn start(&self, specs: Vec<Spec>, skip: &std::collections::HashSet<String>) {
        for spec in specs {
            self.slots
                .lock()
                .expect("managed")
                .insert(spec.id.clone(), Self::slot(&spec));
            if spec.autostart && !skip.contains(&spec.id) {
                self.run(&spec.id);
            }
        }
    }

    fn slot(spec: &Spec) -> Slot {
        Slot {
            spec: spec.clone(),
            state: Arc::new(Mutex::new(State::Failed("not started".into()))),
            stop: Arc::new(AtomicBool::new(false)),
            child: Arc::new(Mutex::new(None)),
        }
    }

    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .slots
            .lock()
            .expect("managed")
            .keys()
            .cloned()
            .collect();
        ids.sort();
        ids
    }

    pub fn state(&self, id: &str) -> Option<State> {
        self.slots
            .lock()
            .expect("managed")
            .get(id)
            .map(|s| s.state.lock().expect("state").clone())
    }

    /// Stops it (if running) and starts it again from the first backoff step.
    pub fn restart(&self, id: &str) -> bool {
        let (stop, child) = {
            let slots = self.slots.lock().expect("managed");
            let Some(slot) = slots.get(id) else {
                return false;
            };
            (Arc::clone(&slot.stop), Arc::clone(&slot.child))
        };
        stop.store(true, Ordering::SeqCst);
        if let Some(c) = child.lock().expect("child").as_mut() {
            let _ = c.kill();
        }
        // The old loop notices `stop`; a fresh slot gets a fresh flag.
        let spec = {
            let mut slots = self.slots.lock().expect("managed");
            let spec = slots.get(id).map(|s| s.spec.clone());
            if let Some(spec) = &spec {
                slots.insert(id.to_string(), Self::slot(spec));
            }
            spec
        };
        if spec.is_some() {
            self.run(id);
        }
        spec.is_some()
    }

    pub fn stop_all(&self) {
        for slot in self.slots.lock().expect("managed").values() {
            slot.stop.store(true, Ordering::SeqCst);
            if let Some(c) = slot.child.lock().expect("child").as_mut() {
                let _ = c.kill();
            }
        }
    }

    fn run(&self, id: &str) {
        let (spec, state, stop, child) = {
            let slots = self.slots.lock().expect("managed");
            let Some(s) = slots.get(id) else {
                return;
            };
            (
                s.spec.clone(),
                Arc::clone(&s.state),
                Arc::clone(&s.stop),
                Arc::clone(&s.child),
            )
        };
        let (socket, backoff) = (self.socket.clone(), self.backoff.clone());
        *state.lock().expect("state") = State::Starting;
        thread::spawn(move || {
            let mut attempt = 0usize;
            loop {
                let started = Instant::now();
                let mut cmd = Command::new(&spec.exec[0]);
                crate::session_env::apply(&mut cmd)
                    .args(&spec.exec[1..])
                    .env("KATNISS_PANEL_SOCKET", &socket)
                    .env("KATNISS_PANEL_EXTENSION", &spec.id)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                let reason = match cmd.spawn() {
                    Ok(c) => {
                        *child.lock().expect("child") = Some(c);
                        *state.lock().expect("state") = State::Running;
                        loop {
                            thread::sleep(Duration::from_millis(50));
                            if stop.load(Ordering::SeqCst) {
                                return;
                            }
                            let mut guard = child.lock().expect("child");
                            let done = guard.as_mut().and_then(|c| c.try_wait().ok().flatten());
                            if let Some(status) = done {
                                *guard = None;
                                break format!("exited with {status}");
                            }
                        }
                    }
                    Err(err) => format!("couldn't start {}: {err}", spec.exec[0]),
                };
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                if started.elapsed() >= HEALTHY {
                    attempt = 0;
                }
                let Some(wait) = backoff.get(attempt).copied() else {
                    *state.lock().expect("state") = State::Failed(reason);
                    return;
                };
                attempt += 1;
                *state.lock().expect("state") = State::Waiting(wait);
                let until = Instant::now() + wait;
                while Instant::now() < until {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }
        });
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        self.stop_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "katniss-panel-managed-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn wait_for(f: impl Fn() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if f() {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn specs_load_by_file_stem_and_bad_ones_are_reported() {
        let dir = temp("specs");
        std::fs::write(
            dir.join("katniss.toml"),
            "exec = [\"katniss\", \"panel-ext\"]\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("manual.toml"),
            "exec = [\"x\"]\nautostart = false\n",
        )
        .unwrap();
        std::fs::write(dir.join("broken.toml"), "exec = 3\n").unwrap();
        std::fs::write(dir.join("empty.toml"), "exec = []\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
        let (specs, problems) = load_specs(&dir);
        assert_eq!(
            specs.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["katniss", "manual"]
        );
        assert!(specs[0].autostart && !specs[1].autostart);
        assert_eq!(problems.len(), 2);
        assert!(load_specs(&dir.join("nope")).0.is_empty());
    }

    #[test]
    fn a_crashing_extension_is_restarted_then_given_up_on() {
        let dir = temp("crash");
        let log = dir.join("starts");
        let sup = Supervisor::new(
            dir.join("sock"),
            &[Duration::from_millis(30), Duration::from_millis(30)],
        );
        let spec = Spec {
            id: "crashy".into(),
            exec: vec![
                "sh".into(),
                "-c".into(),
                format!("echo x >> {}; exit 3", log.display()),
            ],
            autostart: true,
        };
        sup.start(vec![spec], &Default::default());
        assert!(wait_for(|| matches!(
            sup.state("crashy"),
            Some(State::Failed(_))
        )));
        let Some(State::Failed(why)) = sup.state("crashy") else {
            unreachable!()
        };
        assert!(why.contains("exited"), "{why}");
        // The first run plus one restart per backoff step.
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 3);
        // A manual restart begins again.
        assert!(sup.restart("crashy"));
        assert!(wait_for(|| std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .count()
            >= 4));
        assert!(!sup.restart("unknown"));
    }

    #[test]
    fn a_missing_program_fails_and_a_switched_off_one_never_starts() {
        let dir = temp("missing");
        let sup = Supervisor::new(dir.join("sock"), &[]);
        let off = Spec {
            id: "off".into(),
            exec: vec!["sh".into(), "-c".into(), "true".into()],
            autostart: true,
        };
        let missing = Spec {
            id: "missing".into(),
            exec: vec!["/nonexistent/panel-ext".into()],
            autostart: true,
        };
        sup.start(vec![off, missing], &["off".to_string()].into());
        assert!(wait_for(|| matches!(
            sup.state("missing"),
            Some(State::Failed(_))
        )));
        assert!(
            matches!(sup.state("off"), Some(State::Failed(_))),
            "never started"
        );
        assert_eq!(sup.ids(), ["missing", "off"]);
    }

    #[test]
    fn the_child_gets_the_socket_and_its_id() {
        let dir = temp("env");
        let out = dir.join("env");
        let sup = Supervisor::new(dir.join("sock"), &[]);
        sup.start(
            vec![Spec {
                id: "envy".into(),
                exec: vec![
                    "sh".into(),
                    "-c".into(),
                    format!(
                        "echo $KATNISS_PANEL_SOCKET $KATNISS_PANEL_EXTENSION > {}",
                        out.display()
                    ),
                ],
                autostart: true,
            }],
            &Default::default(),
        );
        assert!(wait_for(|| out.exists()
            && std::fs::read_to_string(&out)
                .is_ok_and(|t| t.contains("envy"))));
        assert!(std::fs::read_to_string(&out).unwrap().contains("sock"));
    }
}
