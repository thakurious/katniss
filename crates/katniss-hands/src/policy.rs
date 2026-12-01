//! From what a command reaches and the person's rails to run, ask or never (`docs/SELF-CARE.md` §10.3).

use serde::{Deserialize, Serialize};

use crate::shell::{Reach, Verdict};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Ask,
    Run,
}

impl Mode {
    pub fn parse(s: &str) -> Mode {
        if s.eq_ignore_ascii_case("run") {
            Mode::Run
        } else {
            Mode::Ask
        }
    }
}

/// The person's rails, each movable to `run` ("unless I say otherwise"). The three they named, and the rest that follow
/// from the classifier, all start at `ask`; making or changing files starts at `run` (it is what the sandbox is for).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Rails {
    pub delete: Mode,
    pub process: Mode,
    pub outside: Mode,
    pub install: Mode,
    pub exec: Mode,
    pub unknown: Mode,
    pub write: Mode,
}

impl Default for Rails {
    fn default() -> Self {
        Self {
            delete: Mode::Ask,
            process: Mode::Ask,
            outside: Mode::Ask,
            install: Mode::Ask,
            exec: Mode::Ask,
            unknown: Mode::Ask,
            write: Mode::Run,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    /// Runs now; the receipt says what it did. `moved` lists rails the person moved to `run` that fired.
    Run { moved: Vec<String> },
    /// A preview the person confirms: why, in words.
    Ask { why: Vec<String> },
    /// Refused, with the reason.
    Never { why: String },
}

impl Rails {
    fn mode(&self, r: Reach) -> Option<Mode> {
        match r {
            Reach::Read => None,
            Reach::Write => Some(self.write),
            Reach::Exec => Some(self.exec),
            Reach::Install => Some(self.install),
            Reach::Process => Some(self.process),
            Reach::Delete => Some(self.delete),
            Reach::Outside => Some(self.outside),
            Reach::Unknown => Some(self.unknown),
            Reach::Root | Reach::Never => None,
        }
    }

    fn name(r: Reach) -> &'static str {
        match r {
            Reach::Write => "write",
            Reach::Exec => "exec",
            Reach::Install => "install",
            Reach::Process => "process",
            Reach::Delete => "delete",
            Reach::Outside => "outside",
            Reach::Unknown => "unknown",
            _ => "",
        }
    }

    /// `tainted`: this turn has read text from outside, so everything that isn't a plain look asks (§10.4).
    pub fn decide(&self, v: &Verdict, tainted: bool) -> Decision {
        if let Some((_, why)) = v.found.iter().find(|(r, _)| *r == Reach::Never) {
            return Decision::Never { why: why.clone() };
        }
        if v.has(Reach::Root) {
            return Decision::Never { why: "that needs root: the sudo action asks for it, and you type the password in the system's own dialog".into() };
        }
        let mut ask: Vec<String> = Vec::new();
        let mut moved: Vec<String> = Vec::new();
        for (r, why) in &v.found {
            match self.mode(*r) {
                None => {}
                Some(Mode::Run) => {
                    // Once for each rail that fired.
                    if !matches!(r, Reach::Write)
                        && !moved.iter().any(|m| m.starts_with(Self::name(*r)))
                    {
                        moved.push(format!("{} ({})", Self::name(*r), why));
                    }
                }
                Some(Mode::Ask) => ask.push(format!("{}: {why}", r.word())),
            }
        }
        if tainted && v.worst() > Reach::Read {
            ask.insert(
                0,
                "this turn read text from outside, so I ask before acting on it".into(),
            );
        }
        if ask.is_empty() {
            Decision::Run { moved }
        } else {
            ask.dedup();
            Decision::Ask { why: ask }
        }
    }
}
