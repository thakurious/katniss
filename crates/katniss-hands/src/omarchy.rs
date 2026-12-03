//! Omarchy's commands (D83). Omarchy describes every command itself: `omarchy commands --all --json` lists each with its
//! route ("theme set"), summary, arguments, examples and whether it needs root, read from the scripts' own `# omarchy:`
//! comments. So nothing is copied here: the list is read from the machine and read again whenever Omarchy changes
//! (a new package version, a command added or removed), and a command nobody has classified yet still works: it is
//! `Unknown`, which is a preview the person confirms, until a rule below names it. Pure: the catalog comes in as text.

use std::path::Path;

use serde_json::Value;

use crate::shell::Reach;

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    /// "theme set" (what follows `omarchy`).
    pub route: String,
    /// "omarchy-theme-set".
    pub binary: String,
    pub group: String,
    pub summary: String,
    pub args: String,
    pub examples: Vec<String>,
    pub aliases: Vec<String>,
    pub requires_sudo: bool,
    pub hidden: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Catalog {
    pub commands: Vec<Command>,
    /// What the catalog was read from: when this changes on disk, it is read again.
    pub stamp: String,
}

pub fn parse(json_text: &str, stamp: &str) -> Option<Catalog> {
    let v: Value = serde_json::from_str(json_text).ok()?;
    let list = v["commands"].as_array()?;
    let s = |c: &Value, k: &str| c[k].as_str().unwrap_or("").to_string();
    let commands: Vec<Command> = list
        .iter()
        .filter_map(|c| {
            let route = s(c, "route").trim_start_matches("omarchy ").to_string();
            let binary = s(c, "binary");
            if route.is_empty() || binary.is_empty() {
                return None;
            }
            Some(Command {
                route,
                binary,
                group: s(c, "group"),
                summary: s(c, "summary"),
                args: s(c, "args"),
                examples: c["examples"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.as_str().map(String::from))
                    .collect(),
                aliases: c["aliases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| {
                        e.as_str()
                            .map(|a| a.trim_start_matches("omarchy ").to_string())
                    })
                    .collect(),
                requires_sudo: c["requires_sudo"].as_bool().unwrap_or(false),
                hidden: c["hidden"].as_bool().unwrap_or(false),
            })
        })
        .collect();
    if commands.is_empty() {
        return None;
    }
    Some(Catalog {
        commands,
        stamp: stamp.to_string(),
    })
}

/// A cheap fingerprint of what Omarchy has installed: the command folder's and the dispatcher's modification times and the
/// version file. A new Omarchy version, a command added or removed or an edited script changes it.
pub fn stamp_of(bin_dir: &Path, version_file: &Path) -> String {
    let mtime = |p: &Path| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos())
    };
    let version = std::fs::read_to_string(version_file).unwrap_or_default();
    format!(
        "{}:{}:{}",
        mtime(bin_dir),
        mtime(&bin_dir.join("omarchy")),
        version.trim()
    )
}

fn norm(s: &str) -> String {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

impl Catalog {
    /// A command by what was said: "theme set", "omarchy theme set", "theme-set", "omarchy-theme-set" or an alias.
    pub fn get(&self, said: &str) -> Option<&Command> {
        let n = norm(said);
        let n = n.strip_prefix("omarchy ").unwrap_or(&n).to_string();
        self.commands.iter().find(|c| {
            norm(&c.route) == n
                || norm(&c.binary).strip_prefix("omarchy ") == Some(n.as_str())
                || c.aliases.iter().any(|a| norm(a) == n)
        })
    }

    /// The commands that match the words, best first: every word must be in the route, group or summary.
    pub fn search(&self, words: &str, limit: usize) -> Vec<&Command> {
        let want: Vec<String> = norm(words)
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(String::from)
            .collect();
        if want.is_empty() {
            return Vec::new();
        }
        let mut scored: Vec<(u32, &Command)> = self
            .commands
            .iter()
            .filter_map(|c| {
                let route = norm(&c.route);
                let group = norm(&c.group);
                let summary = norm(&c.summary);
                let mut score = 0u32;
                for w in &want {
                    if route.split(' ').any(|r| r == w) {
                        score += 4;
                    } else if route.contains(w.as_str()) || group.contains(w.as_str()) {
                        score += 3;
                    } else if summary.contains(w.as_str()) {
                        score += 1;
                    } else {
                        return None;
                    }
                }
                // Visible commands before hidden (internal) ones.
                Some((score * 2 + u32::from(!c.hidden), c))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.route.cmp(&b.1.route)));
        scored.into_iter().take(limit).map(|(_, c)| c).collect()
    }

    pub fn groups(&self) -> Vec<(String, usize)> {
        let mut g: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for c in self.commands.iter().filter(|c| !c.hidden) {
            *g.entry(c.group.clone()).or_default() += 1;
        }
        g.into_iter().collect()
    }
}

fn starts(b: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| b == *p || b.starts_with(p))
}

/// What running this command can reach, from its name (the rules read the part after `omarchy-`). First match wins; a
/// command no rule names is `Unknown`, so a newly added command asks the person once instead of being refused or run blind.
pub fn classify(c: &Command) -> (Reach, String) {
    let b = c.binary.trim_start_matches("omarchy-");
    // What could leave the laptop unbootable, lose data or change who may use root: not something she does.
    if starts(
        b,
        &[
            "system-factory-reset",
            "setup-direct-boot",
            "boot-direct",
            "drive-password",
            "hibernation-remove",
            "reinstall",
            "provision",
            "migrate",
            "refresh-limine",
            "refresh-sddm",
            "refresh-plymouth",
            "refresh-pacman",
            "update-boot",
            "update-firmware",
            "upgrade-to",
            "lifecycle",
            "windows-vm",
            "sudo-passwordless",
            "setup-security-",
            "remove-security-",
            "apply-",
            "n1x",
            "kernel",
            "plymouth-set",
            "plymouth-reset",
            "snapshot",
            "tui-remove-all",
            "webapp-remove-all",
        ],
    ) {
        return (
            Reach::Never,
            format!(
                "{} could leave the laptop unbootable or unsafe to use, or lose data: that is for you to run",
                c.route
            ),
        );
    }
    if c.requires_sudo {
        return (Reach::Root, format!("{} needs root", c.route));
    }
    if starts(
        b,
        &[
            "refresh-",
            "remove-",
            "theme-remove",
            "webapp-remove",
            "tui-remove",
            "plugin-remove",
            "agent-account-remove",
            "pkg-remove",
            "pkg-drop",
            "hyprland-window-close-all",
        ],
    ) {
        return (
            Reach::Delete,
            format!(
                "{} removes software or resets a configuration to its default",
                c.route
            ),
        );
    }
    if starts(
        b,
        &["restart-", "system-lock", "system-lid", "update-restart"],
    ) {
        return (
            Reach::Process,
            format!("{} restarts something or ends what you are doing", c.route),
        );
    }
    if matches!(
        b,
        "update-available" | "update-status" | "update-analyze-logs" | "update-confirm"
    ) {
        return (Reach::Read, "reads".into());
    }
    if starts(
        b,
        &[
            "install-",
            "pkg-add",
            "pkg-install",
            "pkg-aur-add",
            "pkg-aur-install",
            "plugin-add",
            "plugin-clone",
            "plugin-update",
            "theme-install",
            "tui-install",
            "webapp-install",
            "games-retro-install",
            "mise-install",
            "update",
            "channel-set",
            "hook-install",
            "setup-",
            "dev-install",
        ],
    ) {
        return (
            Reach::Install,
            format!(
                "{} installs or updates software, or changes how the system is set up",
                c.route
            ),
        );
    }
    if starts(
        b,
        &[
            "agent-account-list",
            "agent-account-state",
            "agent-account-home",
            "agent-usage-",
        ],
    ) {
        return (Reach::Read, "reads".into());
    }
    if starts(b, &["tailscale-", "menu-share", "agent-account-"]) {
        return (
            Reach::Outside,
            format!(
                "{} reaches other people, other devices or your sign-ins",
                c.route
            ),
        );
    }
    // Output that is a secret, or that types into another window: always a yes.
    if starts(
        b,
        &[
            "network-password",
            "network-qr",
            "clipboard-paste",
            "agent-account-exec",
        ],
    ) {
        return (
            Reach::Unknown,
            format!("{} shows a secret or types into another window", c.route),
        );
    }
    let last = b.rsplit('-').next().unwrap_or("");
    if matches!(
        last,
        "list"
            | "current"
            | "status"
            | "present"
            | "missing"
            | "state"
            | "stats"
            | "dir"
            | "version"
            | "info"
            | "available"
            | "catalog"
            | "check"
            | "validate"
            | "colors"
            | "accessible"
            | "availability"
            | "speedtest"
            | "sink"
    ) || starts(
        b,
        &[
            "hw-",
            "battery-",
            "version",
            "cmd-",
            "monitor-state",
            "network-status",
            "network-band",
            "network-wifi-connected",
            "network-captive-portal",
            "power-present",
            "sleep-disabled",
            "weather-",
            "git-url-check",
            "drive-info",
            "capture-webcam-list",
            "ascii",
            "font-cjk",
        ],
    ) {
        return (Reach::Read, "reads".into());
    }
    if starts(
        b,
        &[
            "toggle",
            "theme-",
            "font-",
            "brightness-",
            "audio-",
            "bluetooth-",
            "capture-",
            "notification-",
            "osd",
            "show-",
            "hyprland-",
            "launch-",
            "menu",
            "powerprofiles-",
            "display-",
            "dock",
            "bar",
            "clipboard-",
            "default-",
            "input-method",
            "dictation",
            "reminder",
            "screensaver",
            "branding-",
            "dns",
            "language",
            "network-",
            "voxtype-",
            "webapp-handler",
            "webapp-window",
            "transcode",
            "crash-",
            "agent-crash",
            "agent-prompt",
            "agent",
            "plugin-enable",
            "plugin-disable",
            "mise-default-tools",
            "system-wake",
            "system-sleep",
            "system-stats",
            "shell",
            "done",
            "i18n",
            "input",
            "locale",
            "file-select",
            "monitor",
            "hook",
            "keyboard",
            "idle",
        ],
    ) {
        return (Reach::Write, "changes a setting or opens something".into());
    }
    (
        Reach::Unknown,
        format!("{} is a command I haven't classified yet", c.route),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const CATALOG: &str = r#"{"ok":true,"commands":[
 {"route":"omarchy theme set","binary":"omarchy-theme-set","group":"theme","name":"set","summary":"Apply an Omarchy theme","requires_sudo":false,"hidden":false,"args":"<theme-name>","examples":["omarchy theme set \"Tokyo Night\""],"aliases":[]},
 {"route":"omarchy theme list","binary":"omarchy-theme-list","group":"theme","name":"list","summary":"List available themes","requires_sudo":false,"hidden":false,"args":"","examples":[],"aliases":[]},
 {"route":"omarchy toggle nightlight","binary":"omarchy-toggle-nightlight","group":"toggle","name":"nightlight","summary":"Toggle the night light","requires_sudo":false,"hidden":false,"args":"","examples":[],"aliases":["omarchy nightlight"]},
 {"route":"omarchy restart wifi","binary":"omarchy-restart-wifi","group":"restart","name":"wifi","summary":"Restart Wi-Fi","requires_sudo":false,"hidden":false,"args":"","examples":[],"aliases":[]},
 {"route":"omarchy update","binary":"omarchy-update","group":"update","name":"","summary":"Update Omarchy and system packages","requires_sudo":true,"hidden":false,"args":"","examples":[],"aliases":[]},
 {"route":"omarchy pkg install","binary":"omarchy-pkg-install","group":"pkg","name":"install","summary":"Install packages","requires_sudo":false,"hidden":false,"args":"<pkg>","examples":[],"aliases":[]},
 {"route":"omarchy system factory reset","binary":"omarchy-system-factory-reset","group":"setup","name":"","summary":"Wipe the system","requires_sudo":true,"hidden":false,"args":"","examples":[],"aliases":[]},
 {"route":"omarchy refresh hyprland","binary":"omarchy-refresh-hyprland","group":"refresh","name":"hyprland","summary":"Reset Hyprland config to defaults","requires_sudo":false,"hidden":false,"args":"","examples":[],"aliases":[]},
 {"route":"omarchy hyprland window close all","binary":"omarchy-hyprland-window-close-all","group":"hyprland","name":"window close all","summary":"Close every window","requires_sudo":false,"hidden":false,"args":"","examples":[],"aliases":[]},
 {"route":"omarchy hyprland window pop","binary":"omarchy-hyprland-window-pop","group":"hyprland","name":"window pop","summary":"Pop a tile out to stay fixed","requires_sudo":false,"hidden":false,"args":"[width height x y]","examples":[],"aliases":[]},
 {"route":"omarchy network password","binary":"omarchy-network-password","group":"network","name":"password","summary":"Show the Wi-Fi password","requires_sudo":false,"hidden":false,"args":"","examples":[],"aliases":[]},
 {"route":"omarchy frobnicate widget","binary":"omarchy-frobnicate-widget","group":"frobnicate","name":"widget","summary":"A command added in some later Omarchy","requires_sudo":false,"hidden":false,"args":"","examples":[],"aliases":[]},
 {"route":"omarchy battery status","binary":"omarchy-battery-status","group":"battery","name":"status","summary":"Battery level","requires_sudo":false,"hidden":false,"args":"","examples":[],"aliases":[]}
]}"#;

    fn cat() -> Catalog {
        parse(CATALOG, "s1").unwrap()
    }

    #[test]
    fn a_command_is_found_by_what_was_said_in_any_of_its_spellings() {
        let c = cat();
        for said in [
            "theme set",
            "omarchy theme set",
            "theme-set",
            "omarchy-theme-set",
            "Theme  Set",
        ] {
            assert_eq!(
                c.get(said).map(|x| x.binary.as_str()),
                Some("omarchy-theme-set"),
                "{said}"
            );
        }
        assert_eq!(
            c.get("nightlight").unwrap().route,
            "toggle nightlight",
            "an alias"
        );
        assert!(c.get("theme").is_none());
        assert!(c.get("rm -rf").is_none());
    }

    #[test]
    fn search_ranks_the_route_over_the_summary_and_needs_every_word() {
        let c = cat();
        let hits = c.search("night light", 5);
        assert_eq!(hits[0].route, "toggle nightlight");
        assert_eq!(
            c.search("theme", 5)
                .iter()
                .filter(|h| h.group == "theme")
                .count(),
            2
        );
        assert!(c.search("theme wifi", 5).is_empty());
        assert!(c.search("", 5).is_empty());
        assert_eq!(c.groups().iter().find(|(g, _)| g == "theme").unwrap().1, 2);
    }

    #[test]
    fn reaches_follow_the_name_and_an_unnamed_command_asks() {
        let c = cat();
        let reach = |r: &str| classify(c.get(r).unwrap()).0;
        assert_eq!(reach("theme list"), Reach::Read);
        assert_eq!(reach("battery status"), Reach::Read);
        assert_eq!(reach("theme set"), Reach::Write);
        assert_eq!(reach("nightlight"), Reach::Write);
        assert_eq!(reach("hyprland window pop"), Reach::Write);
        assert_eq!(reach("restart wifi"), Reach::Process);
        assert_eq!(reach("pkg install"), Reach::Install);
        assert_eq!(reach("refresh hyprland"), Reach::Delete);
        assert_eq!(reach("hyprland window close all"), Reach::Delete);
        assert_eq!(reach("network password"), Reach::Unknown);
        // Needs root: the sudo action's job; a factory reset is never hers.
        assert_eq!(reach("update"), Reach::Root);
        assert_eq!(reach("system factory reset"), Reach::Never);
        // A command added in a later Omarchy works the day it appears, after one yes.
        assert_eq!(reach("frobnicate widget"), Reach::Unknown);
    }

    #[test]
    fn a_change_on_disk_is_noticed_and_a_catalog_with_no_commands_is_refused() {
        let dir = std::env::temp_dir().join(format!("katniss-omarchy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("omarchy"), "#!/bin/sh").unwrap();
        let version = dir.join("version");
        std::fs::write(&version, "4.5.0\n").unwrap();
        let a = stamp_of(&dir, &version);
        assert_eq!(
            a,
            stamp_of(&dir, &version),
            "nothing changed, nothing re-read"
        );
        std::fs::write(&version, "4.6.0\n").unwrap();
        assert_ne!(a, stamp_of(&dir, &version), "a new version is noticed");
        std::fs::write(dir.join("omarchy-new-thing"), "#!/bin/sh").unwrap();
        let b = stamp_of(&dir, &version);
        assert_ne!(a, b);
        assert!(parse(r#"{"ok":true,"commands":[]}"#, "x").is_none());
        assert!(parse("not json", "x").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Audit against the Omarchy installed here (`cargo test -p katniss-hands omarchy::tests::audit -- --ignored --nocapture`):
    /// prints each reach with its commands, so an unclassified or wrongly classified command is seen.
    #[test]
    #[ignore = "reads the real Omarchy"]
    fn audit_the_installed_catalog() {
        let out = std::process::Command::new("omarchy")
            .args(["commands", "--all", "--json"])
            .output()
            .expect("omarchy");
        let c = parse(&String::from_utf8_lossy(&out.stdout), "audit").expect("a catalog");
        let mut by: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        for cmd in &c.commands {
            by.entry(format!("{:?}", classify(cmd).0))
                .or_default()
                .push(cmd.route.clone());
        }
        for (k, v) in &by {
            println!("{k} ({}): {}", v.len(), v.join(" | "));
        }
    }
}
