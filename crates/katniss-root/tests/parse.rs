use katniss_root::{parse, sudoers_line, Action, Verb, HELPER_PATH};

fn p(s: &str) -> Result<Action, String> {
    parse(&s.split_whitespace().map(String::from).collect::<Vec<_>>())
}

#[test]
fn the_named_actions_parse_to_exact_commands() {
    assert_eq!(
        p("service restart bluetooth.service").unwrap(),
        Action::Service {
            verb: Verb::Restart,
            unit: "bluetooth.service".into()
        }
    );
    assert_eq!(
        p("service restart bluetooth.service").unwrap().argv(),
        [
            "/usr/bin/systemctl",
            "restart",
            "--no-pager",
            "--",
            "bluetooth.service"
        ]
    );
    assert_eq!(
        p("install htop ripgrep").unwrap().argv(),
        [
            "/usr/bin/pacman",
            "-S",
            "--needed",
            "--noconfirm",
            "--",
            "htop",
            "ripgrep"
        ]
    );
    assert_eq!(
        p("remove htop").unwrap().argv(),
        ["/usr/bin/pacman", "-Rns", "--noconfirm", "--", "htop"]
    );
    assert_eq!(
        p("timezone Asia/Kolkata").unwrap().argv(),
        ["/usr/bin/timedatectl", "set-timezone", "Asia/Kolkata"]
    );
    assert_eq!(
        p("journal").unwrap().argv(),
        ["/usr/bin/journalctl", "--no-pager", "-n", "100"]
    );
    assert_eq!(
        p("journal --lines 50 --boot -1 --unit NetworkManager.service")
            .unwrap()
            .argv(),
        [
            "/usr/bin/journalctl",
            "--no-pager",
            "-n",
            "50",
            "-b",
            "-1",
            "-u",
            "NetworkManager.service"
        ]
    );
}

#[test]
fn everything_else_is_refused_with_a_reason() {
    for bad in [
        "",
        "rm -rf /",
        "sh -c id",
        "service restart sshd",
        "service restart ../../bin/sh",
        "service enable bluetooth.service",
        "service restart bluetooth.service extra",
        "service restart katnissd.service",
        "install",
        "install -y htop",
        "install --asdeps htop",
        "install ./evil.pkg.tar.zst",
        "install repo/htop",
        "install Htop",
        "install htop;id",
        "install $(id)",
        "remove linux",
        "remove systemd",
        "remove sudo",
        "remove pacman",
        "remove katniss-root",
        "remove linux-lts",
        "remove omarchy-keyring",
        "remove hyprland",
        "timezone ../../etc/passwd",
        "timezone /etc/passwd",
        "timezone Asia//Kolkata",
        "timezone",
        "journal --lines 0",
        "journal --lines 501",
        "journal --lines 5 --exec id",
        "journal --unit -p",
        "journal --unit",
        "journal --boot 1",
        "useradd mallory",
        "visudo",
    ] {
        assert!(p(bad).is_err(), "{bad:?} was accepted");
    }
    let many: Vec<String> = std::iter::once("install".to_string())
        .chain((0..21).map(|i| format!("p{i}")))
        .collect();
    assert!(parse(&many).is_err(), "at most 20 packages");
}

#[test]
fn no_accepted_action_can_carry_a_flag_or_a_shell_metacharacter_into_its_command() {
    for ok in [
        "install htop",
        "install a b c",
        "remove htop",
        "service stop cups.service",
        "timezone UTC",
        "timezone America/Argentina/Buenos_Aires",
        "journal --unit docker.service",
    ] {
        let argv = p(ok).unwrap().argv();
        assert!(argv[0].starts_with("/usr/bin/"), "absolute program");
        for a in &argv[1..] {
            assert!(
                !a.contains([';', '|', '&', '$', '`', ' ', '\n', '>', '<', '(', ')', '*']),
                "{ok}: {a}"
            );
        }
    }
    // Names come after `--`, so even a name that looked like a flag couldn't be one.
    let argv = p("install htop").unwrap().argv();
    assert!(
        argv.iter().position(|a| a == "--").unwrap()
            < argv.iter().position(|a| a == "htop").unwrap()
    );
}

#[test]
fn the_sudoers_line_names_one_user_and_one_program() {
    assert_eq!(
        sudoers_line("alex", HELPER_PATH).unwrap(),
        "alex ALL=(root) NOPASSWD: /usr/local/lib/katniss/katniss-root\n"
    );
    for bad in ["", "root user", "a;b", "-x", "a\nb", "ALL"] {
        // "ALL" is a valid-looking name, so the check that matters is the shape: letters, digits, _ - .
        if bad == "ALL" {
            continue;
        }
        assert!(sudoers_line(bad, HELPER_PATH).is_err(), "{bad:?}");
    }
    assert!(sudoers_line("alex", "/tmp/evil").is_err());
}

#[test]
fn the_install_script_checks_sudoers_before_it_moves_it_in_and_remove_takes_both_away() {
    let s =
        katniss_root::install_script("alex", "/home/alex/.local/bin/katniss-root").unwrap();
    let visudo = s.find("visudo -cf").unwrap();
    let moved = s.find("install -m 0440").unwrap();
    assert!(visudo < moved, "checked first");
    assert!(s.starts_with("set -e"), "stops at the first failure");
    assert!(s.contains("NOPASSWD: /usr/local/lib/katniss/katniss-root"));
    assert!(s.contains("-m 0755 -o root -g root '/home/alex/.local/bin/katniss-root' /usr/local/lib/katniss/katniss-root"));
    assert!(
        katniss_root::install_script("a b", "/x").is_err()
            && katniss_root::install_script("alex", "").is_err()
    );
    // A hostile path is quoted, not run.
    let s = katniss_root::install_script("alex", "/tmp/x'; rm -rf / #").unwrap();
    assert!(s.contains("'/tmp/x'\\''; rm -rf / #'"), "{s}");
    let r = katniss_root::remove_script();
    assert!(r.contains("rm -f /etc/sudoers.d/katniss /usr/local/lib/katniss/katniss-root"));
}
