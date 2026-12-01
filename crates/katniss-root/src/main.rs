//! `katniss-root <action> …`: run as root through the sudoers drop-in. See the library for what it accepts; everything else
//! exits 2 with the reason.

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let action = match katniss_root::parse(&args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("katniss-root: refused: {e}");
            return ExitCode::from(2);
        }
    };
    // A time zone must be a real one.
    if let katniss_root::Action::Timezone(tz) = &action {
        if !std::path::Path::new("/usr/share/zoneinfo")
            .join(tz)
            .is_file()
        {
            eprintln!("katniss-root: refused: {tz} isn't a time zone on this machine");
            return ExitCode::from(2);
        }
    }
    // Who asked, for the system journal.
    let who = std::env::var("SUDO_USER").unwrap_or_else(|_| "?".into());
    let _ = Command::new("/usr/bin/logger")
        .args(["-t", "katniss-root", &format!("{who}: {}", action.words())])
        .status();
    let argv = action.argv();
    match Command::new(&argv[0])
        .args(&argv[1..])
        .env_clear()
        .env("PATH", "/usr/bin")
        .env("LC_ALL", "C")
        .status()
    {
        Ok(s) => ExitCode::from(s.code().unwrap_or(1).clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("katniss-root: {}: {e}", argv[0]);
            ExitCode::from(127)
        }
    }
}
