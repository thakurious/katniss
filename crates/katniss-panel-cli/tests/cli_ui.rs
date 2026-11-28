use std::fs;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Mock {
    child: std::process::Child,
    socket: PathBuf,
    dir: PathBuf,
}

impl Drop for Mock {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.socket);
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn spawn_mock() -> Mock {
    let dir = std::env::temp_dir().join(format!("katniss-panel-cli-ui-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("katniss-paneld.sock");
    let panel = PathBuf::from(env!("CARGO_BIN_EXE_katniss-panel"));
    let paneld = panel.with_file_name("katniss-paneld");
    assert!(
        paneld.exists(),
        "katniss-paneld missing at {}; run cargo test --workspace",
        paneld.display()
    );
    let child = Command::new(&paneld)
        .args(["--mock", "--socket"])
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn katniss-paneld --mock");
    let mock = Mock { child, socket, dir };
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if UnixStream::connect(&mock.socket).is_ok() {
            return mock;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    panic!("mock socket never appeared");
}

#[test]
fn portal_pick_folder_is_a_subcommand() {
    let bin = env!("CARGO_BIN_EXE_katniss-panel");
    let out = Command::new(bin)
        .args(["portal-pick-folder", "--help"])
        .output()
        .expect("run katniss-panel");
    assert!(out.status.success(), "{:?}", out);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("folder") || text.contains("portal"), "{text}");
}

#[test]
fn debug_and_autostart_are_documented() {
    let bin = env!("CARGO_BIN_EXE_katniss-panel");
    let help = Command::new(bin).arg("--help").output().unwrap();
    let text = String::from_utf8_lossy(&help.stdout);
    assert!(text.contains("debug"), "{text}");
    assert!(text.contains("autostart"), "{text}");
    let trace = Command::new(bin)
        .args(["debug", "ui-trace", "--help"])
        .output()
        .unwrap();
    assert!(trace.status.success());
}

#[test]
fn autostart_status_is_readonly() {
    let bin = env!("CARGO_BIN_EXE_katniss-panel");
    let out = Command::new(bin)
        .args(["autostart", "status"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out);
}

#[test]
fn ui_trace_against_mock_meets_ipc_budgets() {
    let mock = spawn_mock();
    let bin = env!("CARGO_BIN_EXE_katniss-panel");
    let out = Command::new(bin)
        .args([
            "debug",
            "ui-trace",
            "--json",
            "--socket",
            mock.socket.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "ui-trace failed: status={:?} stdout={stdout} stderr={stderr}",
        out.status
    );
    let rows: serde_json::Value = serde_json::from_str(&stdout).expect(&stdout);
    for row in rows.as_array().unwrap() {
        assert_eq!(row["ok"], true, "{row}");
    }
}

#[test]
fn setup_no_enable_writes_plugin_and_units() {
    let root = std::env::temp_dir().join(format!(
        "katniss-panel-setup-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join(".config/hypr")).unwrap();
    fs::write(root.join(".config/hypr/bindings.lua"), "-- personal\n").unwrap();
    let fake_worker = root.join("fake-worker");
    fs::write(&fake_worker, "#!/bin/true\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut p = fs::metadata(&fake_worker).unwrap().permissions();
        p.set_mode(0o755);
        fs::set_permissions(&fake_worker, p).unwrap();
    }
    let tree = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tree = tree.canonicalize().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_katniss-panel"));
    cmd.args(["setup", "--no-enable", "--from-tree"])
        .arg(&tree)
        .env("HOME", &root)
        .env("XDG_CONFIG_HOME", root.join(".config"))
        .env("XDG_DATA_HOME", root.join(".local/share"))
        .env("KATNISS_PANEL_BIN_DIR", root.join(".local/bin"))
        .env("KATNISS_PANEL_WORKER", &fake_worker);
    let out = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "setup failed: {stdout}{stderr}");
    let plugin = root.join(".config/omarchy/plugins/io.github.thakurious.katniss");
    assert!(
        plugin.exists() || plugin.symlink_metadata().is_ok(),
        "{plugin:?}"
    );
    let unit =
        fs::read_to_string(root.join(".config/systemd/user/katniss-paneld.service")).unwrap();
    assert!(unit.contains("katniss-paneld"), "{unit}");
    let lua = fs::read_to_string(root.join(".config/hypr/katniss-panel.lua")).unwrap();
    assert!(lua.contains("SUPER + D"), "{lua}");
    let bind = fs::read_to_string(root.join(".config/hypr/bindings.lua")).unwrap();
    assert!(bind.contains("hypr.katniss-panel"), "{bind}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn setup_and_uninstall_are_documented() {
    let bin = env!("CARGO_BIN_EXE_katniss-panel");
    let help = Command::new(bin).arg("--help").output().unwrap();
    let text = String::from_utf8_lossy(&help.stdout);
    assert!(text.contains("setup"), "{text}");
    assert!(text.contains("uninstall"), "{text}");
}
