//! Reading a command line and saying what it can reach (`docs/SELF-CARE.md` §10.3). A tokenizer, not a regex over text:
//! the line is split into simple commands, each looked at by name and arguments, and anything that can't be read (`eval`,
//! `$(…)`, backticks, here-documents, loops, functions, an unknown program) is the worst case, never the best.

use std::path::{Component, Path, PathBuf};

use serde::Serialize;

/// What one simple command can reach, mildest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// Looks only (and may read from outside: see `Verdict::taints`).
    Read,
    /// Makes or changes things of the person's, without destroying anything that was there.
    Write,
    /// Runs other code (a script, `make`, `cargo run`): can do anything that code does.
    Exec,
    /// Adds software.
    Install,
    /// Stops, restarts or signals a process or unit.
    Process,
    /// Removes or overwrites something that was there.
    Delete,
    /// Reaches another person or service: sends, posts, pushes, connects.
    Outside,
    /// Can't be read: a construct or program the classifier doesn't know.
    Unknown,
    /// Needs root: not for the shell (the `sudo` action does it, §10.5).
    Root,
    /// Refused whatever the rails say.
    Never,
}

impl Reach {
    pub fn word(self) -> &'static str {
        match self {
            Reach::Read => "reads",
            Reach::Write => "makes or changes files",
            Reach::Exec => "runs other code",
            Reach::Install => "installs software",
            Reach::Process => "stops or signals a process",
            Reach::Delete => "deletes or overwrites",
            Reach::Outside => "reaches other people or services",
            Reach::Unknown => "does something I can't read",
            Reach::Root => "needs root",
            Reach::Never => "is not allowed",
        }
    }
}

/// The filesystem as the classifier sees it (a fake in tests).
pub trait Fs {
    fn exists(&self, p: &Path) -> bool;
    fn is_dir(&self, p: &Path) -> bool;
    /// The real path if it exists (symlinks resolved).
    fn canon(&self, p: &Path) -> Option<PathBuf>;
}

pub struct RealFs;

impl Fs for RealFs {
    fn exists(&self, p: &Path) -> bool {
        std::fs::symlink_metadata(p).is_ok()
    }
    fn is_dir(&self, p: &Path) -> bool {
        p.is_dir()
    }
    fn canon(&self, p: &Path) -> Option<PathBuf> {
        std::fs::canonicalize(p).ok()
    }
}

/// Places a command may read but never change: her own binaries and units, the safe store, her config, the machinery's
/// source, and what could leave the session unusable.
#[derive(Debug, Clone, Default)]
pub struct Protect {
    /// Anything at or under these.
    pub under: Vec<PathBuf>,
    /// `(directory, name prefix)`: files directly in it whose name starts with the prefix (`~/.local/bin`, `katniss`).
    pub named: Vec<(PathBuf, String)>,
}

impl Protect {
    pub fn standard(home: &Path, repo: Option<&Path>) -> Self {
        let mut under = vec![
            home.join(".config/katniss"),
            home.join(".local/share/katniss/safe"),
            home.join(".local/share/katniss/actions"),
            home.join(".local/share/katniss/actions.jsonl"),
            PathBuf::from("/usr/local/lib/katniss"),
            PathBuf::from("/etc/sudoers"),
            PathBuf::from("/etc/sudoers.d"),
            PathBuf::from("/etc/pam.d"),
            PathBuf::from("/etc/shadow"),
            PathBuf::from("/etc/passwd"),
            PathBuf::from("/boot"),
        ];
        if let Some(r) = repo {
            for c in [
                "crates/katniss-safe",
                "crates/katniss-hands",
                "crates/katniss-root",
                "docs/SELF-CARE.md",
            ] {
                under.push(r.join(c));
            }
        }
        Self {
            under,
            named: vec![
                (home.join(".local/bin"), "katniss".into()),
                (home.join(".config/systemd/user"), "katniss".into()),
                (
                    repo.map(|r| r.join("crates/katnissd/src"))
                        .unwrap_or_default(),
                    "selfcare".into(),
                ),
                (
                    repo.map(|r| r.join("crates/katnissd/src"))
                        .unwrap_or_default(),
                    "hands".into(),
                ),
                (
                    repo.map(|r| r.join("crates/katniss/src"))
                        .unwrap_or_default(),
                    "heal".into(),
                ),
            ],
        }
    }

    pub fn covers(&self, p: &Path) -> bool {
        self.under.iter().any(|u| p.starts_with(u))
            || self.named.iter().any(|(d, prefix)| {
                !d.as_os_str().is_empty()
                    && p.starts_with(d)
                    && p.strip_prefix(d)
                        .ok()
                        .and_then(|r| r.components().next())
                        .and_then(|c| c.as_os_str().to_str())
                        .is_some_and(|n| n.starts_with(prefix.as_str()))
            })
    }
}

pub struct Ctx<'a> {
    pub home: &'a Path,
    pub cwd: &'a Path,
    pub fs: &'a dyn Fs,
    pub protect: &'a Protect,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Verdict {
    /// Each thing found: what it reaches, and the words for the preview.
    pub found: Vec<(Reach, String)>,
    /// Files this would overwrite or remove (so their originals can be kept, §10.6).
    pub clobbers: Vec<PathBuf>,
    /// What it reads from outside (a page, a mail): the rest of the turn then asks.
    pub taints: bool,
    pub simple_commands: usize,
}

impl Verdict {
    pub fn worst(&self) -> Reach {
        self.found
            .iter()
            .map(|(r, _)| *r)
            .max()
            .unwrap_or(Reach::Read)
    }

    pub fn has(&self, r: Reach) -> bool {
        self.found.iter().any(|(x, _)| *x == r)
    }

    fn add(&mut self, r: Reach, why: impl Into<String>) {
        self.found.push((r, why.into()));
    }
}

// ---- tokenizer ---------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Word(String),
    /// `;`, `&&`, `||`, `|`, `&`, newline.
    Sep,
    /// `>` `>>` `>|` `&>` `&>>` `<` (the target is the next word); `Dup` is `>&2`, `2>&1`.
    Redir(&'static str),
    Dup,
}

struct Lexed {
    pieces: Vec<Piece>,
    /// The first construct that can't be read, if any.
    unreadable: Option<String>,
}

const SAFE_VARS: &[&str] = &[
    "HOME",
    "PWD",
    "USER",
    "LOGNAME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "TMPDIR",
];

fn var_value(name: &str, ctx: &Ctx<'_>) -> Option<String> {
    match name {
        "HOME" => Some(ctx.home.to_string_lossy().into_owned()),
        "PWD" => Some(ctx.cwd.to_string_lossy().into_owned()),
        "USER" | "LOGNAME" => std::env::var(name).ok().or(Some("user".into())),
        "XDG_CONFIG_HOME" => Some(ctx.home.join(".config").to_string_lossy().into_owned()),
        "XDG_DATA_HOME" => Some(ctx.home.join(".local/share").to_string_lossy().into_owned()),
        "XDG_CACHE_HOME" => Some(ctx.home.join(".cache").to_string_lossy().into_owned()),
        "TMPDIR" => Some("/tmp".into()),
        _ => None,
    }
}

fn lex(line: &str, ctx: &Ctx<'_>) -> Lexed {
    let cs: Vec<char> = line.chars().collect();
    let mut out = Lexed {
        pieces: Vec::new(),
        unreadable: None,
    };
    let mut word = String::new();
    let mut in_word = false;
    let mut i = 0;
    let bad = |out: &mut Lexed, why: &str| {
        if out.unreadable.is_none() {
            out.unreadable = Some(why.to_string());
        }
    };
    macro_rules! flush {
        () => {
            if in_word {
                out.pieces.push(Piece::Word(std::mem::take(&mut word)));
                in_word = false;
            }
        };
    }
    // `$NAME` or `${NAME}` at cs[i] == '$': expands a safe variable, else the line is unreadable.
    let expand = |i: &mut usize, word: &mut String, out: &mut Lexed| {
        let mut j = *i + 1;
        let braced = cs.get(j) == Some(&'{');
        if braced {
            j += 1;
        }
        let start = j;
        while j < cs.len() && (cs[j].is_ascii_alphanumeric() || cs[j] == '_') {
            j += 1;
        }
        let name: String = cs[start..j].iter().collect();
        if braced {
            if cs.get(j) == Some(&'}') {
                j += 1;
            } else {
                bad(out, "a ${…} expansion");
            }
        }
        match (name.as_str(), var_value(&name, ctx)) {
            ("", _) => word.push('$'),
            (_, Some(v)) if SAFE_VARS.contains(&name.as_str()) => word.push_str(&v),
            _ => bad(out, &format!("the variable ${name}")),
        }
        *i = j;
    };
    while i < cs.len() {
        let c = cs[i];
        match c {
            '\'' => {
                in_word = true;
                i += 1;
                while i < cs.len() && cs[i] != '\'' {
                    word.push(cs[i]);
                    i += 1;
                }
                if i >= cs.len() {
                    bad(&mut out, "an unclosed quote");
                }
                i += 1;
            }
            '"' => {
                in_word = true;
                i += 1;
                while i < cs.len() && cs[i] != '"' {
                    match cs[i] {
                        '\\' if i + 1 < cs.len() && matches!(cs[i + 1], '"' | '\\' | '$' | '`') => {
                            word.push(cs[i + 1]);
                            i += 2;
                        }
                        '`' => {
                            bad(&mut out, "a backtick substitution");
                            i += 1;
                        }
                        '$' if cs.get(i + 1) == Some(&'(') => {
                            bad(&mut out, "a $(…) substitution");
                            i += 1;
                        }
                        '$' => expand(&mut i, &mut word, &mut out),
                        ch => {
                            word.push(ch);
                            i += 1;
                        }
                    }
                }
                if i >= cs.len() {
                    bad(&mut out, "an unclosed quote");
                }
                i += 1;
            }
            '\\' => {
                in_word = true;
                if let Some(n) = cs.get(i + 1) {
                    if *n != '\n' {
                        word.push(*n);
                    }
                }
                i += 2;
            }
            '`' => {
                bad(&mut out, "a backtick substitution");
                i += 1;
            }
            '$' => {
                if cs.get(i + 1) == Some(&'(') {
                    bad(&mut out, "a $(…) substitution");
                    i += 1;
                } else {
                    in_word = true;
                    expand(&mut i, &mut word, &mut out);
                }
            }
            ' ' | '\t' => {
                flush!();
                i += 1;
            }
            '\n' | ';' => {
                flush!();
                out.pieces.push(Piece::Sep);
                i += 1;
            }
            '|' | '&' => {
                // `&>` and `&>>` are redirections; `>&` is handled at '>'.
                if c == '&' && cs.get(i + 1) == Some(&'>') {
                    flush!();
                    let append = cs.get(i + 2) == Some(&'>');
                    out.pieces
                        .push(Piece::Redir(if append { "&>>" } else { "&>" }));
                    i += if append { 3 } else { 2 };
                    continue;
                }
                flush!();
                out.pieces.push(Piece::Sep);
                i += 1;
                if cs.get(i) == Some(&c) {
                    i += 1;
                }
            }
            '>' | '<' => {
                // A leading file descriptor ("2>") belongs to the redirection.
                if in_word && word.chars().all(|d| d.is_ascii_digit()) {
                    word.clear();
                    in_word = false;
                }
                flush!();
                if c == '<' && cs.get(i + 1) == Some(&'(')
                    || c == '>' && cs.get(i + 1) == Some(&'(')
                {
                    bad(&mut out, "a process substitution");
                    i += 2;
                    continue;
                }
                if c == '<' && cs.get(i + 1) == Some(&'<') {
                    if cs.get(i + 2) == Some(&'<') {
                        out.pieces.push(Piece::Redir("<"));
                        i += 3;
                    } else {
                        bad(&mut out, "a here-document");
                        i += 2;
                    }
                    continue;
                }
                if c == '>' && cs.get(i + 1) == Some(&'&') {
                    out.pieces.push(Piece::Dup);
                    i += 2;
                    // the fd or `-` that follows
                    while i < cs.len() && (cs[i].is_ascii_digit() || cs[i] == '-') {
                        i += 1;
                    }
                    continue;
                }
                let op = match (c, cs.get(i + 1)) {
                    ('>', Some('>')) => {
                        i += 1;
                        ">>"
                    }
                    ('>', Some('|')) => {
                        i += 1;
                        ">|"
                    }
                    ('>', _) => ">",
                    _ => "<",
                };
                out.pieces.push(Piece::Redir(op));
                i += 1;
            }
            '{' if cs.get(i + 1) == Some(&'}') => {
                // find's `{}`.
                in_word = true;
                word.push_str("{}");
                i += 2;
            }
            '(' | ')' | '{' | '}' if !in_word => {
                bad(&mut out, "a group or subshell");
                i += 1;
            }
            '(' | ')' => {
                bad(&mut out, "a group or subshell");
                i += 1;
            }
            '~' if !in_word => {
                in_word = true;
                word.push_str(&ctx.home.to_string_lossy());
                i += 1;
            }
            ch => {
                in_word = true;
                word.push(ch);
                i += 1;
            }
        }
    }
    if in_word {
        out.pieces.push(Piece::Word(word));
    }
    out
}

#[derive(Debug, Default)]
struct Simple {
    assigns: Vec<String>,
    words: Vec<String>,
    /// `(op, target)` redirections that name a file.
    redirs: Vec<(&'static str, String)>,
}

fn split(pieces: Vec<Piece>) -> (Vec<Simple>, Option<String>) {
    let mut out = vec![Simple::default()];
    let mut bad = None;
    let mut it = pieces.into_iter().peekable();
    while let Some(p) = it.next() {
        let cur = out.last_mut().expect("one simple command");
        match p {
            Piece::Sep => {
                if !cur.words.is_empty() || !cur.assigns.is_empty() || !cur.redirs.is_empty() {
                    out.push(Simple::default());
                }
            }
            Piece::Dup => {}
            Piece::Redir(op) => match it.next() {
                Some(Piece::Word(t)) => cur.redirs.push((op, t)),
                _ => bad = Some("a redirection with no target".to_string()),
            },
            Piece::Word(w) => {
                let is_assign = cur.words.is_empty()
                    && w.split_once('=').is_some_and(|(k, _)| {
                        !k.is_empty()
                            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                            && !k.starts_with(|c: char| c.is_ascii_digit())
                    });
                if is_assign {
                    cur.assigns.push(w);
                } else {
                    cur.words.push(w);
                }
            }
        }
    }
    out.retain(|s| !s.words.is_empty() || !s.assigns.is_empty() || !s.redirs.is_empty());
    (out, bad)
}

// ---- classification ----------------------------------------------------------------------------------------------

fn resolve(path: &str, ctx: &Ctx<'_>) -> PathBuf {
    let p = Path::new(path);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        ctx.cwd.join(p)
    };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c.as_os_str()),
        }
    }
    // Symlinks count: a link into a protected place is that place.
    ctx.fs.canon(&out).unwrap_or(out)
}

fn flag(args: &[String], names: &[&str]) -> bool {
    args.iter().any(|a| names.iter().any(|n| a == n))
}

/// Short flags in a cluster (`-rf`): whether any of `letters` is among them.
fn short(args: &[String], letters: &str) -> bool {
    args.iter()
        .filter(|a| a.starts_with('-') && !a.starts_with("--") && a.len() > 1)
        .any(|a| a[1..].chars().any(|c| letters.contains(c)))
}

fn non_flags(args: &[String]) -> Vec<&String> {
    args.iter().filter(|a| !a.starts_with('-')).collect()
}

struct Walk<'a, 'b> {
    ctx: &'a Ctx<'b>,
    v: Verdict,
    cwd: PathBuf,
    depth: u8,
}

impl Walk<'_, '_> {
    fn path(&self, p: &str) -> PathBuf {
        let c = Ctx {
            cwd: &self.cwd,
            ..*self.ctx
        };
        resolve(p, &c)
    }

    /// A path a command will write or remove: refused if protected, kept as a clobber if it exists.
    fn touch(&mut self, p: &str, removes: bool, cmd: &str) {
        let path = self.path(p);
        if self.ctx.protect.covers(&path) {
            self.v.add(
                Reach::Never,
                format!(
                    "{cmd} on {}: it is part of what takes her back",
                    path.display()
                ),
            );
            return;
        }
        if !removes && self.ctx.fs.is_dir(&path) {
            // Into a folder: the files made there are new as far as can be told.
            self.v.add(
                Reach::Write,
                format!("{cmd} puts files in {}", path.display()),
            );
        } else if self.ctx.fs.exists(&path) {
            self.v.clobbers.push(path.clone());
            self.v.add(
                Reach::Delete,
                format!("{cmd} {} (it exists now)", path.display()),
            );
        } else if !removes {
            self.v
                .add(Reach::Write, format!("{cmd} creates {}", path.display()));
        }
    }

    fn simple(&mut self, s: &Simple) {
        self.v.simple_commands += 1;
        for a in &s.assigns {
            let k = a.split('=').next().unwrap_or("");
            if matches!(
                k,
                "PATH"
                    | "LD_PRELOAD"
                    | "LD_LIBRARY_PATH"
                    | "SHELL"
                    | "BASH_ENV"
                    | "ENV"
                    | "IFS"
                    | "PROMPT_COMMAND"
            ) || k.starts_with("LD_")
            {
                self.v.add(Reach::Unknown, format!("it sets {k}"));
            }
        }
        for (op, target) in &s.redirs {
            if *op == "<" {
                continue;
            }
            if matches!(
                target.as_str(),
                "/dev/null" | "/dev/stdout" | "/dev/stderr" | "/dev/tty"
            ) {
                continue;
            }
            if matches!(*op, ">" | ">|" | "&>") {
                self.touch(target, false, "a redirection onto");
            } else {
                // `>>` appends: harmless to what is there, still protected.
                let path = self.path(target);
                if self.ctx.protect.covers(&path) {
                    self.v.add(
                        Reach::Never,
                        format!("a redirection onto {}", path.display()),
                    );
                } else {
                    self.v
                        .add(Reach::Write, format!("appends to {}", path.display()));
                }
            }
        }
        if s.words.is_empty() {
            return;
        }
        self.command(&s.words);
    }

    fn command(&mut self, words: &[String]) {
        let name = words[0].rsplit('/').next().unwrap_or(&words[0]).to_string();
        let args = &words[1..];
        // Wrappers: classify what they run.
        match name.as_str() {
            "env" => {
                let rest: Vec<String> = args
                    .iter()
                    .skip_while(|a| a.starts_with('-') || a.contains('='))
                    .cloned()
                    .collect();
                if !rest.is_empty() {
                    self.command(&rest);
                }
                return;
            }
            "nohup" | "time" | "command" | "exec" | "setsid" | "stdbuf" | "ionice" | "chrt"
            | "nice" | "timeout" => {
                if name == "command" && flag(args, &["-v", "-V"]) {
                    return;
                }
                let mut rest: Vec<String> = args.to_vec();
                // Skip the wrapper's own flags and numeric operands (`timeout 5`, `nice -n 10`).
                while rest.first().is_some_and(|a| a.starts_with('-')) {
                    let f = rest.remove(0);
                    if matches!(
                        f.as_str(),
                        "-n" | "-s" | "-k" | "-c" | "-p" | "-i" | "-o" | "-e"
                    ) && !rest.is_empty()
                    {
                        rest.remove(0);
                    }
                }
                if matches!(name.as_str(), "timeout") && !rest.is_empty() {
                    rest.remove(0);
                }
                if !rest.is_empty() {
                    self.command(&rest);
                }
                return;
            }
            "xargs" => {
                let rest: Vec<String> = args
                    .iter()
                    .skip_while(|a| a.starts_with('-'))
                    .cloned()
                    .collect();
                if rest.is_empty() {
                    return self.v.add(Reach::Read, "echoes what it is given");
                }
                // Its arguments come from elsewhere: whatever the command does, to things not named here.
                self.command(&rest);
                return;
            }
            "sudo" | "doas" | "pkexec" | "su" | "run0" => {
                return self.v.add(Reach::Root, "it asks for root")
            }
            "bash" | "sh" | "zsh" | "dash" | "fish" => {
                if let Some(i) = args
                    .iter()
                    .position(|a| a == "-c" || a == "-lc" || a == "-ic")
                {
                    if let Some(inner) = args.get(i + 1) {
                        if self.depth < 2 {
                            self.depth += 1;
                            self.line(inner);
                            self.depth -= 1;
                            return;
                        }
                    }
                }
                return self.v.add(Reach::Exec, format!("{name} runs a script"));
            }
            _ => {}
        }
        let r = self.by_name(&name, args);
        match r {
            Verdict2::Plain(reach, why) => self.v.add(reach, why),
            Verdict2::Targets(reach, why, targets, removes) => {
                self.v.add(reach, why.clone());
                for t in targets {
                    self.touch(&t, removes, &name);
                }
            }
            Verdict2::Tainting(why) => {
                self.v.taints = true;
                self.v.add(Reach::Read, why);
            }
            Verdict2::Done => {}
        }
    }

    fn line(&mut self, text: &str) {
        let l = lex(text, self.ctx);
        if let Some(why) = l.unreadable {
            self.v.add(Reach::Unknown, format!("it uses {why}"));
        }
        let (cmds, bad) = split(l.pieces);
        if let Some(b) = bad {
            self.v.add(Reach::Unknown, b);
        }
        for c in &cmds {
            // `cd` moves the directory the next commands resolve against.
            if c.words.first().is_some_and(|w| w == "cd") {
                if let Some(d) = c.words.get(1) {
                    self.cwd = self.path(d);
                }
                continue;
            }
            self.simple(c);
        }
    }

    fn by_name(&mut self, name: &str, args: &[String]) -> Verdict2 {
        use Reach::*;
        use Verdict2::*;
        let nf = non_flags(args);
        let nfs: Vec<String> = nf.iter().map(|s| (*s).clone()).collect();
        match name {
            // ---- looks only
            "ls" | "cat" | "head" | "tail" | "wc" | "grep" | "egrep" | "fgrep" | "rg" | "fd"
            | "fdfind" | "stat" | "file" | "du" | "df" | "ps" | "pgrep" | "pwd" | "echo"
            | "printf" | "date" | "whoami" | "id" | "uname" | "hostname" | "uptime" | "free"
            | "lsblk" | "which" | "type" | "whereis" | "printenv" | "sort" | "uniq" | "cut"
            | "tr" | "jq" | "yq" | "tree" | "realpath" | "basename" | "dirname" | "readlink"
            | "diff" | "cmp" | "md5sum" | "sha1sum" | "sha256sum" | "sha512sum" | "b2sum"
            | "tac" | "nl" | "column" | "seq" | "true" | "false" | "test" | "[" | "[[" | ":"
            | "sleep" | "wait" | "exit" | "lsusb" | "lspci" | "lscpu" | "sensors" | "locale"
            | "tty" | "groups" | "nproc" | "base64" | "xxd" | "od" | "hexdump" | "strings"
            | "ping" | "dig" | "host" | "nslookup" | "traceroute" | "tracepath" | "mtr"
            | "lsof" | "pstree" | "top" | "htop" | "btop" | "vmstat" | "iostat" | "dmesg"
            | "findmnt" | "mount" | "getent" | "loginctl" | "busctl" | "bluetoothctl" | "man"
            | "info" | "less" | "more" | "env" | "set" | "unset" | "export" | "alias" | "read"
            | "let" | "local" | "declare" | "typeset" | "shift" | "return" | "break"
            | "continue" | "wl-paste" | "pacman-conf" | "expac" | "checkupdates" | "pactree"
            | "paccache" | "lsmod" | "modinfo" | "udevadm" | "numfmt" | "paste" | "join"
            | "comm" | "rev" | "fold" | "fmt" | "expand" | "unexpand" | "shuf" | "mktemp"
            | "install-info" => {
                match name {
                    // These look at the world: what they print came from outside.
                    "ping" | "dig" | "host" | "nslookup" | "traceroute" | "tracepath" | "mtr" => {
                        Tainting(format!("{name} asks the network"))
                    }
                    "wl-paste" => Tainting("reads the clipboard".into()),
                    "mount" if !nf.is_empty() => {
                        Plain(Process, "mount changes what is mounted".into())
                    }
                    "mktemp" => Plain(Write, "makes a temporary file".into()),
                    "paccache" if !flag(args, &["-d", "--dryrun"]) => {
                        Plain(Delete, "paccache removes cached packages".into())
                    }
                    "top" | "htop" | "btop" | "less" | "more" | "man" | "info" => {
                        Plain(Unknown, format!("{name} is interactive"))
                    }
                    "bluetoothctl" => Plain(Unknown, "bluetoothctl changes devices".into()),
                    _ => Plain(Read, format!("{name} looks")),
                }
            }
            "find" => {
                let mut r = Read;
                let mut why = "find looks".to_string();
                if flag(args, &["-delete"]) {
                    r = Delete;
                    why = "find -delete removes what it matches".into();
                } else if let Some(i) = args
                    .iter()
                    .position(|a| matches!(a.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir"))
                {
                    let inner: Vec<String> = args[i + 1..]
                        .iter()
                        .take_while(|a| *a != ";" && *a != "+" && *a != "\\;")
                        .cloned()
                        .collect();
                    if !inner.is_empty() {
                        self.command(&inner);
                    }
                    return Done;
                } else if args.iter().any(|a| a.starts_with("-fprint") || a == "-fls") {
                    r = Write;
                    why = "find writes a list".into();
                }
                Plain(r, why)
            }
            "sed" => {
                if flag(args, &["-i", "--in-place"])
                    || args.iter().any(|a| a.starts_with("-i"))
                    || short(args, "i")
                {
                    // Edits files in place: the files are the last words.
                    let targets: Vec<String> = nfs.iter().skip(1).cloned().collect();
                    Targets(Write, "sed -i edits in place".into(), targets, false)
                } else {
                    Plain(Read, "sed looks".into())
                }
            }
            "awk" | "gawk" | "mawk" => {
                let prog = args.join(" ");
                if prog.contains("system(")
                    || prog.contains("| getline")
                    || prog.contains("|&")
                    || prog.contains("print >")
                    || prog.contains("printf >")
                    || prog.contains("> \"")
                {
                    Plain(Unknown, "awk runs commands or writes files".into())
                } else {
                    Plain(Read, "awk looks".into())
                }
            }
            "tee" => Targets(Write, "tee writes".into(), nfs.clone(), false),
            // ---- makes things
            "mkdir" | "touch" | "mkfifo" => Targets(
                Write,
                format!("{name} makes"),
                nfs.iter()
                    .filter(|p| !self.ctx.fs.exists(&self.path(p)))
                    .cloned()
                    .collect(),
                false,
            ),
            "ln" => {
                if flag(args, &["-f", "--force"]) || short(args, "f") {
                    Targets(
                        Write,
                        "ln -f replaces".into(),
                        nfs.last().cloned().into_iter().collect(),
                        false,
                    )
                } else {
                    Targets(
                        Write,
                        "ln links".into(),
                        nfs.last().cloned().into_iter().collect(),
                        false,
                    )
                }
            }
            "cp" | "install" | "rsync" => {
                if name == "rsync"
                    && (args.iter().any(|a| a.starts_with("--delete"))
                        || nfs.iter().any(|p| p.contains(':') && !p.starts_with('/')))
                {
                    if nfs.iter().any(|p| p.contains(':') && !p.starts_with('/')) {
                        return Plain(Outside, "rsync to or from another machine".into());
                    }
                    return Plain(
                        Delete,
                        "rsync --delete removes what is not in the source".into(),
                    );
                }
                let dest = nfs.last().cloned();
                Targets(
                    Write,
                    format!("{name} copies"),
                    dest.into_iter().collect(),
                    false,
                )
            }
            "mv" => {
                let dest = nfs.last().cloned();
                let mut t: Vec<String> = dest.into_iter().collect();
                // The sources go away: protected ones are refused.
                for s in nfs.iter().take(nfs.len().saturating_sub(1)) {
                    let p = self.path(s);
                    if self.ctx.protect.covers(&p) {
                        t.push((*s).clone());
                    }
                }
                Targets(Write, "mv moves".into(), t, false)
            }
            "chmod" | "chown" | "chgrp" | "chattr" | "setfacl" => {
                if name == "chattr" || name == "setfacl" {
                    return Plain(Unknown, format!("{name} changes protections"));
                }
                let targets: Vec<String> = nfs.iter().skip(1).cloned().collect();
                if targets
                    .iter()
                    .any(|t| self.ctx.protect.covers(&self.path(t)))
                {
                    return Targets(Write, format!("{name} changes protections"), targets, false);
                }
                Plain(Write, format!("{name} changes protections"))
            }
            "xdg-open" | "gio" | "notify-send" | "wl-copy" | "grim" | "slurp" | "playerctl"
            | "wpctl" | "pactl" | "brightnessctl" | "hyprpicker" | "swayosd-client" => {
                let reads = match name {
                    "gio" => nfs
                        .first()
                        .is_some_and(|s| matches!(s.as_str(), "info" | "list" | "cat" | "mime")),
                    "playerctl" => {
                        nfs.first().is_some_and(|s| {
                            matches!(
                                s.as_str(),
                                "status" | "metadata" | "position" | "volume" | "shuffle" | "loop"
                            )
                        }) && nfs.len() == 1
                    }
                    "wpctl" => nfs
                        .first()
                        .is_some_and(|s| matches!(s.as_str(), "status" | "get-volume" | "inspect")),
                    "pactl" => nfs.first().is_some_and(|s| {
                        s.starts_with("list") || s.starts_with("get-") || s == "info"
                    }),
                    "brightnessctl" => {
                        flag(args, &["-l", "--list", "g", "get", "i", "info"])
                            || nfs
                                .first()
                                .is_some_and(|s| matches!(s.as_str(), "g" | "get" | "i" | "info"))
                    }
                    _ => false,
                };
                if name == "gio" && nfs.first().is_some_and(|s| s == "trash") {
                    return Plain(Delete, "gio trash moves files to the trash".into());
                }
                if reads {
                    Plain(Read, format!("{name} looks"))
                } else if name == "grim" {
                    let out = nfs.last().cloned();
                    Targets(
                        Write,
                        "grim saves a screenshot".into(),
                        out.into_iter().collect(),
                        false,
                    )
                } else {
                    Plain(Write, format!("{name} acts on the desktop"))
                }
            }
            // ---- removes
            "rm" | "rmdir" | "unlink" | "shred" | "wipe" | "trash" | "trash-put" | "truncate" => {
                if name == "rm"
                    || name == "rmdir"
                    || name == "unlink"
                    || name == "shred"
                    || name == "truncate"
                {
                    // `rm -rf /` and friends.
                    let root = nfs.iter().any(|p| {
                        let r = self.path(p);
                        r == Path::new("/") || r == self.ctx.home || r.parent().is_none()
                    });
                    if root {
                        return Plain(Never, format!("{name} on the root or the whole home"));
                    }
                }
                Targets(Delete, format!("{name} removes"), nfs.clone(), true)
            }
            "dd" => {
                if args.iter().any(|a| a.starts_with("of=/dev/")) {
                    Plain(Never, "dd onto a device".into())
                } else {
                    let of: Vec<String> = args
                        .iter()
                        .filter_map(|a| a.strip_prefix("of=").map(String::from))
                        .collect();
                    Targets(Write, "dd writes".into(), of, false)
                }
            }
            "gzip" | "bzip2" | "xz" | "zstd" | "lz4" => {
                if flag(
                    args,
                    &[
                        "-k", "--keep", "-c", "--stdout", "-t", "--test", "-l", "--list",
                    ],
                ) || short(args, "kctl")
                {
                    Plain(Write, format!("{name} compresses a copy"))
                } else {
                    Plain(
                        Delete,
                        format!("{name} replaces the file with its compressed form"),
                    )
                }
            }
            "tar" => {
                let c = args.first().cloned().unwrap_or_default();
                let t = flag(args, &["-t", "--list"])
                    || (c.starts_with(|ch: char| ch != '-') && c.contains('t'))
                    || short(args, "t");
                if t {
                    Plain(Read, "tar lists".into())
                } else {
                    Plain(Write, "tar makes or extracts files".into())
                }
            }
            "zip" | "unzip" | "7z" | "7za" | "unrar" => {
                if name == "unzip" && flag(args, &["-l", "-t", "-p"]) {
                    Plain(Read, "unzip lists".into())
                } else {
                    Plain(Write, format!("{name} makes or extracts files"))
                }
            }
            // ---- processes
            "kill" | "pkill" | "killall" | "skill" | "kill -9" => {
                if nfs.iter().any(|t| {
                    matches!(
                        t.as_str(),
                        "hyprlock" | "swaylock" | "hypridle" | "Hyprland" | "systemd" | "-1" | "1"
                    )
                }) {
                    Plain(
                        Never,
                        "that would end the lock screen or the session".into(),
                    )
                } else {
                    Plain(Process, format!("{name} signals a process"))
                }
            }
            "systemctl" => {
                let sub = nfs.first().cloned().unwrap_or_default();
                match sub.as_str() {
                    "status" | "list-units" | "list-unit-files" | "list-timers"
                    | "list-sockets" | "list-dependencies" | "is-active" | "is-enabled"
                    | "is-failed" | "show" | "cat" | "get-default" | "list-jobs"
                    | "show-environment" => Plain(Read, "systemctl looks".into()),
                    "poweroff" | "reboot" | "halt" | "suspend" | "hibernate" | "kexec"
                    | "rescue" | "emergency" | "hybrid-sleep" => {
                        Plain(Never, "that would end the session".into())
                    }
                    _ if !flag(args, &["--user"]) => Plain(Root, "a system unit needs root".into()),
                    "daemon-reload" | "reset-failed" => {
                        Plain(Write, "systemctl --user reloads".into())
                    }
                    _ => Plain(
                        Process,
                        "systemctl --user starts, stops or changes a unit".into(),
                    ),
                }
            }
            "reboot" | "poweroff" | "shutdown" | "halt" | "init" | "telinit" => {
                Plain(Never, "that would end the session".into())
            }
            "hyprlock" | "swaylock" | "loginctl-lock" => {
                Plain(Never, "the lock screen is the person's".into())
            }
            "useradd" | "userdel" | "usermod" | "passwd" | "chpasswd" | "groupadd" | "visudo"
            | "fdisk" | "sfdisk" | "parted" | "gdisk" | "wipefs" | "cryptsetup" | "efibootmgr"
            | "bootctl" | "grub-install" | "grub-mkconfig" | "mkinitcpio" | "lvm" | "mdadm"
            | "sgdisk" => Plain(Never, format!("{name} changes users, boot or disks")),
            n if n.starts_with("mkfs") => Plain(Never, "that formats a disk".into()),
            "docker" | "podman" => {
                let sub = nfs.first().cloned().unwrap_or_default();
                match sub.as_str() {
                    "ps" | "images" | "logs" | "inspect" | "stats" | "info" | "version" | "top"
                    | "port" | "diff" | "history" | "search" | "events" => {
                        Plain(Read, format!("{name} looks"))
                    }
                    "rm" | "rmi" | "prune" | "system" | "volume" | "network" | "image"
                    | "container"
                        if nfs
                            .iter()
                            .any(|a| matches!(a.as_str(), "rm" | "rmi" | "prune"))
                            || sub == "rm"
                            || sub == "rmi"
                            || sub == "prune" =>
                    {
                        Plain(
                            Delete,
                            format!("{name} removes containers, images or volumes"),
                        )
                    }
                    "stop" | "kill" | "restart" | "pause" | "down" => {
                        Plain(Process, format!("{name} stops containers"))
                    }
                    "push" | "login" => Plain(Outside, format!("{name} reaches a registry")),
                    "run" | "exec" | "build" | "compose" | "start" | "pull" | "up" => {
                        Plain(Exec, format!("{name} runs code in a container"))
                    }
                    _ => Plain(Unknown, format!("{name} {sub}")),
                }
            }
            // ---- outside
            "ssh" | "scp" | "sftp" | "mosh" | "nc" | "ncat" | "netcat" | "telnet" | "ftp"
            | "socat" | "mail" | "mailx" | "sendmail" | "msmtp" | "mutt" | "neomutt"
            | "slackdev" | "slack-mcp" | "rclone" | "aws" | "gcloud" | "az" | "kubectl"
            | "helm" | "terraform" | "ansible" | "ansible-playbook" | "fly" | "flyctl"
            | "vercel" | "netlify" | "wrangler" => {
                if name == "kubectl"
                    && nfs.first().is_some_and(|s| {
                        matches!(
                            s.as_str(),
                            "get" | "describe" | "logs" | "config" | "version" | "top" | "explain"
                        )
                    })
                {
                    Tainting("kubectl reads a cluster".into())
                } else if name == "aws"
                    && nfs.iter().any(|s| {
                        s.starts_with("describe-")
                            || s.starts_with("list-")
                            || s.starts_with("get-")
                    })
                {
                    Tainting("aws reads".into())
                } else {
                    Plain(
                        Outside,
                        format!("{name} reaches another machine or service"),
                    )
                }
            }
            "curl" | "wget" | "http" | "https" | "xh" | "httpie" => {
                let sends = args.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "-d" | "--data"
                            | "--data-raw"
                            | "--data-binary"
                            | "--data-urlencode"
                            | "-F"
                            | "--form"
                            | "-T"
                            | "--upload-file"
                            | "--json"
                            | "--post-data"
                            | "--post-file"
                            | "--method"
                    ) || a.starts_with("--data")
                        || a.starts_with("--post")
                }) || args.windows(2).any(|w| {
                    (w[0] == "-X" || w[0] == "--request")
                        && !matches!(w[1].to_uppercase().as_str(), "GET" | "HEAD")
                }) || args.iter().any(|a| {
                    a.starts_with("-X")
                        && a.len() > 2
                        && !matches!(a[2..].to_uppercase().as_str(), "GET" | "HEAD")
                });
                if sends {
                    Plain(Outside, format!("{name} sends data"))
                } else if let Some(o) = args
                    .windows(2)
                    .find(|w| w[0] == "-o" || w[0] == "-O" || w[0] == "--output" || w[0] == "-P")
                    .map(|w| w[1].clone())
                {
                    self.v.taints = true;
                    Targets(Write, format!("{name} saves a download"), vec![o], false)
                } else if flag(args, &["-O", "--remote-name"]) || name == "wget" {
                    self.v.taints = true;
                    Plain(Write, format!("{name} saves a download"))
                } else {
                    Tainting(format!("{name} fetches a page"))
                }
            }
            "gh" | "glab" | "hub" => {
                let a = nfs.first().cloned().unwrap_or_default();
                let b = nfs.get(1).cloned().unwrap_or_default();
                let reads = matches!(
                    a.as_str(),
                    "status" | "browse" | "search" | "help" | "version" | "auth"
                ) || matches!(
                    b.as_str(),
                    "view" | "list" | "diff" | "checks" | "status" | "ls"
                );
                let api_get = a == "api"
                    && !args.iter().any(|x| {
                        matches!(
                            x.as_str(),
                            "-X" | "--method" | "-f" | "-F" | "--field" | "--raw-field" | "--input"
                        )
                    });
                if reads || api_get {
                    Tainting(format!("{name} reads"))
                } else {
                    Plain(
                        Outside,
                        format!("{name} {a} {b} changes something on the service"),
                    )
                }
            }
            "git" => self.git(args, &nfs),
            "cargo" => {
                let sub = nfs.first().cloned().unwrap_or_default();
                match sub.as_str() {
                    "metadata" | "tree" | "search" | "version" | "locate-project" | "pkgid"
                    | "read-manifest" | "verify-project" | "help" | "--version" | "-V" => {
                        Plain(Read, "cargo looks".into())
                    }
                    "build" | "check" | "test" | "clippy" | "fmt" | "doc" | "bench" | "fetch"
                    | "update" | "add" | "remove" | "generate-lockfile" | "vendor" | "fix"
                    | "rustc" | "rustdoc" | "tarpaulin" | "nextest" => {
                        Plain(Write, format!("cargo {sub} builds in this project"))
                    }
                    "clean" => Plain(Delete, "cargo clean removes the build".into()),
                    "install" | "uninstall" => {
                        Plain(Install, "cargo install adds a program".into())
                    }
                    "publish" | "login" | "owner" | "yank" => {
                        Plain(Outside, "cargo publish reaches crates.io".into())
                    }
                    "run" => Plain(Exec, "cargo run runs the program".into()),
                    _ => Plain(Unknown, format!("cargo {sub}")),
                }
            }
            "npm" | "pnpm" | "yarn" | "bun" | "npx" | "pnpx" | "bunx" => {
                let sub = nfs.first().cloned().unwrap_or_default();
                let global = flag(args, &["-g", "--global"]);
                match sub.as_str() {
                    "ls" | "list" | "view" | "info" | "outdated" | "why" | "pack"
                        if sub != "pack" =>
                    {
                        Plain(Read, format!("{name} looks"))
                    }
                    "test" | "t" | "run" | "run-script" | "build" | "lint" | "exec" | "start" => {
                        Plain(Exec, format!("{name} {sub} runs the project's script"))
                    }
                    "install" | "i" | "add" | "ci" | "update" | "up" | "remove" | "rm"
                    | "uninstall" | "link"
                        if global =>
                    {
                        Plain(Install, format!("{name} {sub} -g adds a program"))
                    }
                    "install" | "i" | "add" | "ci" | "update" | "up" => Plain(
                        Write,
                        format!("{name} {sub} changes this project's packages"),
                    ),
                    "remove" | "rm" | "uninstall" => {
                        Plain(Delete, format!("{name} removes packages"))
                    }
                    "publish" | "login" | "adduser" | "deprecate" | "unpublish" | "owner" => {
                        Plain(Outside, format!("{name} {sub} reaches the registry"))
                    }
                    _ if name.ends_with('x') => Plain(Exec, format!("{name} runs a package")),
                    _ => Plain(Unknown, format!("{name} {sub}")),
                }
            }
            "pip" | "pip3" | "pipx" | "uv" | "uvx" | "poetry" | "conda" | "mamba" => {
                let sub = nfs.first().cloned().unwrap_or_default();
                match sub.as_str() {
                    "list" | "show" | "freeze" | "check" | "search" | "tree" | "--version"
                    | "config" => Plain(Read, format!("{name} looks")),
                    "install" | "add" | "sync" | "tool" | "lock" | "venv" | "init" => {
                        Plain(Install, format!("{name} {sub} adds packages"))
                    }
                    "uninstall" | "remove" => Plain(Delete, format!("{name} removes packages")),
                    "run" => Plain(Exec, format!("{name} run runs code")),
                    "publish" | "upload" => Plain(Outside, format!("{name} publishes")),
                    _ => Plain(Unknown, format!("{name} {sub}")),
                }
            }
            "pacman" | "yay" | "paru" | "makepkg" | "pamac" => {
                let flags: String = args
                    .iter()
                    .filter(|a| a.starts_with('-') && !a.starts_with("--"))
                    .flat_map(|a| a.chars().skip(1))
                    .collect();
                let long: Vec<&String> = args.iter().filter(|a| a.starts_with("--")).collect();
                if name == "makepkg" {
                    Plain(Install, "makepkg builds a package".into())
                } else if flags.contains('Q')
                    || flags.contains('F')
                    || long
                        .iter()
                        .any(|a| matches!(a.as_str(), "--query" | "--files"))
                    || (flags.contains('S')
                        && (flags.contains('s') || flags.contains('i'))
                        && !flags.contains('y')
                        && !flags.contains('u'))
                {
                    Plain(Read, format!("{name} looks"))
                } else if flags.contains('R') {
                    Plain(Root, "removing packages needs root".into())
                } else if name == "pacman" {
                    Plain(Root, "installing packages needs root".into())
                } else {
                    Plain(Install, format!("{name} installs packages"))
                }
            }
            "make" | "cmake" | "ninja" | "meson" | "just" | "task" | "bazel" | "gradle" | "mvn"
            | "go" | "rustc" | "gcc" | "g++" | "clang" | "zig" => {
                if name == "go"
                    && nfs.first().is_some_and(|s| {
                        matches!(s.as_str(), "version" | "env" | "list" | "doc" | "vet")
                    })
                {
                    Plain(Read, "go looks".into())
                } else {
                    Plain(Exec, format!("{name} runs a build"))
                }
            }
            "python" | "python3" | "node" | "deno" | "ruby" | "perl" | "lua" | "php" | "source"
            | "." | "eval" | "exec" | "sg" | "ssh-agent" | "osascript" | "xonsh" | "nu" => {
                if matches!(name, "python" | "python3" | "node")
                    && flag(args, &["--version", "-V", "-v"])
                    && nf.is_empty()
                {
                    Plain(Read, format!("{name} says its version"))
                } else {
                    Plain(Exec, format!("{name} runs code"))
                }
            }
            "hyprctl" => {
                let reads = nfs.first().is_some_and(|s| {
                    matches!(
                        s.as_str(),
                        "clients"
                            | "monitors"
                            | "workspaces"
                            | "activewindow"
                            | "activeworkspace"
                            | "devices"
                            | "version"
                            | "getoption"
                            | "cursorpos"
                            | "layers"
                            | "binds"
                            | "layouts"
                            | "instances"
                            | "configerrors"
                            | "globalshortcuts"
                            | "descriptions"
                            | "splash"
                            | "systeminfo"
                            | "workspacerules"
                            | "animations"
                            | "rollinglog"
                            | "decorations"
                    )
                });
                if reads {
                    Plain(Read, "hyprctl looks".into())
                } else {
                    Plain(
                        Unknown,
                        "hyprctl changes the desktop; use the windows action".into(),
                    )
                }
            }
            "nmcli" => {
                if nfs.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "show" | "status" | "list" | "general" | "monitor"
                    )
                }) && !nfs.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "up" | "down"
                            | "delete"
                            | "modify"
                            | "add"
                            | "connect"
                            | "disconnect"
                            | "reload"
                            | "radio"
                            | "edit"
                    )
                }) {
                    Plain(Read, "nmcli looks".into())
                } else {
                    Plain(Process, "nmcli changes the network".into())
                }
            }
            "journalctl" | "coredumpctl" | "systemd-analyze" | "timedatectl" | "hostnamectl"
            | "localectl" | "resolvectl" | "networkctl" => {
                if name == "journalctl"
                    && args
                        .iter()
                        .any(|a| a.starts_with("--vacuum") || a == "--rotate" || a == "--flush")
                {
                    Plain(Delete, "journalctl removes logs".into())
                } else if matches!(name, "timedatectl" | "hostnamectl" | "localectl")
                    && nfs.first().is_some_and(|s| s.starts_with("set"))
                {
                    Plain(Root, "that changes the system".into())
                } else {
                    Plain(Read, format!("{name} looks"))
                }
            }
            "omarchy"
            | "omarchy-update"
            | "omarchy-pkg-add"
            | "omarchy-pkg-remove"
            | "omarchy-theme-set"
            | "omarchy-restart-waybar" => Plain(
                Unknown,
                "an Omarchy command; use the system commands".into(),
            ),
            _ if name.starts_with('.') || name.contains('/') || words_is_path(name) => {
                Plain(Exec, format!("{name} runs a program"))
            }
            _ => Plain(Unknown, format!("{name} is a program I don't know")),
        }
    }

    fn git(&mut self, args: &[String], nfs: &[String]) -> Verdict2 {
        use Reach::*;
        use Verdict2::*;
        let rest: Vec<String> = {
            // `git -C dir sub …` and `-c k=v`: drop the global options.
            let mut r = Vec::new();
            let mut it = args.iter();
            while let Some(a) = it.next() {
                if matches!(
                    a.as_str(),
                    "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace"
                ) {
                    it.next();
                } else if a.starts_with("--git-dir=")
                    || a.starts_with("--work-tree=")
                    || a == "--no-pager"
                    || a == "-P"
                    || a == "--paginate"
                    || a == "-p"
                {
                } else {
                    r.push(a.clone());
                }
            }
            r
        };
        let sub = rest
            .iter()
            .find(|a| !a.starts_with('-'))
            .cloned()
            .unwrap_or_default();
        let after: Vec<String> = rest
            .iter()
            .skip_while(|a| **a != sub)
            .skip(1)
            .cloned()
            .collect();
        let has = |names: &[&str]| after.iter().any(|a| names.contains(&a.as_str()));
        let _ = nfs;
        match sub.as_str() {
            "status" | "log" | "diff" | "show" | "rev-parse" | "rev-list" | "ls-files"
            | "ls-tree" | "blame" | "describe" | "shortlog" | "grep" | "cat-file" | "diff-tree"
            | "diff-files" | "diff-index" | "name-rev" | "show-ref" | "show-branch"
            | "for-each-ref" | "merge-base" | "count-objects" | "check-ignore" | "version"
            | "help" | "whatchanged" | "verify-commit" | "verify-tag" | "ls-remote"
            | "annotate" | "range-diff" | "cherry" | "fsck" | "var" | "check-attr" | "reflog" => {
                if sub == "reflog" && has(&["expire", "delete"]) {
                    return Plain(Delete, "git reflog removes history".into());
                }
                if sub == "ls-remote" {
                    return Tainting("git ls-remote asks a remote".into());
                }
                Plain(Read, format!("git {sub} looks"))
            }
            "branch" => {
                if has(&["-d", "-D", "--delete", "-M", "-m", "-c", "-C"]) {
                    Plain(Delete, "git branch removes or renames a branch".into())
                } else if after.iter().any(|a| !a.starts_with('-'))
                    && !has(&[
                        "--list",
                        "-l",
                        "-a",
                        "-r",
                        "-v",
                        "-vv",
                        "--merged",
                        "--no-merged",
                        "--contains",
                    ])
                {
                    Plain(Write, "git branch makes a branch".into())
                } else {
                    Plain(Read, "git branch lists".into())
                }
            }
            "tag" => {
                if has(&["-d", "--delete"]) {
                    Plain(Delete, "git tag removes a tag".into())
                } else if after.iter().any(|a| !a.starts_with('-')) && !has(&["-l", "--list"]) {
                    Plain(Write, "git tag makes a tag".into())
                } else {
                    Plain(Read, "git tag lists".into())
                }
            }
            "remote" => {
                if after.is_empty() || has(&["-v", "show", "get-url"]) {
                    Plain(Read, "git remote lists".into())
                } else if has(&["remove", "rm", "prune"]) {
                    Plain(Delete, "git remote removes".into())
                } else {
                    Plain(Write, "git remote changes the list".into())
                }
            }
            "stash" => {
                let a = after.first().map(String::as_str).unwrap_or("push");
                match a {
                    "list" | "show" => Plain(Read, "git stash looks".into()),
                    "drop" | "clear" => Plain(Delete, "git stash drops".into()),
                    _ => Plain(Write, "git stash keeps changes aside".into()),
                }
            }
            "config" => {
                if has(&["--get", "--get-all", "--list", "-l", "--get-regexp"]) {
                    Plain(Read, "git config looks".into())
                } else if has(&["--unset", "--unset-all", "--remove-section"]) {
                    Plain(Delete, "git config removes".into())
                } else {
                    Plain(Write, "git config changes settings".into())
                }
            }
            "worktree" => match after.first().map(String::as_str) {
                Some("list") => Plain(Read, "git worktree lists".into()),
                Some("remove") | Some("prune") => Plain(Delete, "git worktree removes".into()),
                _ => Plain(Write, "git worktree makes one".into()),
            },
            "add" | "commit" | "mv" | "init" | "merge" | "rebase" | "cherry-pick" | "revert"
            | "switch" | "fetch" | "pull" | "apply" | "am" | "bisect" | "submodule" | "notes"
            | "format-patch" | "archive" | "bundle" | "gc" | "repack" | "maintenance"
            | "update-index" | "read-tree" | "write-tree" | "commit-tree" | "hash-object"
            | "mktag" | "symbolic-ref" | "update-ref" | "sparse-checkout" => {
                if sub == "gc" && has(&["--prune=now", "--aggressive"]) {
                    return Plain(Delete, "git gc prunes".into());
                }
                if sub == "pull" || sub == "fetch" || sub == "submodule" {
                    self.v.taints = true;
                }
                if sub == "rebase"
                    || sub == "merge"
                    || sub == "cherry-pick"
                    || sub == "am"
                    || sub == "revert"
                    || sub == "apply"
                {
                    return Plain(
                        Write,
                        format!("git {sub} changes the working tree and history"),
                    );
                }
                Plain(Write, format!("git {sub} changes the repository"))
            }
            "clone" => {
                self.v.taints = true;
                Plain(Write, "git clone fetches a repository".into())
            }
            "checkout" => {
                if has(&["-b", "-B", "--orphan"]) {
                    Plain(Write, "git checkout makes a branch".into())
                } else if has(&["--", "."]) || has(&["-f", "--force"]) {
                    Plain(Delete, "git checkout throws away changes to files".into())
                } else {
                    Plain(Write, "git checkout changes the working tree".into())
                }
            }
            "restore" => Plain(Delete, "git restore throws away changes to files".into()),
            "reset" => {
                if has(&["--hard", "--merge", "--keep"]) {
                    Plain(Delete, "git reset --hard throws away changes".into())
                } else {
                    Plain(Write, "git reset moves what is staged".into())
                }
            }
            "clean" => Plain(Delete, "git clean removes untracked files".into()),
            "rm" => Plain(Delete, "git rm removes files".into()),
            "filter-branch" | "filter-repo" | "replace" | "prune" => {
                Plain(Delete, format!("git {sub} rewrites history"))
            }
            "push" => Plain(
                Outside,
                "git push sends commits to another repository".into(),
            ),
            "send-email" | "request-pull" | "svn" | "credential" => {
                Plain(Outside, format!("git {sub} reaches outside"))
            }
            _ => Plain(Unknown, format!("git {sub}")),
        }
    }
}

fn words_is_path(name: &str) -> bool {
    name.starts_with('/')
        || name.starts_with("./")
        || name.starts_with("../")
        || name.starts_with("~/")
}

enum Verdict2 {
    /// One finding.
    Plain(Reach, String),
    /// A finding, and the paths it writes or removes (each checked and kept as a clobber if it exists).
    Targets(Reach, String, Vec<String>, bool),
    /// Looks, and what it prints came from outside.
    Tainting(String),
    /// Already recorded.
    Done,
}

/// What a command line can reach. Anything that can't be read is `Unknown`.
pub fn classify(line: &str, ctx: &Ctx<'_>) -> Verdict {
    let mut w = Walk {
        ctx,
        v: Verdict::default(),
        cwd: ctx.cwd.to_path_buf(),
        depth: 0,
    };
    if line.trim().is_empty() {
        w.v.add(Reach::Unknown, "an empty command");
        return w.v;
    }
    // A keyword of the shell's own language is more than a simple command.
    let first_words: Vec<&str> = line
        .split(|c: char| c.is_whitespace() || c == ';')
        .collect();
    if first_words.iter().any(|w| {
        matches!(
            *w,
            "for"
                | "while"
                | "until"
                | "if"
                | "case"
                | "select"
                | "function"
                | "do"
                | "then"
                | "fi"
                | "done"
                | "esac"
                | "coproc"
        )
    }) {
        w.v.add(Reach::Unknown, "it uses a loop, a condition or a function");
    }
    w.line(line);
    if w.v.found.is_empty() {
        w.v.add(Reach::Read, "nothing to do");
    }
    w.v
}
