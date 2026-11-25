//! `almanac setup mcp` (A8.2): shows what registering Almanac's MCP server in each agent would change and, only with
//! `--apply --agent <name>`, does it after asking, with a `.bak.almanac-<timestamp>` of the file first. These are
//! other programs' configs: nothing is touched unless you name the agent.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use almanac_core::paths::Paths;
use serde_json::{json, Value};

pub const AGENTS: &[&str] = &["claude", "codex", "cursor", "opencode"];

/// The `almanac` to run: the installed one in `~/.local/bin` when it exists (it survives rebuilds), else this one.
pub fn exe(paths: &Paths) -> PathBuf {
    let installed = paths.home.join(".local/bin/almanac");
    if installed.exists() {
        installed
    } else {
        std::env::current_exe().unwrap_or(installed)
    }
}

/// The file an agent keeps its servers in.
pub fn config_file(paths: &Paths, agent: &str) -> PathBuf {
    match agent {
        "claude" => std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|d| !d.is_empty())
            .map_or_else(
                || paths.home.join(".claude.json"),
                |d| PathBuf::from(d).join(".claude.json"),
            ),
        "codex" => paths.home.join(".codex/config.toml"),
        "cursor" => paths.home.join(".cursor/mcp.json"),
        _ => paths.home.join(".config/opencode/opencode.json"),
    }
}

/// `text` (a JSON file) with Almanac's server added under `parent` (`mcpServers`, or opencode's own layout); `None` when
/// it is already registered with this command.
pub fn json_with_server(text: &str, agent: &str, exe: &Path) -> anyhow::Result<Option<String>> {
    let mut root: Value = if text.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(text)?
    };
    let (entry, path): (Value, Vec<&str>) = match agent {
        "cursor" => (json!({"command": exe, "args": ["mcp"]}), vec!["mcpServers"]),
        _ => {
            // opencode lists servers under `mcp`; some configs nest them one more level (`mcp.servers`): follow what is there.
            let nested = root["mcp"]["servers"].is_object();
            (
                json!({"type": "local", "command": [exe, "mcp"], "enabled": true}),
                if nested {
                    vec!["mcp", "servers"]
                } else {
                    vec!["mcp"]
                },
            )
        }
    };
    let mut cur = &mut root;
    for k in path {
        if !cur[k].is_object() {
            cur[k] = json!({});
        }
        cur = &mut cur[k];
    }
    if cur.get("almanac") == Some(&entry) {
        return Ok(None);
    }
    cur["almanac"] = entry;
    Ok(Some(serde_json::to_string_pretty(&root)? + "\n"))
}

/// `config.toml` of Codex with `[mcp_servers.almanac]` added; `None` when it is there with this command.
pub fn codex_with_server(text: &str, exe: &Path) -> Option<String> {
    let block = format!(
        "[mcp_servers.almanac]\ncommand = \"{}\"\nargs = [\"mcp\"]\n",
        exe.display()
    );
    if text.contains(&block) {
        return None;
    }
    let mut out = text.trim_end_matches('\n').to_string();
    if text.contains("[mcp_servers.almanac]") {
        // Another command is registered: leave the person's edit alone and say so in the caller.
        return None;
    }
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(&block);
    Some(out)
}

fn backup(file: &Path) -> anyhow::Result<Option<PathBuf>> {
    if !file.exists() {
        return Ok(None);
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let bak = PathBuf::from(format!("{}.bak.almanac-{ts}", file.display()));
    std::fs::copy(file, &bak)?;
    Ok(Some(bak))
}

fn describe(paths: &Paths, agent: &str) -> String {
    let (exe, file) = (exe(paths), config_file(paths, agent));
    match agent {
        "claude" => format!(
            "claude: `claude mcp add --scope user almanac -- {} mcp` (changes {})",
            exe.display(),
            file.display()
        ),
        "codex" => format!("codex: adds [mcp_servers.almanac] to {}", file.display()),
        "cursor" => format!("cursor: adds mcpServers.almanac to {}", file.display()),
        _ => format!("opencode: adds the almanac server to {}", file.display()),
    }
}

pub fn run(paths: &Paths, agent: Option<&str>, apply: bool, yes: bool) -> anyhow::Result<ExitCode> {
    let exe = exe(paths);
    let Some(agent) = agent else {
        println!(
            "Almanac's MCP server is `{} mcp` (stdio). Any MCP client can run that command.\n",
            exe.display()
        );
        for a in AGENTS {
            println!("  {}", describe(paths, a));
        }
        println!("\nNothing was changed. To register one: almanac setup mcp --agent <name> --apply   (it asks first and backs the file up)");
        return Ok(ExitCode::SUCCESS);
    };
    anyhow::ensure!(
        AGENTS.contains(&agent),
        "unknown agent {agent:?}: one of {}",
        AGENTS.join(", ")
    );
    println!("{}", describe(paths, agent));
    if !apply {
        println!("Nothing was changed (add --apply to do it).");
        return Ok(ExitCode::SUCCESS);
    }
    let file = config_file(paths, agent);
    if !yes {
        print!("Go ahead? [y/N] ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !answer.trim().eq_ignore_ascii_case("y") {
            println!("Nothing was changed.");
            return Ok(ExitCode::FAILURE);
        }
    }
    if agent == "claude" {
        let bak = backup(&file)?;
        let status = std::process::Command::new("claude")
            .args(["mcp", "add", "--scope", "user", "almanac", "--"])
            .arg(&exe)
            .arg("mcp")
            .status()?;
        anyhow::ensure!(status.success(), "`claude mcp add` failed");
        println!(
            "Registered. Backup: {}\nRevert: claude mcp remove --scope user almanac",
            bak.map_or("(there was no file)".into(), |b| b.display().to_string())
        );
        return Ok(ExitCode::SUCCESS);
    }
    let have = std::fs::read_to_string(&file).unwrap_or_default();
    let new = if agent == "codex" {
        match codex_with_server(&have, &exe) {
            Some(n) => Some(n),
            None if have.contains("[mcp_servers.almanac]") => {
                println!(
                    "{} already registers an almanac server; it is left as it is.",
                    file.display()
                );
                None
            }
            None => None,
        }
    } else {
        json_with_server(&have, agent, &exe)?
    };
    let Some(new) = new else {
        println!("Already registered.");
        return Ok(ExitCode::SUCCESS);
    };
    let bak = backup(&file)?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&file, new)?;
    println!(
        "Registered in {}. Backup: {}\nRevert: put the backup back, or delete the `almanac` entry.",
        file.display(),
        bak.map_or("(there was no file)".into(), |b| b.display().to_string())
    );
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_and_opencode_entries_are_added_once_beside_the_others() {
        let exe = Path::new("/home/u/.local/bin/almanac");
        let cursor = r#"{"mcpServers": {"jira": {"command": "uv"}}}"#;
        let new = json_with_server(cursor, "cursor", exe).unwrap().unwrap();
        let v: Value = serde_json::from_str(&new).unwrap();
        assert_eq!(v["mcpServers"]["almanac"]["args"], json!(["mcp"]));
        assert_eq!(v["mcpServers"]["jira"]["command"], "uv", "the others stay");
        assert!(
            json_with_server(&new, "cursor", exe).unwrap().is_none(),
            "idempotent"
        );
        // opencode's nested layout is followed, a flat one too, and an empty file works.
        let nested = r#"{"mcp": {"servers": {"jira": {}}}, "other": 1}"#;
        let v: Value =
            serde_json::from_str(&json_with_server(nested, "opencode", exe).unwrap().unwrap())
                .unwrap();
        assert_eq!(
            v["mcp"]["servers"]["almanac"]["command"],
            json!([exe, "mcp"])
        );
        assert_eq!(v["other"], 1);
        let v: Value = serde_json::from_str(
            &json_with_server(r#"{"mcp": {}}"#, "opencode", exe)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(v["mcp"]["almanac"]["type"], "local");
        assert!(json_with_server("", "cursor", exe).unwrap().is_some());
        assert!(
            json_with_server("not json", "cursor", exe).is_err(),
            "a broken file is not overwritten"
        );
    }

    #[test]
    fn codex_gets_a_toml_table_once_and_a_different_one_is_left_alone() {
        let exe = Path::new("/bin/almanac");
        let new = codex_with_server("model = \"x\"\n", exe).unwrap();
        assert!(
            new.starts_with("model = \"x\"\n\n[mcp_servers.almanac]\ncommand = \"/bin/almanac\"")
        );
        assert!(codex_with_server(&new, exe).is_none());
        assert!(codex_with_server("[mcp_servers.almanac]\ncommand = \"/other\"\n", exe).is_none());
        assert_eq!(
            codex_with_server("", exe).unwrap(),
            "[mcp_servers.almanac]\ncommand = \"/bin/almanac\"\nargs = [\"mcp\"]\n"
        );
    }
}
