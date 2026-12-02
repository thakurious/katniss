//! A change's record: what was asked, what was snapshotted, what the gate said, what was staged, and every state it has
//! been in. The apply cannot start unless the record says `verified`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::layout::Part;
use crate::store::Store;
use crate::{io_at, Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Proposed,
    Snapshotted,
    Building,
    Built,
    Verified,
    Applying,
    OnProbation,
    Confirmed,
    /// Applied, then something else (another session's install) put different files over it before it was trusted.
    Superseded,
    Failed,
    RolledBack,
    RestoreFailed,
    Abandoned,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Proposed => "proposed",
            State::Snapshotted => "backed up, not started",
            State::Building => "being built",
            State::Built => "built, not checked",
            State::Verified => "checked, ready to apply",
            State::Applying => "being applied",
            State::OnProbation => "applied, being watched",
            State::Confirmed => "applied and good",
            State::Superseded => "applied, then replaced by another install",
            State::Failed => "failed its checks",
            State::RolledBack => "rolled back",
            State::RestoreFailed => "rolled back, and the restore failed",
            State::Abandoned => "abandoned",
        }
    }

    pub fn is_final(self) -> bool {
        matches!(
            self,
            State::Confirmed
                | State::Superseded
                | State::Failed
                | State::RolledBack
                | State::RestoreFailed
                | State::Abandoned
        )
    }

    fn may_become(self, to: State) -> bool {
        use State::*;
        if to == Abandoned {
            return !self.is_final() && self != Applying && self != OnProbation;
        }
        matches!(
            (self, to),
            (Proposed, Snapshotted)
                | (Snapshotted, Building)
                | (Snapshotted, Built)
                | (Snapshotted, Verified)
                | (Building, Built)
                | (Building, Failed)
                | (Built, Verified)
                | (Built, Failed)
                // A change can be checked again: after a fix, after a flaky failure, or because main moved on.
                | (Failed, Building)
                | (Built, Building)
                | (Verified, Building)
                | (Verified, Applying)
                | (Verified, Failed)
                | (Applying, OnProbation)
                | (Applying, RolledBack)
                | (Applying, RestoreFailed)
                | (OnProbation, Confirmed)
                | (OnProbation, Superseded)
                | (OnProbation, RolledBack)
                | (OnProbation, RestoreFailed)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateStep {
    pub name: String,
    pub ok: bool,
    /// The end of the step's output (what the person or the thread needs to fix it).
    #[serde(default)]
    pub output: String,
    /// How long the step took, for the person who waits on it.
    #[serde(default)]
    pub secs: u64,
}

/// A file the change will put in place: built and hashed at verify time, swapped in at apply time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedFile {
    pub part: Part,
    pub target: PathBuf,
    /// Where the built file waits (under the store's `staging/<change>/`).
    pub stage: PathBuf,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub id: String,
    pub goal: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub state: State,
    /// The snapshot to go back to (taken before the thread starts, and again before the apply).
    #[serde(default)]
    pub snapshot: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub worktree: Option<String>,
    /// The coding thread building it.
    #[serde(default)]
    pub thread: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub staged: Vec<StagedFile>,
    #[serde(default)]
    pub gate: Vec<GateStep>,
    /// Things the apply preview must say (a dependency, a rule, a gate touched).
    #[serde(default)]
    pub notices: Vec<String>,
    /// The diff's size, for the preview.
    #[serde(default)]
    pub diffstat: String,
    /// When the watch ends (unix time): set when the change goes on probation, so the watchdog can finish it if the
    /// process that was watching died (a restart, the machine going to sleep).
    #[serde(default)]
    pub probation_until: Option<i64>,
    /// The commit on `main` that carries this change once it was merged there (local only, never pushed).
    #[serde(default)]
    pub landed: Option<String>,
    pub history: Vec<(i64, State, String)>,
}

impl Change {
    pub fn new(id: &str, goal: &str, at: i64) -> Self {
        Self {
            id: id.to_string(),
            goal: goal.to_string(),
            created_at: at,
            updated_at: at,
            state: State::Proposed,
            snapshot: None,
            branch: None,
            worktree: None,
            thread: None,
            commit: None,
            staged: Vec::new(),
            gate: Vec::new(),
            notices: Vec::new(),
            diffstat: String::new(),
            probation_until: None,
            landed: None,
            history: vec![(at, State::Proposed, goal.to_string())],
        }
    }

    /// An apply whose process died leaves the change "applying" for ever; this is the one way out (`apply::recover`).
    pub fn interrupt(&mut self, at: i64, note: &str) -> Result<()> {
        if self.state != State::Applying {
            return Err(Error::Invalid(format!(
                "a change that is {} isn't mid-apply",
                self.state.word()
            )));
        }
        self.state = State::Abandoned;
        self.updated_at = at;
        self.history.push((at, State::Abandoned, note.to_string()));
        Ok(())
    }

    pub fn advance(&mut self, to: State, at: i64, note: &str) -> Result<()> {
        if !self.state.may_become(to) {
            return Err(Error::Invalid(format!(
                "a change that is {} can't become {}",
                self.state.word(),
                to.word()
            )));
        }
        self.state = to;
        self.updated_at = at;
        self.history.push((at, to, note.to_string()));
        Ok(())
    }

    /// Every staged file is still what is installed (nothing else has been put over it).
    pub fn in_place(&self) -> bool {
        !self.staged.is_empty()
            && self
                .staged
                .iter()
                .all(|f| crate::store::hash_file(&f.target).is_ok_and(|h| h == f.sha256))
    }

    /// A line in the record that isn't a state change (the merge into main).
    pub fn note(&mut self, at: i64, note: &str) {
        self.updated_at = at;
        self.history.push((at, self.state, note.to_string()));
    }

    /// Whether the apply may be offered: verified, every gate step passed, something staged.
    pub fn can_apply(&self) -> Result<()> {
        if self.state != State::Verified {
            return Err(Error::NotVerified(format!(
                "this change is {}, not checked and ready",
                self.state.word()
            )));
        }
        if self.gate.is_empty() || self.gate.iter().any(|g| !g.ok) {
            return Err(Error::NotVerified("its checks haven't all passed".into()));
        }
        if self.staged.is_empty() {
            return Err(Error::NotVerified("nothing is staged to apply".into()));
        }
        Ok(())
    }

    pub fn save(&self, store: &Store) -> Result<()> {
        store.open()?;
        store.write_atomic(
            &store.change_file(&self.id),
            serde_json::to_string_pretty(self)?.as_bytes(),
            0o600,
        )
    }

    pub fn load(store: &Store, id: &str) -> Result<Self> {
        let f = store.change_file(id);
        if id.contains('/') || !f.is_file() {
            return Err(Error::Invalid(format!("there is no change {id:?}")));
        }
        let text = std::fs::read_to_string(&f).map_err(|e| io_at(&f, e))?;
        Ok(serde_json::from_str(&text)?)
    }

    /// Every change, newest first.
    pub fn list(store: &Store) -> Vec<Change> {
        let mut out: Vec<Change> = std::fs::read_dir(store.root.join("changes"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.strip_suffix(".json")
                    .and_then(|id| Change::load(store, id).ok())
            })
            .collect();
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
        out
    }
}

/// `c-<stamp>-<slug>` for a goal said in words.
pub fn new_id(goal: &str, at: i64) -> String {
    let slug: String = {
        let mut s = String::new();
        for c in goal.chars() {
            if c.is_ascii_alphanumeric() {
                s.push(c.to_ascii_lowercase());
            } else if !s.ends_with('-') && !s.is_empty() {
                s.push('-');
            }
        }
        s.trim_end_matches('-').chars().take(24).collect::<String>()
    };
    let stamp = chrono::DateTime::from_timestamp(at, 0)
        .unwrap_or_default()
        .format("%Y%m%d-%H%M%S");
    format!("c-{stamp}-{slug}")
        .trim_end_matches('-')
        .to_string()
}
