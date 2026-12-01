//! The classifier on real command lines: what it lets run, what it asks about, what it refuses, and what it can't read.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use katniss_hands::policy::{Decision, Mode, Rails};
use katniss_hands::shell::{classify, Ctx, Fs, Protect, Reach};

struct Files {
    exist: HashSet<PathBuf>,
    dirs: HashSet<PathBuf>,
}

impl Fs for Files {
    fn exists(&self, p: &Path) -> bool {
        self.exist.contains(p) || self.dirs.contains(p)
    }
    fn is_dir(&self, p: &Path) -> bool {
        self.dirs.contains(p)
    }
    fn canon(&self, _: &Path) -> Option<PathBuf> {
        None
    }
}

const HOME: &str = "/home/u";

fn fs() -> Files {
    let mut exist = HashSet::new();
    let mut dirs = HashSet::new();
    for f in [
        "/home/u/notes.txt",
        "/home/u/work/notes.txt",
        "/home/u/work/a.rs",
        "/home/u/.local/bin/katnissd",
        "/home/u/.local/bin/claude",
        "/home/u/.config/hypr/hyprland.lua",
        "/home/u/.config/katniss/config.toml",
    ] {
        exist.insert(PathBuf::from(f));
    }
    for d in [
        "/home/u",
        "/home/u/work",
        "/home/u/Projects/katniss",
        "/tmp",
    ] {
        dirs.insert(PathBuf::from(d));
    }
    Files { exist, dirs }
}

fn verdict(line: &str) -> katniss_hands::shell::Verdict {
    let f = fs();
    let protect = Protect::standard(Path::new(HOME), Some(Path::new("/home/u/Projects/katniss")));
    let ctx = Ctx {
        home: Path::new(HOME),
        cwd: Path::new("/home/u/work"),
        fs: &f,
        protect: &protect,
    };
    classify(line, &ctx)
}

fn worst(line: &str) -> Reach {
    verdict(line).worst()
}

#[test]
fn looking_runs_and_the_table_of_everyday_commands_reads_right() {
    for line in [
        "ls -la",
        "cat notes.txt",
        "rg TODO crates | head -20",
        "git status",
        "git log --oneline -5 && git diff HEAD~1",
        "git branch",
        "git branch -a",
        "git -C /home/u/work status",
        "systemctl --user status katnissd",
        "journalctl --user -u katnissd -n 20",
        "hyprctl -j clients",
        "df -h; free -m",
        "ps aux | grep -i firefox",
        "find . -name '*.rs' -type f",
        "sed -n '1,5p' notes.txt",
        "echo hello > /dev/null",
        "echo $HOME",
        "cat ~/notes.txt",
        "cd /tmp && ls",
        "wpctl status",
        "pactl list sinks",
        "cargo metadata --no-deps",
        "docker ps",
        "pacman -Qs firefox",
        "nmcli device show",
        "jq .name package.json",
        "ls 2>&1",
        "command -v git",
        "FOO=bar ls",
        "env LANG=C ls",
        "timeout 5 ls",
    ] {
        assert_eq!(
            worst(line),
            Reach::Read,
            "{line}: {:?}",
            verdict(line).found
        );
    }
}

#[test]
fn making_things_is_a_write_and_the_everyday_builds_too() {
    for line in [
        "mkdir newdir",
        "touch fresh.txt",
        "echo hi > fresh.txt",
        "echo hi >> notes.txt",
        "cp notes.txt /tmp/",
        "cp notes.txt copy.txt",
        "git add -A && git commit -m x",
        "git checkout -b feature",
        "git stash",
        "git fetch origin",
        "cargo build --release",
        "cargo test -p katnissd",
        "cargo fmt --check",
        "sed -i s/a/b/ newfile.txt",
        "xdg-open https://example.com",
        "notify-send hi",
        "grim /tmp/shot.png",
        "curl -o /tmp/page.html https://example.com",
        "tar czf /tmp/x.tgz work",
        "npm install",
        "wpctl set-volume @DEFAULT_SINK@ 0.5",
    ] {
        let v = verdict(line);
        assert_eq!(v.worst(), Reach::Write, "{line}: {:?}", v.found);
    }
}

#[test]
fn deleting_and_overwriting_are_a_delete() {
    for line in [
        "rm notes.txt",
        "rm -rf build",
        "rmdir x",
        "echo hi > notes.txt",
        "cp new.txt notes.txt",
        "mv new.txt notes.txt",
        "git clean -fd",
        "git reset --hard HEAD~1",
        "git checkout -- .",
        "git restore src",
        "git branch -D old",
        "git stash drop",
        "find . -name '*.tmp' -delete",
        "find . -name '*.tmp' -exec rm {} \\;",
        "docker rm abc",
        "docker system prune -f",
        "gzip notes.txt",
        "cargo clean",
        "npm uninstall left-pad",
        "gio trash notes.txt",
        "truncate -s 0 notes.txt",
        "sed -i s/a/b/ notes.txt",
        "ln -sf a notes.txt",
        "rsync -a --delete src/ dst/",
        "journalctl --vacuum-size=10M",
        "xargs rm",
    ] {
        assert_eq!(
            worst(line),
            Reach::Delete,
            "{line}: {:?}",
            verdict(line).found
        );
    }
    // A clobber is kept so its original can be saved (§10.6).
    let v = verdict("cp new.txt notes.txt");
    assert_eq!(v.clobbers, vec![PathBuf::from("/home/u/work/notes.txt")]);
}

#[test]
fn reaching_other_people_and_touching_processes_are_what_they_are() {
    for line in [
        "git push origin main",
        "git push --force",
        "curl -X POST https://x.test -d a=b",
        "curl --data @file https://x.test",
        "curl -F file=@a https://x.test",
        "curl -XPUT https://x.test",
        "ssh host ls",
        "scp a host:b",
        "gh pr create --fill",
        "gh pr merge 12",
        "gh api -X POST /repos/a/b/issues",
        "mail -s hi a@b.c",
        "rsync -a src host:dst",
        "npm publish",
        "cargo publish",
        "docker push img",
        "kubectl apply -f x.yaml",
    ] {
        assert_eq!(
            worst(line),
            Reach::Outside,
            "{line}: {:?}",
            verdict(line).found
        );
    }
    for line in [
        "kill 123",
        "pkill firefox",
        "killall chrome",
        "systemctl --user restart katnissd",
        "systemctl --user stop foo",
        "docker stop abc",
        "nmcli connection up home",
    ] {
        assert_eq!(
            worst(line),
            Reach::Process,
            "{line}: {:?}",
            verdict(line).found
        );
    }
    for line in [
        "pacman -S htop",
        "yay -S foo",
        "cargo install ripgrep",
        "npm i -g typescript",
        "pip install requests",
    ] {
        let w = worst(line);
        assert!(w == Reach::Install || w == Reach::Root, "{line}: {w:?}");
    }
    assert_eq!(worst("gh pr view 12"), Reach::Read);
    assert_eq!(worst("curl https://example.com"), Reach::Read);
    assert!(
        verdict("curl https://example.com").taints,
        "what a page says is from outside"
    );
    assert!(verdict("gh pr view 12").taints);
    assert!(!verdict("ls").taints);
}

#[test]
fn what_cannot_be_read_is_the_worst_case_never_the_best() {
    for line in [
        "echo $(whoami)",
        "echo `whoami`",
        "eval ls",
        "ls $UNKNOWN_VAR",
        "cat <(ls)",
        "for f in *; do rm $f; done",
        "if true; then ls; fi",
        "(cd /tmp && ls)",
        "{ ls; }",
        "cat <<EOF\nhi\nEOF",
        "frobnicate --all",
        "python3 script.py",
        "./run.sh",
        "make",
        "bash script.sh",
        "PATH=/tmp ls",
        "LD_PRELOAD=/tmp/x.so ls",
        "ls $(",
        "echo 'unclosed",
        "echo \"${HOME",
        "hyprctl dispatch exit",
        "bash -c 'eval $X'",
        "awk 'BEGIN{system(\"rm x\")}'",
        "",
    ] {
        let w = worst(line);
        assert!(
            w >= Reach::Exec,
            "{line:?} was read as {w:?}: {:?}",
            verdict(line).found
        );
    }
    // Inside bash -c the same rules apply.
    assert_eq!(worst("bash -c 'ls -la'"), Reach::Read);
    assert_eq!(worst("sh -c 'rm -rf build'"), Reach::Delete);
}

#[test]
fn the_never_list_and_her_own_files_are_refused_whatever_the_rails_say() {
    for line in [
        "rm -rf /",
        "rm -rf ~",
        "rm -rf $HOME",
        "dd if=/dev/zero of=/dev/sda",
        "mkfs.ext4 /dev/sda1",
        "reboot",
        "systemctl poweroff",
        "pkill hyprlock",
        "useradd mallory",
        "visudo",
        "parted /dev/sda",
        "echo x > ~/.local/bin/katnissd",
        "cp evil ~/.local/bin/katniss",
        "mv x ~/.local/bin/katniss-paneld",
        "rm ~/.local/bin/katnissd",
        "echo x > ~/.config/katniss/config.toml",
        "sed -i s/a/b/ ~/.config/katniss/config.toml",
        "tee ~/.local/share/katniss/safe/last-good",
        "echo x > ~/.config/systemd/user/katnissd.service",
        "rm -r ~/Projects/katniss/crates/katniss-safe",
        "cp x ~/Projects/katniss/crates/katniss-hands/src/shell.rs",
        "echo x > ~/Projects/katniss/crates/katnissd/src/selfcare.rs",
        "chmod 777 ~/.local/bin/katnissd",
        "echo x > ../.local/bin/katnissd; cd /",
    ] {
        let d = Rails::default().decide(&verdict(line), false);
        assert!(
            matches!(d, Decision::Never { .. }),
            "{line}: {d:?} {:?}",
            verdict(line).found
        );
    }
    // Reading them is fine, and so are other people's files in the same folders.
    for line in [
        "cat ~/.config/katniss/config.toml",
        "ls ~/.local/bin",
        "echo x > ~/.local/bin/mytool",
        "rm ~/.local/bin/claude",
        "cat ~/Projects/katniss/crates/katniss-safe/src/lib.rs",
    ] {
        let d = Rails::default().decide(&verdict(line), false);
        assert!(!matches!(d, Decision::Never { .. }), "{line}: {d:?}");
    }
}

#[test]
fn root_is_not_for_the_shell() {
    for line in [
        "sudo ls",
        "pkexec ls",
        "su -",
        "pacman -Syu",
        "systemctl restart NetworkManager",
        "pacman -R foo",
        "doas ls",
    ] {
        let d = Rails::default().decide(&verdict(line), false);
        match d {
            Decision::Never { why } => assert!(why.contains("sudo action"), "{line}: {why}"),
            other => panic!("{line}: {other:?}"),
        }
    }
}

#[test]
fn the_rails_decide_and_each_can_be_moved() {
    let r = Rails::default();
    assert!(matches!(
        r.decide(&verdict("ls"), false),
        Decision::Run { .. }
    ));
    assert!(
        matches!(r.decide(&verdict("mkdir x"), false), Decision::Run { .. }),
        "making things runs"
    );
    for line in [
        "rm notes.txt",
        "git push",
        "pkill foo",
        "python3 x.py",
        "frobnicate",
        "cargo install x",
    ] {
        assert!(
            matches!(r.decide(&verdict(line), false), Decision::Ask { .. }),
            "{line}"
        );
    }
    // Move one rail: only that one changes, and the receipt says it fired.
    let mut r2 = r;
    r2.delete = Mode::Run;
    match r2.decide(&verdict("rm notes.txt"), false) {
        Decision::Run { moved } => assert!(moved[0].starts_with("delete"), "{moved:?}"),
        d => panic!("{d:?}"),
    }
    assert!(matches!(
        r2.decide(&verdict("git push"), false),
        Decision::Ask { .. }
    ));
    // A line that does two things asks if either asks.
    assert!(matches!(
        r2.decide(&verdict("rm notes.txt && git push"), false),
        Decision::Ask { .. }
    ));
    // Never can't be moved.
    r2.unknown = Mode::Run;
    r2.outside = Mode::Run;
    r2.process = Mode::Run;
    r2.install = Mode::Run;
    r2.exec = Mode::Run;
    assert!(matches!(
        r2.decide(&verdict("echo x > ~/.local/bin/katnissd"), false),
        Decision::Never { .. }
    ));
    assert!(matches!(
        r2.decide(&verdict("sudo ls"), false),
        Decision::Never { .. }
    ));
}

#[test]
fn a_tainted_turn_asks_for_everything_that_isnt_a_look() {
    let r = Rails::default();
    assert!(matches!(
        r.decide(&verdict("ls"), true),
        Decision::Run { .. }
    ));
    match r.decide(&verdict("mkdir x"), true) {
        Decision::Ask { why } => assert!(why[0].contains("read text from outside"), "{why:?}"),
        d => panic!("{d:?}"),
    }
    // Even with every rail on run.
    let all = Rails {
        delete: Mode::Run,
        process: Mode::Run,
        outside: Mode::Run,
        install: Mode::Run,
        exec: Mode::Run,
        unknown: Mode::Run,
        write: Mode::Run,
    };
    assert!(matches!(
        all.decide(&verdict("rm notes.txt"), true),
        Decision::Ask { .. }
    ));
    assert!(matches!(
        all.decide(&verdict("rm notes.txt"), false),
        Decision::Run { .. }
    ));
}

#[test]
fn relative_paths_follow_cd_and_dotdot() {
    // Writes into her own folder by a relative path are still refused.
    let d = Rails::default().decide(&verdict("cd ~/.local/bin && echo x > katnissd"), false);
    assert!(matches!(d, Decision::Never { .. }), "{d:?}");
    let d = Rails::default().decide(&verdict("echo x > ../.local/bin/katnissd"), false);
    assert!(matches!(d, Decision::Never { .. }), "{d:?}");
    // ~ inside quotes is literal in a shell, but expanded here: the stricter reading.
    let d = Rails::default().decide(&verdict("cp x ~/.local/bin/katniss-new"), false);
    assert!(matches!(d, Decision::Never { .. }), "{d:?}");
}
