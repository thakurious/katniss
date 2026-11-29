//! Real katniss-paneld: lock, hello, keyword search, pause. Never walks `$HOME`.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct Daemon {
    child: Child,
    socket: PathBuf,
    root: PathBuf,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.socket);
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn temp() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "katniss-panel-daemon-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn panel_bin() -> PathBuf {
    let paneld = PathBuf::from(env!("CARGO_BIN_EXE_katniss-paneld"));
    let panel = paneld.with_file_name("katniss-panel");
    if !panel.is_file() {
        let status = Command::new(env!("CARGO"))
            .args([
                "build",
                "-p",
                "katniss-panel-cli",
                "--bin",
                "katniss-panel",
                "--quiet",
            ])
            .status()
            .expect("build katniss-panel");
        assert!(status.success(), "cargo build -p katniss-panel-cli failed");
    }
    assert!(
        panel.is_file(),
        "katniss-panel binary missing at {}",
        panel.display()
    );
    panel
}

fn write_cfg(root: &Path, onboarded: bool, roots: &[PathBuf]) {
    let cfg = katniss_panel_proto::Config {
        roots: roots
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        onboarded,
        index_dir: root.join("index").to_string_lossy().into_owned(),
        ..Default::default()
    };
    katniss_paneld::config_file::save(&root.join("config.toml"), &cfg).unwrap();
}

fn start(root: PathBuf, extra: &[&str]) -> Daemon {
    start_with(root, extra, &[])
}

/// `envs` override the daemon's environment (e.g. a `PATH` with stub `wl-copy`).
fn start_with(root: PathBuf, extra: &[&str], envs: &[(&str, &str)]) -> Daemon {
    spawn_daemon(root, extra, envs, None)
}

/// With `activated`, the daemon is started the way systemd starts a socket-activated service:
/// that listener as fd 3 and `LISTEN_FDS` / `LISTEN_PID` (its own pid) / `LISTEN_FDNAMES` set.
fn spawn_daemon(
    root: PathBuf,
    extra: &[&str],
    envs: &[(&str, &str)],
    activated: Option<&UnixListener>,
) -> Daemon {
    let mut socket = root.join("katniss-paneld.sock");
    let mut cmd = match activated {
        None => Command::new(env!("CARGO_BIN_EXE_katniss-paneld")),
        Some(listener) => {
            // `$$` is the shell's pid and `exec` keeps it, so `LISTEN_PID` names the daemon.
            let mut cmd = Command::new("sh");
            cmd.arg("-c")
                .arg(
                    r#"export LISTEN_FDS=1 LISTEN_FDNAMES=katniss-paneld.socket LISTEN_PID=$$; exec "$@""#,
                )
                .arg("sh")
                .arg(env!("CARGO_BIN_EXE_katniss-paneld"));
            let fd = listener.as_raw_fd();
            // SAFETY: only fcntl/dup2, both async-signal-safe.
            unsafe {
                cmd.pre_exec(move || {
                    // dup2 clears FD_CLOEXEC on the new fd; if it is already 3 clear it by hand.
                    let ok = if fd == 3 {
                        libc::fcntl(3, libc::F_SETFD, 0)
                    } else {
                        libc::dup2(fd, 3)
                    };
                    if ok < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            socket = listener
                .local_addr()
                .unwrap()
                .as_pathname()
                .unwrap()
                .to_path_buf();
            cmd
        }
    };
    cmd.arg("--fake")
        .arg("--socket")
        .arg(&socket)
        .arg("--index")
        .arg(root.join("index"))
        .arg("--config")
        .arg(root.join("config.toml"))
        .args(extra)
        .env("XDG_RUNTIME_DIR", &root)
        .env("XDG_CONFIG_HOME", &root)
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("KATNISS_PANEL", panel_bin())
        .env("KATNISS_PANEL_LINGER", "3")
        // Never the developer's session: clipboard writes and keystrokes must fail in tests.
        .env("WAYLAND_DISPLAY", "katniss-panel-test-no-compositor")
        // Never the real desktop's applications or Omarchy's hides.
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_DATA_DIRS", root.join("sys"))
        .env("OMARCHY_PATH", root.join("omarchy"))
        .arg("--state-dir")
        .arg(root.join("state"))
        .envs(envs.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let child = cmd.spawn().expect("spawn katniss-paneld");
    let mut daemon = Daemon {
        child,
        socket,
        root,
    };
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if daemon.socket.exists() {
            return daemon;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let mut err = String::new();
    if let Some(mut stderr) = daemon.child.stderr.take() {
        let _ = stderr.read_to_string(&mut err);
    }
    panic!(
        "katniss-paneld did not bind {} stderr={err}",
        daemon.socket.display()
    );
}

fn connect(d: &Daemon) -> UnixStream {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match UnixStream::connect(&d.socket) {
            Ok(s) => {
                s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                return s;
            }
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Err(err) => panic!("connect: {err}"),
        }
    }
}

fn send(stream: &mut UnixStream, value: &Value) {
    writeln!(stream, "{value}").unwrap();
    stream.flush().unwrap();
}

fn recv(reader: &mut BufReader<UnixStream>) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    serde_json::from_str(line.trim()).unwrap_or_else(|e| panic!("{line:?}: {e}"))
}

fn index_note(root: &Path) {
    let files = root.join("files");
    fs::create_dir_all(&files).unwrap();
    fs::write(files.join("notes.txt"), "the harbour meeting notes\n").unwrap();
    let store = katniss_panel_core::IndexStore::open(root.join("index")).unwrap();
    let mut indexer = katniss_panel_core::Indexer::new(
        store,
        katniss_panel_core::IndexOptions::default(),
        Box::new(|| {
            Ok(Box::new(katniss_panel_core::FakeEmbedder::new())
                as Box<dyn katniss_panel_core::Embedder>)
        }),
    )
    .unwrap();
    indexer.sync(&[files]).unwrap();
    indexer.run(None, None, &|| false, |_| {}).unwrap();
    indexer.finish();
}

fn index_code_file(root: &Path) {
    let files = root.join("src");
    fs::create_dir_all(&files).unwrap();
    fs::write(files.join("RouteValidator.rs"), "fn route_validator() {}\n").unwrap();
    let store = katniss_panel_core::IndexStore::open_named(
        root.join("index"),
        katniss_panel_core::IndexStore::CODE_FILE,
    )
    .unwrap();
    let mut indexer = katniss_panel_core::Indexer::new(
        store,
        katniss_panel_core::IndexOptions {
            code: true,
            ..katniss_panel_core::IndexOptions::default()
        },
        Box::new(|| {
            Ok(Box::new(katniss_panel_core::FakeEmbedder::new())
                as Box<dyn katniss_panel_core::Embedder>)
        }),
    )
    .unwrap();
    indexer.sync(&[files]).unwrap();
    indexer.run(None, None, &|| false, |_| {}).unwrap();
    indexer.finish();
}

#[test]
fn second_instance_exits_zero() {
    let root = temp();
    fs::write(
        root.join("config.toml"),
        "roots=[]\nexcluded_folders=[]\nexcluded_types=[]\nindex_dir=\"index\"\nmodels_dir=\"models\"\nhotkey=\"SUPER + D\"\nindex_on_battery=false\nencoder_idle_seconds=600\nonboarded=false\ncode_roots=[]\ncode_excluded=[]\ncode_editor=\"\"\ncode_quiet_seconds=2\n[ui]\nreduce_motion=false\n",
    )
    .unwrap();
    let d = start(root, &[]);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_katniss-paneld"));
    let status = cmd
        .arg("--fake")
        .arg("--socket")
        .arg(d.root.join("other.sock"))
        .arg("--index")
        .arg(d.root.join("index"))
        .arg("--config")
        .arg(d.root.join("config.toml"))
        .env("XDG_RUNTIME_DIR", &d.root)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(0), "F11 second instance exits 0");
}

#[test]
fn hello_and_keyword_search() {
    let root = temp();
    fs::write(
        root.join("config.toml"),
        "roots=[]\nexcluded_folders=[]\nexcluded_types=[]\nindex_dir=\"index\"\nmodels_dir=\"models\"\nhotkey=\"SUPER + D\"\nindex_on_battery=false\nencoder_idle_seconds=600\nonboarded=false\ncode_roots=[]\ncode_excluded=[]\ncode_editor=\"\"\ncode_quiet_seconds=2\n[ui]\nreduce_motion=false\n",
    )
    .unwrap();
    index_note(&root);
    let d = start(root, &[]);
    let mut stream = connect(&d);
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    send(
        &mut stream,
        &json!({"id":2,"op":"search","text":"harbour","mode":"keyword","prefix_last":false,"gen":1}),
    );
    let mut reader = BufReader::new(stream);
    let hi = recv(&mut reader);
    assert_eq!(hi["ok"], true);
    assert_eq!(hi["protocol"], 2);
    let hit = recv(&mut reader);
    assert_eq!(hit["ok"], true, "{hit}");
    let groups = hit["groups"].as_array().cloned().unwrap_or_default();
    assert!(
        groups.iter().any(|g| {
            g["rows"].as_array().is_some_and(|rows| {
                rows.iter().any(|r| {
                    r["name"].as_str() == Some("notes.txt")
                        || r["id"].as_str().is_some_and(|p| p.ends_with("notes.txt"))
                })
            })
        }),
        "{hit}"
    );
}

#[test]
fn protocol_v2_handshake_and_capabilities() {
    let root = temp();
    let d = start(root, &[]);

    // A v1 client (an old panel left running across an upgrade) is told to restart.
    let mut old = connect(&d);
    send(
        &mut old,
        &json!({"id":1,"op":"hello","protocol":1,"client":"test","pid":1}),
    );
    let refused = recv(&mut BufReader::new(old));
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["error"]["code"], "bad_request");
    assert_eq!(
        refused["error"]["message"], "Katniss was updated, restart it",
        "{refused}"
    );

    let mut stream = connect(&d);
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    send(
        &mut stream,
        &json!({"id":2,"op":"apps_query","text":"fire","gen":1}),
    );
    send(&mut stream, &json!({"id":3,"op":"clip_get","clip_id":1}));
    let mut reader = BufReader::new(stream);
    let hi = recv(&mut reader);
    assert_eq!(hi["protocol"], 2, "{hi}");
    let caps = hi["capabilities"].as_array().unwrap();
    assert!(
        caps.iter().any(|c| c == "apps"),
        "apps served since L2: {hi}"
    );
    assert!(
        caps.iter().any(|c| c == "clipboard") && caps.iter().any(|c| c == "calc"),
        "clipboard served since L3, calc since L2c: {hi}"
    );
    let apps = recv(&mut reader);
    assert_eq!(apps["ok"], true, "{apps}");
    assert_eq!(apps["rows"], json!([]), "no fixture apps: {apps}");
    let clip = recv(&mut reader);
    assert_eq!(clip["error"]["code"], "not_found", "empty history: {clip}");
}

fn desktop(dir: &Path, file: &str, body: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join(file),
        format!("[Desktop Entry]\nType=Application\n{body}"),
    )
    .unwrap();
}

fn query(
    stream: &mut UnixStream,
    reader: &mut BufReader<UnixStream>,
    id: u64,
    text: &str,
) -> Value {
    send(
        stream,
        &json!({"id":id,"op":"apps_query","text":text,"gen":id}),
    );
    let reply = recv(reader);
    assert_eq!(reply["id"], id, "{reply}");
    reply
}

fn ids(reply: &Value) -> Vec<String> {
    reply["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn apps_query_launch_hide_and_install() {
    let root = temp();
    let sys = root.join("sys/applications");
    desktop(&sys, "chromium.desktop", "Name=Chromium\nGenericName=Web Browser\nExec=chromium\nActions=incognito;\n\n[Desktop Action incognito]\nName=New Incognito Window\nExec=chromium --incognito %U\n");
    desktop(&sys, "calc.desktop", "Name=Calculator\nExec=calc\n");
    desktop(
        &sys,
        "gnome-only.desktop",
        "Name=Cheese\nExec=cheese\nOnlyShowIn=GNOME;\n",
    );
    desktop(
        &root.join("omarchy/default/omarchy"),
        "unused.desktop",
        "Name=x\n",
    );
    fs::write(
        root.join("omarchy/default/omarchy/launcher.hides"),
        "calc-hidden\n",
    )
    .unwrap();
    desktop(&sys, "calc-hidden.desktop", "Name=Calc Hidden\nExec=x\n");
    // Stubs record what would have been launched.
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let log = root.join("launched.txt");
    for name in ["uwsm-app", "gtk-launch"] {
        let path = bin.join(name);
        fs::write(
            &path,
            format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let d = start_with(
        root.clone(),
        &[],
        &[
            ("PATH", path.as_str()),
            ("XDG_CURRENT_DESKTOP", "Hyprland"),
            ("XDG_SESSION_DESKTOP", ""),
            ("DESKTOP_SESSION", ""),
        ],
    );
    let mut stream = connect(&d);
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    recv(&mut reader);

    let c = query(&mut stream, &mut reader, 2, "c");
    // Omarchy's order: the shorter name prefix first (10000 − len); hides applied.
    assert_eq!(ids(&c), ["chromium", "calc"], "{c}");
    assert!(c["took_us"].as_u64().unwrap() < 2000, "{c}");
    let chrome = &query(&mut stream, &mut reader, 3, "chro")["rows"][0];
    assert_eq!(chrome["matched"], json!([[0, 4]]));
    assert_eq!(chrome["actions"][0]["id"], "incognito");

    send(
        &mut stream,
        &json!({"id":4,"op":"app_launch","app_id":"chromium"}),
    );
    assert_eq!(recv(&mut reader)["ok"], true);
    send(
        &mut stream,
        &json!({"id":5,"op":"app_launch","app_id":"chromium","action":"incognito"}),
    );
    assert_eq!(recv(&mut reader)["ok"], true);
    send(
        &mut stream,
        &json!({"id":6,"op":"app_launch","app_id":"nope"}),
    );
    assert_eq!(recv(&mut reader)["error"]["code"], "not_found");
    let deadline = Instant::now() + Duration::from_secs(2);
    while fs::read_to_string(&log).unwrap_or_default().lines().count() < 2
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(20));
    }
    let launched = fs::read_to_string(&log).unwrap();
    assert!(
        launched.contains("-- gtk-launch chromium.desktop"),
        "{launched}"
    );
    assert!(launched.contains("-- chromium --incognito"), "{launched}");

    // Chromium has 2 launches; three of Calculator lift it within the name-prefix tier.
    for n in 0..3 {
        send(
            &mut stream,
            &json!({"id":70 + n,"op":"app_launch","app_id":"calc"}),
        );
        assert_eq!(recv(&mut reader)["ok"], true);
    }
    let c = query(&mut stream, &mut reader, 7, "c");
    assert_eq!(ids(&c), ["calc", "chromium"], "{c}");
    assert_eq!(c["rows"][0]["launches"], 3);
    assert_eq!(c["rows"][1]["launches"], 2);
    assert_eq!(ids(&query(&mut stream, &mut reader, 8, ""))[0], "calc");

    // Learning (D19 amended): Chromium picked once with "c" now leads "c", above Calculator's
    // higher frecency, and the reply says why. Other queries keep the text order.
    send(
        &mut stream,
        &json!({"id":80,"op":"app_launch","app_id":"chromium","query":"C "}),
    );
    assert_eq!(recv(&mut reader)["ok"], true);
    let c = query(&mut stream, &mut reader, 81, "c");
    assert_eq!(ids(&c), ["chromium", "calc"], "{c}");
    assert_eq!(c["rows"][0]["learned"]["term"], "exact", "{c}");
    assert!(c["rows"][1]["learned"].get("term").is_none(), "{c}");
    assert_eq!(ids(&query(&mut stream, &mut reader, 82, "ca")), ["calc"]);
    // Commands learn through command_run and come back with apps_query.
    send(
        &mut stream,
        &json!({"id":83,"op":"command_run","command_id":"clipboard","query":"cl"}),
    );
    assert_eq!(recv(&mut reader)["ok"], true);
    send(
        &mut stream,
        &json!({"id":84,"op":"apps_query","text":"cl","gen":84,"commands":["clipboard","other"]}),
    );
    let r = recv(&mut reader);
    assert_eq!(
        r["commands"],
        json!([{"id":"clipboard","frecency":r["commands"][0]["frecency"],"term":"exact"}]),
        "{r}"
    );
    assert!(
        r["commands"][0]["frecency"].as_f64().unwrap() > 100.0,
        "{r}"
    );

    send(
        &mut stream,
        &json!({"id":9,"op":"app_hide","app_id":"calc","hidden":true}),
    );
    assert_eq!(recv(&mut reader)["ok"], true);
    assert_eq!(
        ids(&query(&mut stream, &mut reader, 10, "calc")),
        Vec::<String>::new()
    );
    assert_eq!(
        fs::read_to_string(root.join("katniss-panel/launcher.hides")).unwrap(),
        "calc\n",
        "written to Katniss's own hides under XDG_CONFIG_HOME"
    );

    // Installing a .desktop file shows it within 1 s.
    let installed = Instant::now();
    desktop(&sys, "zed.desktop", "Name=Zed\nExec=zed\n");
    let mut found = false;
    while installed.elapsed() < Duration::from_secs(1) {
        if ids(&query(&mut stream, &mut reader, 11, "zed")) == ["zed"] {
            found = true;
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    assert!(
        found,
        "new entry not visible after {:?}",
        installed.elapsed()
    );
}

#[test]
fn calc_copy_and_history() {
    let root = temp();
    // Stubs record what would have reached the clipboard and the focused window.
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    for (name, body) in [
        (
            "wl-copy",
            format!("#!/bin/sh\ncat > '{}'\n", root.join("clip.txt").display()),
        ),
        (
            "wtype",
            format!(
                "#!/bin/sh\necho \"$@\" > '{}'\n",
                root.join("keys.txt").display()
            ),
        ),
    ] {
        let path = bin.join(name);
        fs::write(&path, body).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let d = start_with(root.clone(), &[], &[("PATH", path.as_str())]);
    let mut stream = connect(&d);
    for msg in [
        json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
        json!({"id":2,"op":"calc","text":"5 ft to cm","gen":7}),
        json!({"id":3,"op":"calc","text":"firefox","gen":8}),
        json!({"id":4,"op":"calc","text":"=1 +","force":true,"gen":9}),
        json!({"id":5,"op":"calc_copy","text":"152.4","expr":"5 ft to cm","mode":"paste"}),
        json!({"id":6,"op":"calc_history","limit":5}),
    ] {
        send(&mut stream, &msg);
    }
    let mut reader = BufReader::new(stream);
    assert_eq!(recv(&mut reader)["ok"], true);
    let card = recv(&mut reader);
    assert_eq!(card["gen"], 7, "{card}");
    assert_eq!(card["result"]["copy"], "152.4", "{card}");
    assert_eq!(card["result"]["display"], "152.4 cm", "{card}");
    assert!(card["took_us"].as_u64().unwrap() < 20_000, "{card}");
    let none = recv(&mut reader);
    assert!(
        none.get("result").is_none(),
        "firefox is not a calculation: {none}"
    );
    let forced = recv(&mut reader);
    assert!(forced["error"].is_string(), "{forced}");
    let copied = recv(&mut reader);
    assert_eq!(copied["ok"], true, "{copied}");
    let history = recv(&mut reader);
    assert_eq!(history["rows"][0]["expr"], "5 ft to cm", "{history}");
    assert_eq!(history["rows"][0]["result"], "152.4", "{history}");
    assert_eq!(fs::read_to_string(root.join("clip.txt")).unwrap(), "152.4");
    // Paste mode sends Omarchy's keystroke after the delay.
    let deadline = Instant::now() + Duration::from_secs(2);
    while !root.join("keys.txt").exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        fs::read_to_string(root.join("keys.txt")).unwrap().trim(),
        "-M shift -k Insert -m shift"
    );
    assert!(root.join("state/state.sqlite").is_file());
}

#[test]
fn calc_copy_without_a_compositor_is_an_error_and_records_nothing() {
    let root = temp();
    let d = start(root.clone(), &[]);
    let mut stream = connect(&d);
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    send(
        &mut stream,
        &json!({"id":2,"op":"calc_copy","text":"2","expr":"1+1","mode":"copy"}),
    );
    send(&mut stream, &json!({"id":3,"op":"calc_history"}));
    let mut reader = BufReader::new(stream);
    recv(&mut reader);
    let copied = recv(&mut reader);
    assert_eq!(copied["error"]["code"], "io", "{copied}");
    let history = recv(&mut reader);
    assert_eq!(history["rows"], json!([]), "{history}");
}

#[test]
fn code_search_uses_code_index_and_preview() {
    let root = temp();
    fs::write(
        root.join("config.toml"),
        "roots=[]\nexcluded_folders=[]\nexcluded_types=[]\nindex_dir=\"index\"\nmodels_dir=\"models\"\nhotkey=\"SUPER + D\"\nindex_on_battery=false\nencoder_idle_seconds=600\nonboarded=false\ncode_roots=[]\ncode_excluded=[]\ncode_editor=\"\"\ncode_quiet_seconds=2\n[ui]\nreduce_motion=false\n",
    )
    .unwrap();
    index_note(&root);
    index_code_file(&root);
    let d = start(root, &[]);
    let mut stream = connect(&d);
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    send(
        &mut stream,
        &json!({"id":2,"op":"search","text":"route_validator","mode":"keyword","code":true,"prefix_last":true,"gen":1}),
    );
    let mut reader = BufReader::new(stream);
    let hi = recv(&mut reader);
    assert_eq!(hi["ok"], true);
    let hit = recv(&mut reader);
    assert_eq!(hit["ok"], true, "{hit}");
    let groups = hit["groups"].as_array().cloned().unwrap_or_default();
    let mut segment_id = None;
    let mut saw_code = false;
    for g in &groups {
        for row in g["rows"].as_array().cloned().unwrap_or_default() {
            let name = row["name"].as_str().unwrap_or("");
            let path = row["id"].as_str().unwrap_or("");
            assert!(
                !name.ends_with("notes.txt") && !path.ends_with("notes.txt"),
                "code search leaked the document index: {hit}"
            );
            if name == "RouteValidator.rs" || path.ends_with("RouteValidator.rs") {
                saw_code = true;
                segment_id = row["segment_id"].as_i64();
            }
        }
    }
    assert!(saw_code, "expected RouteValidator.rs in code search: {hit}");
    let sid = segment_id.expect("segment_id");
    send(
        reader.get_mut(),
        &json!({"id":3,"op":"preview","segment_id":sid,"width":450,"code":true}),
    );
    let preview = recv(&mut reader);
    assert_eq!(preview["ok"], true, "{preview}");
    let ptype = preview["type"].as_str().unwrap_or("");
    assert!(
        ptype == "code" || ptype == "text",
        "preview type {ptype}: {preview}"
    );
    let has_body = preview["text"]
        .as_str()
        .is_some_and(|t| t.contains("route_validator"))
        || preview["lines"].as_array().is_some_and(|lines| {
            lines.iter().any(|line| {
                line["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("route_validator"))
            })
        });
    assert!(has_body, "{preview}");
}

#[test]
fn pause_sets_status() {
    let root = temp();
    fs::write(
        root.join("config.toml"),
        "roots=[]\nexcluded_folders=[]\nexcluded_types=[]\nindex_dir=\"index\"\nmodels_dir=\"models\"\nhotkey=\"SUPER + D\"\nindex_on_battery=false\nencoder_idle_seconds=600\nonboarded=false\ncode_roots=[]\ncode_excluded=[]\ncode_editor=\"\"\ncode_quiet_seconds=2\n[ui]\nreduce_motion=false\n",
    )
    .unwrap();
    let d = start(root, &[]);
    let mut stream = connect(&d);
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    send(&mut stream, &json!({"id":2,"op":"pause"}));
    send(&mut stream, &json!({"id":3,"op":"status"}));
    let mut reader = BufReader::new(stream);
    let hello = recv(&mut reader);
    assert_eq!(hello["ok"], true);
    let pause = recv(&mut reader);
    assert_eq!(pause["ok"], true);
    let status = recv(&mut reader);
    assert_eq!(status["phase"], "paused");
    assert_eq!(status["paused_reason"], "user");
}

/// Katniss pauses indexing while she listens and speaks (its GPU worker made her voice stall, 2026-11-29): her pause
/// never lifts the person's, her resume never clears it, and hers lifts by itself.
#[test]
fn katniss_pauses_indexing_without_undoing_the_persons_pause() {
    let root = temp();
    fs::write(
        root.join("config.toml"),
        "roots=[]\nexcluded_folders=[]\nexcluded_types=[]\nindex_dir=\"index\"\nmodels_dir=\"models\"\nhotkey=\"SUPER + D\"\nindex_on_battery=false\nencoder_idle_seconds=600\nonboarded=false\ncode_roots=[]\ncode_excluded=[]\ncode_editor=\"\"\ncode_quiet_seconds=2\n[ui]\nreduce_motion=false\n",
    )
    .unwrap();
    let d = start(root, &[]);
    let mut stream = connect(&d);
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut call = |v: Value| {
        send(&mut stream, &v);
        loop {
            let r = recv(&mut reader);
            if r["id"] == v["id"] {
                return r;
            }
        }
    };
    call(json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}));
    // The person paused: Katniss's pause and resume leave it alone.
    call(json!({"id":2,"op":"pause"}));
    assert_eq!(
        call(json!({"id":3,"op":"pause","reason":"assistant","for_secs":1}))["reason"],
        "kept"
    );
    assert_eq!(
        call(json!({"id":4,"op":"resume","reason":"assistant"}))["resumed"],
        false
    );
    assert_eq!(call(json!({"id":5,"op":"status"}))["paused_reason"], "user");
    assert_eq!(call(json!({"id":6,"op":"resume"}))["resumed"], true);
    // Katniss's own pause, timed: it lifts by itself.
    call(json!({"id":7,"op":"pause","reason":"assistant","for_secs":1}));
    assert_eq!(
        call(json!({"id":8,"op":"status"}))["paused_reason"],
        "assistant"
    );
    std::thread::sleep(std::time::Duration::from_millis(1600));
    let st = call(json!({"id":9,"op":"status"}));
    assert!(st["paused_reason"].is_null(), "{st}");
}

fn groups_contain(hit: &Value, name: &str) -> bool {
    hit["groups"].as_array().is_some_and(|groups| {
        groups.iter().any(|g| {
            g["rows"].as_array().is_some_and(|rows| {
                rows.iter().any(|r| {
                    r["name"].as_str() == Some(name)
                        || r["id"].as_str().is_some_and(|p| p.ends_with(name))
                })
            })
        })
    })
}

#[test]
fn folder_change_indexes_and_search_finds_it() {
    let root = temp();
    let files = root.join("files");
    fs::create_dir_all(&files).unwrap();
    write_cfg(&root, true, std::slice::from_ref(&files));
    let d = start(root, &[]);
    let mut stream = connect(&d);
    stream
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let hello = recv(&mut reader);
    assert_eq!(hello["ok"], true, "{hello}");

    let wait_idle = Instant::now() + Duration::from_secs(10);
    let mut sid = 10u64;
    while Instant::now() < wait_idle {
        send(&mut stream, &json!({"id": sid, "op": "status"}));
        let st = loop {
            let v = recv(&mut reader);
            if v.get("id") == Some(&json!(sid)) {
                break v;
            }
        };
        if st["phase"].as_str() == Some("idle") {
            break;
        }
        sid += 1;
        thread::sleep(Duration::from_millis(50));
    }

    fs::write(files.join("notes.txt"), "the harbour meeting notes\n").unwrap();

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut n = 100u64;
    let mut last = json!({});
    while Instant::now() < deadline {
        send(
            &mut stream,
            &json!({"id":n,"op":"search","text":"harbour","mode":"keyword","prefix_last":false,"gen":n}),
        );
        loop {
            last = recv(&mut reader);
            if last.get("id") == Some(&json!(n)) {
                break;
            }
        }
        if last["ok"] == true && groups_contain(&last, "notes.txt") {
            let segment_id = last["groups"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|g| g["rows"].as_array())
                .flatten()
                .find(|r| {
                    r["name"].as_str() == Some("notes.txt")
                        || r["id"].as_str().is_some_and(|p| p.ends_with("notes.txt"))
                })
                .and_then(|r| r["segment_id"].as_i64())
                .expect("segment_id");
            send(
                &mut stream,
                &json!({"id": n + 1, "op": "text_of_segment", "segment_id": segment_id}),
            );
            let text = recv(&mut reader);
            assert_eq!(text["ok"], true, "{text}");
            assert!(
                text["text"].as_str().is_some_and(|t| t.contains("harbour")),
                "{text}"
            );
            return;
        }
        n += 1;
        thread::sleep(Duration::from_millis(200));
    }
    let log = fs::read_to_string(d.root.join("index/indexer.log")).unwrap_or_default();
    panic!("new file was not searchable after folder change last={last} indexer.log={log}");
}

#[test]
fn resume_starts_helper_after_pause() {
    let root = temp();
    let files = root.join("files");
    fs::create_dir_all(&files).unwrap();
    write_cfg(&root, true, std::slice::from_ref(&files));
    let d = start(root, &[]);
    let mut stream = connect(&d);
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    send(&mut stream, &json!({"id":2,"op":"pause"}));
    send(&mut stream, &json!({"id":3,"op":"resume"}));
    send(&mut stream, &json!({"id":4,"op":"status"}));
    let mut reader = BufReader::new(stream);
    assert_eq!(recv(&mut reader)["ok"], true);
    assert_eq!(recv(&mut reader)["ok"], true);
    assert_eq!(recv(&mut reader)["ok"], true);
    let status = recv(&mut reader);
    assert_ne!(status["phase"], "paused", "{status}");
    assert!(status["paused_reason"].is_null(), "{status}");
}

#[test]
fn idle_releases_vectors() {
    let root = temp();
    let files = root.join("files");
    fs::create_dir_all(&files).unwrap();
    fs::write(files.join("notes.txt"), "harbour\n").unwrap();
    let cfg = katniss_panel_proto::Config {
        roots: vec![files.to_string_lossy().into_owned()],
        onboarded: false,
        index_dir: root.join("index").to_string_lossy().into_owned(),
        encoder_idle_seconds: 1,
        ..Default::default()
    };
    katniss_paneld::config_file::save(&root.join("config.toml"), &cfg).unwrap();
    index_note(&root);
    let d = start(root, &[]);
    let mut stream = connect(&d);
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    send(&mut stream, &json!({"id":2,"op":"panel_opened"}));
    send(&mut stream, &json!({"id":3,"op":"status"}));
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    assert_eq!(recv(&mut reader)["ok"], true);
    assert_eq!(recv(&mut reader)["ok"], true);
    let warm = recv(&mut reader);
    assert_eq!(warm["vectors_loaded"], true, "{warm}");
    thread::sleep(Duration::from_millis(1300));
    send(&mut stream, &json!({"id":4,"op":"status"}));
    let idle = loop {
        let v = recv(&mut reader);
        if v.get("id") == Some(&json!(4)) {
            break v;
        }
    };
    assert_eq!(idle["vectors_loaded"], false, "{idle}");
    let rss_kb = proc_rss_kb(d.child.id());
    assert!(rss_kb <= 120 * 1024, "idle RSS {rss_kb} kB exceeds 120 MB");
}

fn proc_rss_kb(pid: u32) -> u64 {
    fs::read_to_string(format!("/proc/{pid}/status"))
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with("VmRSS:"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(u64::MAX)
}

fn wait_idle(stream: &mut UnixStream, reader: &mut BufReader<UnixStream>, mut sid: u64) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        send(stream, &json!({"id": sid, "op": "status"}));
        let st = loop {
            let v = recv(reader);
            if v.get("id") == Some(&json!(sid)) {
                break v;
            }
        };
        if st["phase"].as_str() == Some("idle") {
            return;
        }
        sid += 1;
        thread::sleep(Duration::from_millis(50));
    }
}

fn search_until(stream: &mut UnixStream, reader: &mut BufReader<UnixStream>, q: &str, name: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut n = 200u64;
    let mut last = json!({});
    while Instant::now() < deadline {
        send(
            stream,
            &json!({"id":n,"op":"search","text":q,"mode":"keyword","prefix_last":false,"gen":n}),
        );
        last = loop {
            let v = recv(reader);
            if v.get("id") == Some(&json!(n)) {
                break v;
            }
        };
        if last["ok"] == true && groups_contain(&last, name) {
            return;
        }
        n += 1;
        thread::sleep(Duration::from_millis(200));
    }
    panic!("search {q:?} did not find {name}: {last}");
}

#[test]
fn overflow_signal_rescans() {
    let root = temp();
    let files = root.join("files");
    fs::create_dir_all(&files).unwrap();
    write_cfg(&root, true, std::slice::from_ref(&files));
    let d = start(root, &[]);
    let pid = d.child.id();
    let mut stream = connect(&d);
    stream
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    assert_eq!(recv(&mut reader)["ok"], true);
    wait_idle(&mut stream, &mut reader, 10);
    fs::write(files.join("overflow.txt"), "the overflow harbour note\n").unwrap();
    Command::new("kill")
        .args(["-USR1", &pid.to_string()])
        .status()
        .unwrap();
    search_until(&mut stream, &mut reader, "overflow harbour", "overflow.txt");
}

#[test]
fn suspend_resume_signal_syncs() {
    let root = temp();
    let files = root.join("files");
    fs::create_dir_all(&files).unwrap();
    write_cfg(&root, true, std::slice::from_ref(&files));
    let d = start(root, &[]);
    let pid = d.child.id();
    let mut stream = connect(&d);
    stream
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    assert_eq!(recv(&mut reader)["ok"], true);
    wait_idle(&mut stream, &mut reader, 10);
    Command::new("kill")
        .args(["-USR2", &pid.to_string()])
        .status()
        .unwrap();
    thread::sleep(Duration::from_millis(400));
    fs::write(files.join("woke.txt"), "the resumed harbour dock\n").unwrap();
    Command::new("kill")
        .args(["-USR2", &pid.to_string()])
        .status()
        .unwrap();
    search_until(&mut stream, &mut reader, "resumed harbour", "woke.txt");
}

#[test]
fn estimate_and_status_subscribe() {
    let root = temp();
    let files = root.join("files");
    fs::create_dir_all(&files).unwrap();
    fs::write(files.join("notes.txt"), "harbour\n").unwrap();
    write_cfg(&root, false, &[]);
    let d = start(root, &[]);
    let mut stream = connect(&d);
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    send(
        &mut stream,
        &json!({"id":2,"op":"subscribe","topics":["status"]}),
    );
    send(
        &mut stream,
        &json!({"id":3,"op":"estimate","paths":[files], "code": false}),
    );
    send(&mut stream, &json!({"id":4,"op":"model_status"}));
    send(&mut stream, &json!({"id":5,"op":"doctor"}));
    let mut reader = BufReader::new(stream);
    assert_eq!(recv(&mut reader)["ok"], true);
    let mut saw_status = false;
    let mut estimate = None;
    let mut model = None;
    let mut doctor = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && (estimate.is_none() || model.is_none() || doctor.is_none()) {
        let v = recv(&mut reader);
        if v.get("event") == Some(&json!("status")) {
            saw_status = true;
        }
        match v.get("id").and_then(Value::as_u64) {
            Some(3) => estimate = Some(v),
            Some(4) => model = Some(v),
            Some(5) => doctor = Some(v),
            _ => {}
        }
    }
    assert!(saw_status, "subscribe status snapshot");
    let estimate = estimate.expect("estimate");
    assert_eq!(estimate["ok"], true, "{estimate}");
    assert!(
        estimate["per_path"][0]["files"].as_u64().unwrap_or(0) >= 1,
        "{estimate}"
    );
    assert_eq!(model.expect("model")["ok"], true);
    let doctor = doctor.expect("doctor");
    assert_eq!(doctor["ok"], true, "{doctor}");
    let checks = doctor["checks"].as_array().cloned().unwrap_or_default();
    // Daemon/tools/disk/index must be healthy in this fixture. model/gpu/worker
    // FAIL or WARN on CI (no GGUFs, no vulkan-tools, no katniss-worker).
    for name in ["daemon", "tools", "disk", "index"] {
        let check = checks
            .iter()
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("missing {name} check in {checks:?}"));
        assert_ne!(check["status"], "FAIL", "{check}");
    }
}

/// Asks until a keyword search for `word` finds a file, or `secs` pass.
fn finds(
    stream: &mut UnixStream,
    reader: &mut BufReader<UnixStream>,
    word: &str,
    secs: u64,
    id: &mut u64,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        *id += 1;
        let n = *id;
        send(
            stream,
            &json!({"id":n,"op":"search","text":word,"mode":"keyword","prefix_last":false,"gen":n}),
        );
        let reply = loop {
            let v = recv(reader);
            if v.get("id") == Some(&json!(n)) {
                break v;
            }
        };
        let rows = reply["groups"]
            .as_array()
            .map(|g| {
                g.iter()
                    .map(|g| g["rows"].as_array().map_or(0, Vec::len))
                    .sum::<usize>()
            })
            .unwrap_or(0);
        if rows > 0 {
            return true;
        }
        thread::sleep(Duration::from_millis(150));
    }
    false
}

/// Pause stops the helper; Resume must start a new one that indexes what changed meanwhile
/// (live: after pause → helper exit → resume, no helper ever came back).
#[test]
fn resume_indexes_again_after_the_helper_stopped() {
    let root = temp();
    let files = root.join("files");
    fs::create_dir_all(&files).unwrap();
    fs::write(files.join("a.txt"), "the harbour meeting notes\n").unwrap();
    write_cfg(&root, true, std::slice::from_ref(&files));
    let d = start(root, &[]);
    let mut stream = connect(&d);
    stream
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    assert_eq!(recv(&mut reader)["ok"], true);
    let mut id = 10;
    assert!(
        finds(&mut stream, &mut reader, "harbour", 20, &mut id),
        "first pass"
    );
    send(&mut stream, &json!({"id":2,"op":"pause"}));
    // The helper stops between files and exits.
    thread::sleep(Duration::from_millis(2500));
    fs::write(files.join("b.txt"), "a zebra crossing near the station\n").unwrap();
    thread::sleep(Duration::from_millis(1200));
    send(&mut stream, &json!({"id":3,"op":"resume"}));
    assert!(
        finds(&mut stream, &mut reader, "zebra", 20, &mut id),
        "a helper must index again after resume"
    );
}

/// The helper must outlive the connection that asked for it: `PR_SET_PDEATHSIG` is per thread,
/// and a helper forked on a client's thread died when that client hung up.
#[test]
fn helper_outlives_the_connection_that_resumed_it() {
    let root = temp();
    let files = root.join("files");
    fs::create_dir_all(&files).unwrap();
    fs::write(files.join("a.txt"), "the harbour meeting notes\n").unwrap();
    write_cfg(&root, true, std::slice::from_ref(&files));
    let d = start(root, &[]);
    {
        let mut stream = connect(&d);
        stream
            .set_read_timeout(Some(Duration::from_secs(8)))
            .unwrap();
        send(
            &mut stream,
            &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
        );
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        assert_eq!(recv(&mut reader)["ok"], true);
        let mut id = 10;
        assert!(
            finds(&mut stream, &mut reader, "harbour", 20, &mut id),
            "first pass"
        );
        send(&mut stream, &json!({"id":2,"op":"pause"}));
        assert_eq!(recv(&mut reader)["ok"], true);
    }
    thread::sleep(Duration::from_millis(2500));
    // Nothing changed meanwhile: no watcher sync can start a helper from a lasting thread.
    {
        // A one-shot client, like `panel resume`: it hangs up right after the reply.
        let mut stream = connect(&d);
        stream
            .set_read_timeout(Some(Duration::from_secs(8)))
            .unwrap();
        send(
            &mut stream,
            &json!({"id":1,"op":"hello","protocol":2,"client":"cli","pid":1}),
        );
        send(&mut stream, &json!({"id":2,"op":"resume"}));
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        assert_eq!(recv(&mut reader)["ok"], true);
        assert_eq!(recv(&mut reader)["ok"], true);
    }
    // A helper forked on the client's thread got SIGTERM when that thread ended.
    thread::sleep(Duration::from_millis(1500));
    let mut d = d;
    let _ = d.child.kill();
    let _ = d.child.wait();
    let mut err = String::new();
    if let Some(mut stderr) = d.child.stderr.take() {
        let _ = stderr.read_to_string(&mut err);
    }
    assert!(
        !err.contains("helper ended by signal 15"),
        "the helper must outlive the connection that resumed it:\n{err}"
    );
}

/// A kind tab filters the list, but the tab counts are the query's unfiltered strong results.
/// `upstream/Sources/DigUpApp/SearchWindow.swift:311`.
#[test]
fn kind_filter_keeps_unfiltered_tab_counts() {
    let root = temp();
    let files = root.join("files");
    fs::create_dir_all(&files).unwrap();
    fs::write(files.join("a.txt"), "the harbour meeting notes\n").unwrap();
    write_cfg(&root, true, std::slice::from_ref(&files));
    let d = start(root, &[]);
    let mut stream = connect(&d);
    stream
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    assert_eq!(recv(&mut reader)["ok"], true);
    let mut id = 10;
    assert!(finds(&mut stream, &mut reader, "harbour", 20, &mut id));
    let ask = |stream: &mut UnixStream,
               reader: &mut BufReader<UnixStream>,
               n: u64,
               kinds: Value| {
        send(
            stream,
            &json!({"id":n,"op":"search","text":"harbour","mode":"keyword","prefix_last":false,"gen":n,"kinds":kinds}),
        );
        loop {
            let v = recv(reader);
            if v.get("id") == Some(&json!(n)) {
                return v;
            }
        }
    };
    let all = ask(&mut stream, &mut reader, 100, Value::Null);
    assert_eq!(all["counts"]["documents"], 1, "{all}");
    let images = ask(&mut stream, &mut reader, 101, json!(["image"]));
    assert_eq!(
        images["groups"].as_array().map(Vec::len),
        Some(0),
        "{images}"
    );
    assert_eq!(images["counts"]["documents"], 1, "{images}");
}

/// A code sync is the code pass's progress. It used to set `main` to 0/N, so the panel badge
/// and the bar read "Indexing 0%" for the whole code pass.
#[test]
fn code_sync_progress_is_not_main_progress() {
    let root = temp();
    let code = root.join("code");
    fs::create_dir_all(code.join("src")).unwrap();
    fs::write(
        code.join("src/route_validator.rs"),
        "pub fn route_validator(path: &str) -> bool {\n    path.starts_with('/')\n}\n",
    )
    .unwrap();
    let cfg = katniss_panel_proto::Config {
        roots: vec![],
        code_roots: vec![code.to_string_lossy().into_owned()],
        onboarded: true,
        index_dir: root.join("index").to_string_lossy().into_owned(),
        ..Default::default()
    };
    katniss_paneld::config_file::save(&root.join("config.toml"), &cfg).unwrap();
    let d = start(root, &[]);
    let mut stream = connect(&d);
    stream
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    send(
        &mut stream,
        &json!({"id":2,"op":"subscribe","topics":["status"]}),
    );
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut statuses = 0;
    let mut n = 100u64;
    let mut found = false;
    while Instant::now() < deadline && !found {
        n += 1;
        send(
            &mut stream,
            &json!({"id":n,"op":"search","text":"route_validator","mode":"keyword","code":true,"prefix_last":false,"gen":n}),
        );
        loop {
            let v = recv(&mut reader);
            if v["event"] == "status" {
                statuses += 1;
                assert_eq!(
                    v["main"]["total"], 0,
                    "code indexing reported as main progress: {v}"
                );
                continue;
            }
            if v.get("id") == Some(&json!(n)) {
                found = v["groups"].as_array().is_some_and(|g| !g.is_empty());
                break;
            }
        }
        thread::sleep(Duration::from_millis(150));
    }
    assert!(found, "the code file must be indexed");
    assert!(statuses > 0, "no status events seen");
}

/// systemd hands katniss-paneld its socket as fd 3 plus `LISTEN_*`. The daemon serves on it, but nothing
/// it starts (apps through `uwsm-app`, helpers) may see the variables or the descriptor: T3
/// Code's `cloudflared`, launched from Katniss, read `LISTEN_FDS=1` and died on "error inheriting
/// socket fd 3".
#[test]
fn socket_activation_does_not_leak_to_launched_apps() {
    let root = temp();
    desktop(
        &root.join("sys/applications"),
        "chromium.desktop",
        "Name=Chromium\nExec=chromium\n",
    );
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let log = root.join("launched.txt");
    for name in ["uwsm-app", "gtk-launch"] {
        let path = bin.join(name);
        // fd 3 is tested before the log is opened: the shell may reuse the lowest free fd for it.
        fs::write(
            &path,
            format!(
                "#!/bin/sh\nfd3=closed\n[ -e /proc/$$/fd/3 ] && fd3=open\n\
                 {{ echo \"args $*\"; echo \"fd3 $fd3\"; env | grep '^LISTEN_'; }} >> '{}'\n",
                log.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let listener = UnixListener::bind(root.join("activated.sock")).unwrap();
    let d = spawn_daemon(
        root.clone(),
        &[],
        &[
            ("PATH", path.as_str()),
            ("XDG_CURRENT_DESKTOP", "Hyprland"),
            ("XDG_SESSION_DESKTOP", ""),
            ("DESKTOP_SESSION", ""),
        ],
        Some(&listener),
    );
    let mut stream = connect(&d);
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let hello = recv(&mut reader);
    assert_eq!(hello["id"], 1, "served on the activated socket: {hello}");
    send(
        &mut stream,
        &json!({"id":2,"op":"app_launch","app_id":"chromium"}),
    );
    assert_eq!(recv(&mut reader)["ok"], true);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !fs::read_to_string(&log)
        .unwrap_or_default()
        .contains("fd3 ")
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(20));
    }
    let launched = fs::read_to_string(&log).unwrap_or_default();
    assert!(launched.contains("fd3 closed"), "fd 3 leaked: {launched:?}");
    assert!(
        !launched.contains("LISTEN_"),
        "LISTEN_* leaked to the app: {launched:?}"
    );
}

/// Helpers of this daemon's index alive right now (pids), from /proc.
fn helpers_of(index: &Path) -> Vec<u32> {
    let mark = index.to_string_lossy().into_owned();
    fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| {
                let c = String::from_utf8_lossy(&c).replace('\0', " ");
                c.contains("index-service") && c.contains(&mark)
            })
        })
        .collect()
}

/// A helper that ends while a sync is owed is replaced by one helper that katniss-paneld keeps track of.
/// It says "exit" and then (its reader thread) "exited": "exit" started the replacement and
/// "exited" forgot it (and tried a second start: "not starting the helper: one is starting", 378
/// times in a day on the live machine). The forgotten helper ran on, and the next sync started
/// another beside it: two helpers on one index.
#[test]
fn a_helper_that_ends_with_a_sync_owed_is_replaced_by_exactly_one() {
    let root = temp();
    let files = root.join("files");
    let more = root.join("more");
    fs::create_dir_all(&files).unwrap();
    fs::create_dir_all(&more).unwrap();
    fs::write(files.join("a.txt"), "the harbour meeting notes\n").unwrap();
    fs::write(more.join("b.txt"), "a zebra crossing near the station\n").unwrap();
    write_cfg(&root, true, std::slice::from_ref(&files));
    let index = root.join("index");
    // A long linger keeps the first helper running until the change of folders stops it.
    let d = start_with(root, &[], &[("KATNISS_PANEL_LINGER", "30")]);
    let mut stream = connect(&d);
    stream
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    assert_eq!(recv(&mut reader)["ok"], true);
    let mut id = 10;
    assert!(
        finds(&mut stream, &mut reader, "harbour", 20, &mut id),
        "first pass"
    );
    // A change of folders stops the running helper and owes a sync: the helper that replaces it
    // must be the only one.
    let roots = [files.to_string_lossy(), more.to_string_lossy()];
    send(
        &mut stream,
        &json!({"id":2,"op":"config_set","patch":{"roots": roots}}),
    );
    let mut seen = std::collections::HashSet::new();
    let mut most = 0;
    let mut watch = |secs: u64| {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline {
            let alive = helpers_of(&index);
            most = most.max(alive.len());
            seen.extend(alive);
            thread::sleep(Duration::from_millis(20));
        }
    };
    watch(6);
    assert!(
        finds(&mut stream, &mut reader, "zebra", 20, &mut id),
        "the new folder is indexed"
    );
    // The replacement lingers (30 s) and katniss-paneld knows it: a new file reaches it at once.
    fs::write(files.join("c.txt"), "a lighthouse keeper's log\n").unwrap();
    send(&mut stream, &json!({"id":3,"op":"sync","code":false}));
    let found = finds(&mut stream, &mut reader, "lighthouse", 10, &mut id);
    watch(1);
    assert!(found, "a sync after the replacement started was lost");
    assert_eq!(most, 1, "two helpers ran at once: {seen:?}");
    // The stopped one (if still seen) and its single replacement.
    assert!(seen.len() <= 2, "helpers started: {seen:?}");
}

/// What the panel's badge reads (`status.code`) during a code pass: shown only once the pass has
/// had files to embed for 2 s, its `done` never going back when a file saved mid-pass joins it,
/// and not at all for a single saved file the lingering helper embeds at once.
#[test]
fn code_progress_is_cumulative_and_only_shown_for_real_work() {
    let root = temp();
    let code = root.join("code");
    fs::create_dir_all(code.join("src")).unwrap();
    for i in 0..50 {
        fs::write(
            code.join(format!("src/m{i:02}.rs")),
            format!("pub fn handler_{i}(x: u32) -> u32 {{ x + {i} }}\n"),
        )
        .unwrap();
    }
    let cfg = katniss_panel_proto::Config {
        roots: vec![],
        code_roots: vec![code.to_string_lossy().into_owned()],
        onboarded: true,
        index_dir: root.join("index").to_string_lossy().into_owned(),
        ..Default::default()
    };
    katniss_paneld::config_file::save(&root.join("config.toml"), &cfg).unwrap();
    let started = Instant::now();
    let d = start_with(
        root,
        &[],
        &[
            ("KATNISS_PANEL_FAKE_DELAY_MS", "80"),
            ("KATNISS_PANEL_LINGER", "30"),
        ],
    );
    let mut stream = connect(&d);
    stream
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    send(
        &mut stream,
        &json!({"id":1,"op":"hello","protocol":2,"client":"test","pid":1}),
    );
    send(
        &mut stream,
        &json!({"id":2,"op":"subscribe","topics":["status"]}),
    );
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut shown: Vec<(Duration, u64, u64)> = Vec::new();
    let mut added = false;
    let deadline = Instant::now() + Duration::from_secs(40);
    // The pass: 50 files, 5 more saved once it is under way.
    while Instant::now() < deadline {
        let v = recv(&mut reader);
        if v["event"] != "status" {
            continue;
        }
        let (done, total) = (
            v["code"]["done"].as_u64().unwrap(),
            v["code"]["total"].as_u64().unwrap(),
        );
        if total > 0 {
            shown.push((started.elapsed(), done, total));
            if done >= 10 && !added {
                for i in 0..5 {
                    fs::write(
                        code.join(format!("src/new{i}.rs")),
                        format!("pub fn fresh_{i}() {{}}\n"),
                    )
                    .unwrap();
                }
                send(&mut stream, &json!({"id":3,"op":"sync","code":true}));
                added = true;
            }
        } else if added && v["phase"] == "idle" {
            break;
        }
    }
    assert!(added, "the pass never showed: {shown:?}");
    assert!(
        shown[0].0 >= CODE_BADGE_AFTER_TEST,
        "shown {:?} after start",
        shown[0].0
    );
    for pair in shown.windows(2) {
        assert!(pair[1].1 >= pair[0].1, "done went back: {pair:?}");
        assert!(pair[1].2 >= pair[0].2, "total went back: {pair:?}");
    }
    assert!(
        shown.iter().any(|s| s.2 == 55),
        "the saved files joined the pass: {shown:?}"
    );
    // The helper lingers; one saved file is embedded within the 2 s: no badge.
    fs::write(
        code.join("src/m00.rs"),
        "pub fn handler_0(x: u32) -> u32 { x + 100 }\n",
    )
    .unwrap();
    send(&mut stream, &json!({"id":4,"op":"sync","code":true}));
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        let Ok(v) = (|| -> Result<Value, ()> {
            let mut line = String::new();
            reader.read_line(&mut line).map_err(|_| ())?;
            serde_json::from_str(line.trim()).map_err(|_| ())
        })() else {
            break;
        };
        if v["event"] == "status" {
            assert_eq!(v["code"]["total"], 0, "a single saved file showed: {v}");
        }
    }
}

const CODE_BADGE_AFTER_TEST: Duration = Duration::from_secs(2);
