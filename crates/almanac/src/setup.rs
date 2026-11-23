//! `almanac setup trowel` (PLAN A5): registers Almanac as a managed Trowel extension by writing
//! `~/.config/trowel/extensions/almanac.toml`. That is another program's config directory, so the command
//! says what it will write, asks, and keeps a `.bak.almanac-<timestamp>` of any file it replaces.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use almanac_core::paths::Paths;

pub fn extension_file(paths: &Paths) -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map_or_else(|| paths.home.join(".config"), PathBuf::from);
    base.join("trowel/extensions/almanac.toml")
}

/// The managed-extension file: Trowel runs `exec` itself and restarts it (1 s, 5 s, 30 s).
pub fn extension_toml(exe: &std::path::Path) -> String {
    format!(
        "# Written by `almanac setup trowel`. Remove this file to take Almanac out of Trowel.\nexec = [\"{}\", \"trowel-ext\"]\nautostart = true\n",
        exe.display()
    )
}

pub fn trowel(paths: &Paths, yes: bool) -> anyhow::Result<ExitCode> {
    let file = extension_file(paths);
    let exe = std::env::current_exe()?;
    let want = extension_toml(&exe);
    let have = std::fs::read_to_string(&file).ok();
    if have.as_deref() == Some(want.as_str()) {
        println!("{} is already set up.", file.display());
        return Ok(ExitCode::SUCCESS);
    }
    println!("This writes {}:\n\n{want}", file.display());
    if let Some(old) = &have {
        println!("It replaces the file that is there now (a backup is kept):\n\n{old}");
    }
    if !yes {
        print!("Go ahead? [y/N] ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !answer.trim().eq_ignore_ascii_case("y") {
            println!("Nothing was written.");
            return Ok(ExitCode::FAILURE);
        }
    }
    if have.is_some() {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let bak = file.with_extension(format!("toml.bak.almanac-{ts}"));
        std::fs::copy(&file, &bak)?;
        println!("Backup: {}", bak.display());
    }
    std::fs::create_dir_all(file.parent().expect("has a parent"))?;
    std::fs::write(&file, want)?;
    println!(
        "Written. Trowel starts Almanac as an extension the next time it starts \
         (`systemctl --user restart troweld`), or from Settings → Extensions."
    );
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_runs_the_extension_by_absolute_path_and_autostarts() {
        let t = extension_toml(std::path::Path::new("/home/u/.local/bin/almanac"));
        assert!(t.contains("exec = [\"/home/u/.local/bin/almanac\", \"trowel-ext\"]"));
        assert!(t.contains("autostart = true"));
        // It is valid TOML with the keys Trowel reads.
        let v: toml::Value = toml::from_str(&t).unwrap();
        assert_eq!(v["exec"][1].as_str(), Some("trowel-ext"));
        assert_eq!(v["autostart"].as_bool(), Some(true));
    }
}
