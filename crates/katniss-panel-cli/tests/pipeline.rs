use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn panel() -> Command {
    Command::new(env!("CARGO_BIN_EXE_katniss-panel"))
}

fn temp() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "katniss-panel-cli-pipe-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(dir.join("files")).unwrap();
    dir
}

#[test]
fn index_then_keyword_search() {
    let root = temp();
    let files = root.join("files");
    let index = root.join("index");
    std::fs::write(
        files.join("notes.txt"),
        "the harbour meeting notes from the village library\n",
    )
    .unwrap();
    let out = panel()
        .args([
            "index",
            files.to_str().unwrap(),
            "--index",
            index.to_str().unwrap(),
            "--fake",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "index: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let status = panel()
        .args(["status", "--index", index.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(status.status.success());
    let body: serde_json::Value = serde_json::from_slice(&status.stdout).unwrap();
    assert!(body["vectors"].as_i64().unwrap() >= 1);
    let search = panel()
        .args([
            "search",
            "harbour",
            "--index",
            index.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(search.status.success());
    let hits: serde_json::Value = serde_json::from_slice(&search.stdout).unwrap();
    assert!(
        hits.as_array()
            .unwrap()
            .iter()
            .any(|h| { h["path"].as_str().unwrap_or("").ends_with("notes.txt") }),
        "{hits}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn index_service_sync_and_idle() {
    let root = temp();
    let files = root.join("files");
    let index = root.join("index");
    std::fs::write(files.join("a.txt"), "the river garden morning letter\n").unwrap();
    let mut child = panel()
        .args([
            "index-service",
            files.to_str().unwrap(),
            "--index",
            index.to_str().unwrap(),
            "--fake",
            "--backfill",
            "--linger",
            "0.2",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take().unwrap();
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"event\":\"sync\""), "{stdout}");
    assert!(stdout.contains("\"event\":\"exit\""), "{stdout}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn touch_one_file_reports_changed() {
    let root = temp();
    let files = root.join("files");
    let index = root.join("index");
    std::fs::write(
        files.join("keep.txt"),
        "the library summer village lantern\n",
    )
    .unwrap();
    std::fs::write(
        files.join("edit.txt"),
        "the harbour kitchen mountain station\n",
    )
    .unwrap();
    assert!(panel()
        .args([
            "index",
            files.to_str().unwrap(),
            "--index",
            index.to_str().unwrap(),
            "--fake",
        ])
        .status()
        .unwrap()
        .success());
    std::fs::write(
        files.join("edit.txt"),
        "the harbour kitchen mountain station meadow extra\n",
    )
    .unwrap();
    let mut child = panel()
        .args([
            "index-service",
            files.to_str().unwrap(),
            "--index",
            index.to_str().unwrap(),
            "--fake",
            "--linger",
            "0.1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let _ = writeln!(stdin, "sync");
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("\"changed\":1") || stdout.contains("\"changed\": 1"),
        "{stdout}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn eval_reports_recall_and_fold() {
    let root = temp();
    let files = root.join("files");
    let index = root.join("index");
    std::fs::write(
        files.join("notes.txt"),
        "the harbour meeting notes from the village library\n",
    )
    .unwrap();
    assert!(panel()
        .args([
            "index",
            files.to_str().unwrap(),
            "--index",
            index.to_str().unwrap(),
            "--fake",
        ])
        .status()
        .unwrap()
        .success());
    let eval = root.join("eval.json");
    std::fs::write(
        &eval,
        serde_json::json!({
            "base": files,
            "queries": [
                {"q": "harbour village library", "expect": ["notes.txt"], "tag": "doc"}
            ]
        })
        .to_string(),
    )
    .unwrap();
    let out = panel()
        .args([
            "eval",
            eval.to_str().unwrap(),
            "--index",
            index.to_str().unwrap(),
            "--json",
            "--fake",
            "--bench",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["n"], 1);
    assert!((body["tags"]["ALL"]["r@1"].as_f64().unwrap() - 1.0).abs() < 1e-9);
    assert_eq!(body["fold"]["expected_folded"], 0);
    assert!(body["bench"]["search_s"].as_f64().is_some());
    let _ = std::fs::remove_dir_all(root);
}

/// A file saved while the code pass runs joins the pass: the code sync it asks for yields the
/// run at a batch boundary, and the pass goes on from where it was. `pass_done` only grows (by
/// one per file), `pass_total` is never below it, and the pass ends with every file, the new ones
/// included. Before, each yield started the count over (`done`/`total` from 0: the panel's badge
/// sat near 0 %).
#[test]
fn a_code_sync_mid_pass_adds_to_the_pass() {
    use std::io::{BufRead, BufReader};
    let root = temp();
    let code = root.join("code");
    let index = root.join("index");
    std::fs::create_dir_all(code.join("src")).unwrap();
    for i in 0..60 {
        std::fs::write(
            code.join(format!("src/m{i:02}.rs")),
            format!("pub fn handler_{i}(x: u32) -> u32 {{ x + {i} }}\n"),
        )
        .unwrap();
    }
    let mut child = panel()
        .args([
            "index-service",
            "--index",
            index.to_str().unwrap(),
            "--fake",
            "--backfill",
            "--linger",
            "0.2",
            "--new-limit",
            "10",
            "--code-root",
            code.to_str().unwrap(),
        ])
        .env("KATNISS_PANEL_FAKE_DELAY_MS", "60")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let out = BufReader::new(child.stdout.take().unwrap());
    let mut files = 0;
    let mut last_done = 0u64;
    let mut most_total = 0u64;
    let mut synced_mid_pass = false;
    let mut sent = false;
    for line in out.lines() {
        let v: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        match v["event"].as_str() {
            Some("file") if v["code"] == true => {
                files += 1;
                let done = v["pass_done"].as_u64().expect("pass_done");
                let total = v["pass_total"].as_u64().expect("pass_total");
                assert_eq!(done, last_done + 1, "the pass went back: {v}");
                assert!(total >= done && total <= 65, "{v}");
                last_done = done;
                most_total = most_total.max(total);
                if files == 5 && !sent {
                    for i in 0..5 {
                        std::fs::write(
                            code.join(format!("src/new{i}.rs")),
                            format!("pub fn fresh_{i}() {{}}\n"),
                        )
                        .unwrap();
                    }
                    writeln!(stdin, "sync code").unwrap();
                    stdin.flush().unwrap();
                    sent = true;
                }
            }
            Some("sync") if v["code"] == true && sent && v["added"] == 5 => {
                synced_mid_pass = last_done < 60;
            }
            Some("idle") => {
                drop(stdin);
                break;
            }
            _ => {}
        }
    }
    let _ = child.wait();
    assert!(synced_mid_pass, "the sync came after the pass");
    assert_eq!((files, last_done, most_total), (65, 65, 65));
    let _ = std::fs::remove_dir_all(root);
}

/// Storage hygiene: after a pass that wrote many rows, the helper checkpoints the index's WAL
/// when it goes idle, so the `-wal` file is truncated instead of staying as big as the burst.
#[test]
fn the_wal_is_truncated_when_a_busy_helper_goes_idle() {
    use std::io::{BufRead, BufReader, Read};
    let root = temp();
    let code = root.join("code");
    let index = root.join("index");
    std::fs::create_dir_all(code.join("src")).unwrap();
    for i in 0..520 {
        std::fs::write(
            code.join(format!("src/m{i:03}.rs")),
            format!("pub fn handler_{i}(x: u32) -> u32 {{ x + {i} }}\n"),
        )
        .unwrap();
    }
    let mut child = panel()
        .args([
            "index-service",
            "--index",
            index.to_str().unwrap(),
            "--fake",
            "--backfill",
            "--linger",
            "0.2",
            "--code-root",
            code.to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take().unwrap();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let v: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        if v["event"] == "idle" {
            break;
        }
    }
    let wal = index.join("code.sqlite-wal");
    let size = wal.metadata().map(|m| m.len()).unwrap_or(0);
    drop(stdin);
    let _ = child.wait();
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert_eq!(size, 0, "WAL at idle: {size} bytes; stderr: {err}");
    assert!(err.contains("rows changed in"), "{err}");
    let _ = std::fs::remove_dir_all(root);
}
