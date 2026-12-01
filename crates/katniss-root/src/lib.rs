//! What the root helper will do (`docs/SELF-CARE.md` §10.5). A request is a typed action from a closed list; [`parse`] checks
//! every argument again (the helper trusts nothing the daemon sent), and [`Action::argv`] is the exact command run, with
//! absolute paths and no shell. Anything not named here is refused.

/// Units that may be started, stopped, restarted or looked at.
pub const UNITS: &[&str] = &[
    "bluetooth.service",
    "NetworkManager.service",
    "cups.service",
    "docker.service",
    "systemd-resolved.service",
    "tailscaled.service",
    "iwd.service",
    "sshd.service",
    "avahi-daemon.service",
    "fstrim.service",
    "reflector.service",
];

/// Packages that are never removed: the base system, the session, the boot, and Katniss.
pub const KEEP_PACKAGES: &[&str] = &[
    "base",
    "filesystem",
    "glibc",
    "bash",
    "coreutils",
    "pacman",
    "sudo",
    "systemd",
    "systemd-libs",
    "linux",
    "linux-firmware",
    "grub",
    "efibootmgr",
    "mkinitcpio",
    "hyprland",
    "uwsm",
    "networkmanager",
    "polkit",
    "util-linux",
    "openssh",
    "shadow",
    "pam",
    "dbus",
    "gcc-libs",
    "iptables",
    "cryptsetup",
    "lvm2",
    "dosfstools",
    "e2fsprogs",
    "ghostty",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Service {
        verb: Verb,
        unit: String,
    },
    Install(Vec<String>),
    Remove(Vec<String>),
    Timezone(String),
    Journal {
        lines: u32,
        boot: Option<i32>,
        unit: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Start,
    Stop,
    Restart,
    Status,
}

impl Verb {
    pub fn word(self) -> &'static str {
        match self {
            Verb::Start => "start",
            Verb::Stop => "stop",
            Verb::Restart => "restart",
            Verb::Status => "status",
        }
    }
}

fn package_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with(['-', '.', '+'])
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "@._+-".contains(c))
}

fn zone_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 40
        && !s.contains("..")
        && s.split('/').count() <= 3
        && s.split('/').all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_+-".contains(c))
        })
}

fn unit_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && !s.starts_with(['-', '.'])
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "@:._-".contains(c))
}

/// Parses the helper's own argv (after the program name).
pub fn parse(args: &[String]) -> Result<Action, String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["service", verb, unit] => {
            let verb = match *verb {
                "start" => Verb::Start,
                "stop" => Verb::Stop,
                "restart" => Verb::Restart,
                "status" => Verb::Status,
                v => {
                    return Err(format!(
                        "{v:?} isn't a service action: start, stop, restart or status"
                    ))
                }
            };
            if !UNITS.contains(unit) {
                return Err(format!("{unit:?} isn't a unit I may touch"));
            }
            Ok(Action::Service {
                verb,
                unit: (*unit).to_string(),
            })
        }
        [kind @ ("install" | "remove"), names @ ..] if !names.is_empty() => {
            if names.len() > 20 {
                return Err("at most 20 packages at once".into());
            }
            for n in names {
                if !package_name(n) {
                    return Err(format!("{n:?} isn't a package name"));
                }
                if *kind == "remove"
                    && (KEEP_PACKAGES.contains(n)
                        || n.starts_with("katniss")
                        || n.starts_with("linux")
                        || n.starts_with("omarchy"))
                {
                    return Err(format!(
                        "{n} is part of the system or of Katniss and is never removed here"
                    ));
                }
            }
            let v: Vec<String> = names.iter().map(|s| (*s).to_string()).collect();
            Ok(if *kind == "install" {
                Action::Install(v)
            } else {
                Action::Remove(v)
            })
        }
        ["timezone", tz] if zone_ok(tz) => Ok(Action::Timezone((*tz).to_string())),
        ["timezone", tz] => Err(format!("{tz:?} isn't a time zone name")),
        ["journal", rest @ ..] => {
            let (mut lines, mut boot, mut unit) = (100u32, None, None);
            let mut it = rest.iter();
            while let Some(flag) = it.next() {
                let val = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
                match *flag {
                    "--lines" => {
                        lines = val
                            .parse::<u32>()
                            .ok()
                            .filter(|n| (1..=500).contains(n))
                            .ok_or("--lines is 1 to 500")?
                    }
                    "--boot" => {
                        boot = Some(
                            val.parse::<i32>()
                                .ok()
                                .filter(|n| (-20..=0).contains(n))
                                .ok_or("--boot is 0 (this boot) down to -20")?,
                        )
                    }
                    "--unit" => {
                        if !unit_ok(val) {
                            return Err(format!("{val:?} isn't a unit name"));
                        }
                        unit = Some((*val).to_string());
                    }
                    f => return Err(format!("{f:?} isn't a journal option")),
                }
            }
            Ok(Action::Journal { lines, boot, unit })
        }
        [] => Err("say what to do: service, install, remove, timezone or journal".into()),
        [first, ..] => Err(format!("{first:?} isn't something I do")),
    }
}

impl Action {
    /// The command run: absolute program, no shell, and `--` before any name so a name can't be a flag.
    pub fn argv(&self) -> Vec<String> {
        let s = |x: &str| x.to_string();
        match self {
            Action::Service { verb, unit } => vec![
                s("/usr/bin/systemctl"),
                s(verb.word()),
                s("--no-pager"),
                s("--"),
                unit.clone(),
            ],
            Action::Install(n) => [
                vec![
                    s("/usr/bin/pacman"),
                    s("-S"),
                    s("--needed"),
                    s("--noconfirm"),
                    s("--"),
                ],
                n.clone(),
            ]
            .concat(),
            Action::Remove(n) => [
                vec![s("/usr/bin/pacman"), s("-Rns"), s("--noconfirm"), s("--")],
                n.clone(),
            ]
            .concat(),
            Action::Timezone(tz) => vec![s("/usr/bin/timedatectl"), s("set-timezone"), tz.clone()],
            Action::Journal { lines, boot, unit } => {
                let mut v = vec![
                    s("/usr/bin/journalctl"),
                    s("--no-pager"),
                    s("-n"),
                    lines.to_string(),
                ];
                if let Some(b) = boot {
                    v.push(s("-b"));
                    v.push(b.to_string());
                }
                if let Some(u) = unit {
                    v.push(s("-u"));
                    v.push(u.clone());
                }
                v
            }
        }
    }

    /// Words for the log and the preview.
    pub fn words(&self) -> String {
        match self {
            Action::Service { verb, unit } => format!("{} {unit}", verb.word()),
            Action::Install(n) => format!("install {}", n.join(", ")),
            Action::Remove(n) => format!("remove {}", n.join(", ")),
            Action::Timezone(t) => format!("set the time zone to {t}"),
            Action::Journal { lines, unit, .. } => format!(
                "read the last {lines} journal lines{}",
                unit.as_ref().map_or(String::new(), |u| format!(" of {u}"))
            ),
        }
    }
}

/// The sudoers drop-in: this user, this one program, no password. Nothing else.
pub fn sudoers_line(user: &str, helper: &str) -> Result<String, String> {
    if user.is_empty()
        || !user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
        || user.starts_with('-')
    {
        return Err(format!("{user:?} isn't a user name"));
    }
    if helper != HELPER_PATH {
        return Err("the helper lives at one fixed path".into());
    }
    Ok(format!("{user} ALL=(root) NOPASSWD: {helper}\n"))
}

pub const HELPER_PATH: &str = "/usr/local/lib/katniss/katniss-root";
pub const SUDOERS_PATH: &str = "/etc/sudoers.d/katniss";

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The one-time install, as a script for `pkexec sh -c`: the helper root-owned in its folder, and the sudoers drop-in,
/// checked with `visudo -cf` before it is moved in (a broken sudoers file locks sudo for everyone).
pub fn install_script(user: &str, helper_src: &str) -> Result<String, String> {
    let line = sudoers_line(user, HELPER_PATH)?;
    if helper_src.is_empty() || helper_src.contains('\n') {
        return Err("the helper to install isn't a path".into());
    }
    Ok(format!(
        "set -e\n\
         install -d -m 0755 -o root -g root /usr/local/lib/katniss\n\
         install -m 0755 -o root -g root {src} {helper}\n\
         tmp=$(mktemp)\n\
         printf '%s\\n' {line} > \"$tmp\"\n\
         visudo -cf \"$tmp\"\n\
         install -m 0440 -o root -g root \"$tmp\" {sudoers}\n\
         rm -f \"$tmp\"\n\
         echo installed\n",
        src = sh_quote(helper_src),
        helper = HELPER_PATH,
        line = sh_quote(line.trim_end()),
        sudoers = SUDOERS_PATH,
    ))
}

/// Takes both away again.
pub fn remove_script() -> String {
    format!("set -e\nrm -f {SUDOERS_PATH} {HELPER_PATH}\nrmdir /usr/local/lib/katniss 2>/dev/null || true\necho removed\n")
}
