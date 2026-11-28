//! Application index (D19, `LAUNCHER-PLAN.md` L2): what Omarchy's launcher lists, ranked the way
//! it ranks, launched the way it launches.

pub mod desktop_entry;
pub mod icons;
pub mod rank;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use katniss_panel_proto::{AppAction, AppRow, PathValue};

use crate::actions;
use crate::learn::{Learned, Signal};
use desktop_entry::{DesktopEntry, Locale};
use icons::IconIndex;
use rank::Rankable;

/// Where entries and hides come from. `from_env` is the live desktop; tests build their own.
#[derive(Debug, Clone)]
pub struct AppsEnv {
    pub app_dirs: Vec<PathBuf>,
    pub hide_scan_dirs: Vec<PathBuf>,
    pub desktops: Vec<String>,
    /// `$OMARCHY_PATH/default/omarchy/launcher.hides` (read-only; `AppLibrary.qml:221`).
    pub omarchy_hides: PathBuf,
    /// `$XDG_CONFIG_HOME/panel/launcher.hides`, written by `app_hide`.
    pub panel_hides: PathBuf,
    pub locale: Locale,
}

impl AppsEnv {
    pub fn from_env() -> Self {
        let omarchy = std::env::var("OMARCHY_PATH")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "/usr/share/omarchy".into());
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into()))
                    .join(".config")
            });
        Self {
            app_dirs: desktop_entry::application_dirs(),
            hide_scan_dirs: desktop_entry::hide_scan_dirs(),
            desktops: desktop_entry::desktop_names(),
            omarchy_hides: PathBuf::from(omarchy).join("default/omarchy/launcher.hides"),
            panel_hides: config.join("katniss-panel/launcher.hides"),
            locale: Locale::system(),
        }
    }

    /// Paths whose changes mean a rescan.
    pub fn watched(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = self.app_dirs.clone();
        for hides in [&self.omarchy_hides, &self.panel_hides] {
            if let Some(dir) = hides.parent() {
                out.push(dir.to_path_buf());
            }
        }
        out
    }
}

/// The visible applications, in scan order (the order `AppSearch.sortedEntries` gets them in).
pub struct AppIndex {
    entries: Vec<DesktopEntry>,
    rankables: Vec<Rankable>,
    icons: IconIndex,
    pub scanned_in: Duration,
}

/// Why an entry Quickshell lists is not shown.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct HiddenCounts {
    pub computed: usize,
    pub omarchy: usize,
    pub panel: usize,
    pub try_exec: usize,
}

impl AppIndex {
    pub fn scan(env: &AppsEnv) -> (Self, HiddenCounts) {
        let started = Instant::now();
        let all = desktop_entry::scan(&env.app_dirs, &env.locale);
        let computed = desktop_entry::computed_hides(&env.hide_scan_dirs, &env.desktops);
        let omarchy = desktop_entry::read_hides(&env.omarchy_hides);
        let panel = desktop_entry::read_hides(&env.panel_hides);
        let mut counts = HiddenCounts::default();
        let entries: Vec<DesktopEntry> = all
            .into_iter()
            .filter(|e| {
                // `AppLibrary.isHiddenEntry` (configured, then computed), then Katniss's own.
                if omarchy.contains(&e.id) {
                    counts.omarchy += 1;
                    false
                } else if computed.contains(&e.id) {
                    counts.computed += 1;
                    false
                } else if panel.contains(&e.id) {
                    counts.panel += 1;
                    false
                } else if !desktop_entry::try_exec_ok(&e.try_exec) {
                    counts.try_exec += 1;
                    false
                } else {
                    true
                }
            })
            .collect();
        let rankables = entries
            .iter()
            .map(|e| Rankable {
                id: e.id.clone(),
                name: e.name.clone(),
                generic_name: e.generic_name.clone(),
                comment: e.comment.clone(),
                keywords: e.keywords.clone(),
            })
            .collect();
        let index = Self {
            entries,
            rankables,
            icons: IconIndex::default(),
            scanned_in: started.elapsed(),
        };
        (index, counts)
    }

    pub fn set_icons(&mut self, icons: IconIndex) {
        self.icons = icons;
    }

    pub fn icons(&self) -> &IconIndex {
        &self.icons
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[DesktopEntry] {
        &self.entries
    }

    pub fn rankables(&self) -> &[Rankable] {
        &self.rankables
    }

    pub fn get(&self, id: &str) -> Option<&DesktopEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// `apps_query`. `launches` maps id → `(count, last, decayed score at last)`; `learned` maps
    /// `app:<id>` → its Raycast frecency and search terms (`crate::learn`).
    pub fn query(
        &self,
        text: &str,
        limit: usize,
        launches: &HashMap<String, Launches>,
        learned: &HashMap<String, Learned>,
        now: i64,
    ) -> Vec<AppRow> {
        let signals: Vec<Signal> = self
            .entries
            .iter()
            .map(|e| Signal::of(learned.get(&format!("app:{}", e.id)), text, now))
            .collect();
        rank::sorted(&self.rankables, text, &signals)
            .into_iter()
            .take(limit)
            .map(|r| {
                let e = &self.entries[r.index];
                AppRow {
                    learned: r.signal.to_wire(),
                    ..self.row(e, text, launches.get(&e.id))
                }
            })
            .collect()
    }

    /// The row for one app (Home's pins), or `None` when it isn't installed (or is hidden).
    pub fn row_for(&self, id: &str, launches: &HashMap<String, Launches>) -> Option<AppRow> {
        self.get(id).map(|e| self.row(e, "", launches.get(id)))
    }

    fn row(&self, e: &DesktopEntry, text: &str, launches: Option<&Launches>) -> AppRow {
        let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
        AppRow {
            id: e.id.clone(),
            name: e.name.clone(),
            generic: some(&e.generic_name),
            comment: some(&e.comment),
            icon: self
                .icons
                .resolve(&e.icon)
                .map(|p| PathValue::from_bytes(p.as_os_str().as_encoded_bytes())),
            icon_name: some(&e.icon).filter(|i| !i.starts_with('/')),
            terminal: e.terminal,
            actions: e
                .actions
                .iter()
                .map(|a| AppAction {
                    id: a.id.clone(),
                    name: a.name.clone(),
                })
                .collect(),
            source: PathValue::from_bytes(e.source.as_os_str().as_encoded_bytes()),
            launches: launches.map_or(0, |l| l.count),
            last_launched: launches.map(|l| l.last),
            matched: rank::name_matches(&e.name, text),
            learned: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Launches {
    pub count: u32,
    pub last: i64,
    /// Σ 0.5^(age/14 d) at `last`.
    pub score: f64,
}

/// The command `app_launch` runs. The app itself goes through `gtk-launch` exactly as
/// `AppLibrary.launch` does (`AppLibrary.qml:85`): inside `uwsm-app` so it lands in
/// `app-graphical.slice` (verified L0.1), keeping the `.desktop` suffix so ids like
/// `org.telegram.desktop` resolve. `gtk-launch` can't run desktop actions, so an action's `Exec`
/// is split like Quickshell does and run under `uwsm-app` (in a terminal when `Terminal=true`).
pub fn launch_argv(
    entry: &DesktopEntry,
    action: Option<&str>,
    uwsm: bool,
) -> Result<Vec<String>, String> {
    let mut argv: Vec<String> = if uwsm {
        vec!["uwsm-app".into(), "--".into()]
    } else {
        Vec::new()
    };
    match action {
        None => {
            argv.push("gtk-launch".into());
            argv.push(format!("{}.desktop", entry.id));
        }
        Some(action) => {
            let found = entry
                .actions
                .iter()
                .find(|a| a.id == action)
                .ok_or_else(|| format!("{} has no action {action}", entry.id))?;
            let exec = desktop_entry::exec_argv(&found.exec);
            if exec.is_empty() {
                return Err(format!("action {action} has no Exec"));
            }
            if entry.terminal {
                argv.push("xdg-terminal-exec".into());
            }
            argv.extend(exec);
        }
    }
    Ok(argv)
}

/// Starts the launch detached (own process group, reaped), never through a shell: ids may hold
/// spaces and quotes (`No Man's Sky`).
pub fn spawn(argv: &[String]) -> io::Result<()> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty command"))?;
    if !actions::which(program) && !Path::new(program).is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{program} is not installed"),
        ));
    }
    use std::os::unix::process::CommandExt;
    actions::spawn_reaped(
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0),
    );
    Ok(())
}

pub fn uwsm_available() -> bool {
    actions::which("uwsm-app")
}

/// `app_hide`: adds or removes the id in Katniss's own `launcher.hides` (Omarchy's file under
/// `$OMARCHY_PATH` belongs to the package and is never written). Atomic replace.
pub fn write_hide(path: &Path, id: &str, hidden: bool) -> io::Result<()> {
    let mut ids: Vec<String> = fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let normalized = |l: &str| l.strip_suffix(".desktop").unwrap_or(l).to_string();
    ids.retain(|l| normalized(l) != id);
    if hidden {
        ids.push(id.to_string());
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("hides.tmp");
    let mut text = ids.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}

/// How long a burst of `.desktop` changes (a package install) settles before one rescan.
pub const RESCAN_DEBOUNCE: Duration = Duration::from_millis(300);

/// Keeps the application-dir watches alive (dropping it stops them).
pub struct AppsWatch {
    _watcher: std::sync::Arc<std::sync::Mutex<notify::RecommendedWatcher>>,
}

/// Which dirs are watched, and through what: the dir itself (recursively) once it exists, else
/// its nearest existing ancestor (non-recursively), so the first Flatpak install or a fresh
/// `~/.local/share/applications` is seen without a restart.
#[derive(Default)]
struct Armed {
    dirs: HashSet<PathBuf>,
    /// Pending dir → the ancestor watched for it.
    ancestors: std::collections::HashMap<PathBuf, PathBuf>,
}

fn nearest_existing(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .skip(1)
        .find(|a| a.is_dir())
        .map(Path::to_path_buf)
}

/// Watches what exists now; re-run after every burst. An ancestor watched for a dir is dropped
/// once the dir itself is watched and no other pending dir needs it.
fn arm(watcher: &mut impl notify::Watcher, dirs: &[PathBuf], armed: &mut Armed) {
    use notify::RecursiveMode;
    for dir in dirs {
        if armed.dirs.contains(dir) {
            continue;
        }
        // Loop: the next level may appear between the check and the watch.
        loop {
            if dir.is_dir() {
                if watcher.watch(dir, RecursiveMode::Recursive).is_ok() {
                    armed.dirs.insert(dir.clone());
                }
                if let Some(old) = armed.ancestors.remove(dir) {
                    if !armed.ancestors.values().any(|a| *a == old) && !armed.dirs.contains(&old) {
                        let _ = watcher.unwatch(&old);
                    }
                }
                break;
            }
            let Some(anc) = nearest_existing(dir) else {
                break;
            };
            if armed.ancestors.get(dir) == Some(&anc) {
                break;
            }
            if !armed.ancestors.values().any(|a| *a == anc) {
                let _ = watcher.watch(&anc, RecursiveMode::NonRecursive);
            }
            if let Some(old) = armed.ancestors.insert(dir.clone(), anc) {
                if !armed.ancestors.values().any(|a| *a == old) {
                    let _ = watcher.unwatch(&old);
                }
            }
        }
    }
}

/// Watches the application dirs (recursively) and the dirs holding the hide files; calls
/// `on_change` once per burst. An application dir that doesn't exist yet is watched for through
/// its nearest existing ancestor.
pub fn watch(env: &AppsEnv, on_change: impl Fn() + Send + 'static) -> notify::Result<AppsWatch> {
    use notify::{RecursiveMode, Watcher};
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.is_ok_and(|e| !e.kind.is_access()) {
            let _ = tx.send(());
        }
    })?;
    let dirs = env.app_dirs.clone();
    let mut armed = Armed::default();
    arm(&mut watcher, &dirs, &mut armed);
    for hides in [&env.omarchy_hides, &env.panel_hides] {
        if let Some(dir) = hides.parent().filter(|d| d.is_dir()) {
            let _ = watcher.watch(dir, RecursiveMode::NonRecursive);
        }
    }
    let watcher = std::sync::Arc::new(std::sync::Mutex::new(watcher));
    let shared = std::sync::Arc::clone(&watcher);
    std::thread::Builder::new()
        .name("katniss-paneld-apps-watch".into())
        .spawn(move || {
            while rx.recv().is_ok() {
                // Settle: keep draining until the burst is quiet.
                while rx.recv_timeout(RESCAN_DEBOUNCE).is_ok() {}
                if let Ok(mut w) = shared.lock() {
                    arm(&mut *w, &dirs, &mut armed);
                }
                on_change();
            }
        })?;
    Ok(AppsWatch { _watcher: watcher })
}

/// Ids in a set, for tests and the doctor row.
pub fn ids(index: &AppIndex) -> HashSet<String> {
    index.entries.iter().map(|e| e.id.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn app(name: &str, extra: &str) -> String {
        format!("[Desktop Entry]\nType=Application\nName={name}\nExec=true\n{extra}")
    }

    /// The fixture tree from the L2 plan: webapp, flatpak export, `OnlyShowIn=GNOME`, missing
    /// `TryExec`, actions, localized names, a duplicate id in user and system dirs, plus hides.
    fn fixture() -> (PathBuf, AppsEnv) {
        let root = std::env::temp_dir().join(format!(
            "katniss-panel-apps-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let user = root.join("home/applications");
        let flatpak = root.join("flatpak/applications");
        let system = root.join("usr/applications");
        write(&system.join("firefox.desktop"), &app("Firefox", "GenericName=Web Browser\nActions=new-private-window;\n\n[Desktop Action new-private-window]\nName=New Private Window\nExec=firefox --private-window %u\n"));
        // User override of a system id wins.
        write(
            &system.join("nvim.desktop"),
            &app("Neovim (system)", "Terminal=true\n"),
        );
        write(
            &user.join("nvim.desktop"),
            &app("Neovim", "Terminal=true\n"),
        );
        write(
            &user.join("HEY.desktop"),
            &app("HEY", "Comment=Webapp\nIcon=/nonexistent/hey.png\n"),
        );
        write(
            &flatpak.join("org.signal.Signal.desktop"),
            &app("Signal", ""),
        );
        write(
            &system.join("gnome-only.desktop"),
            &app("GNOME Thing", "OnlyShowIn=GNOME;\n"),
        );
        write(
            &system.join("ghost.desktop"),
            &app("Ghost", "TryExec=/nonexistent/ghost\n"),
        );
        write(
            &system.join("nodisplay.desktop"),
            &app("Helper", "NoDisplay=true\n"),
        );
        write(&system.join("masked.desktop"), &app("Masked", ""));
        write(
            &user.join("masked.desktop"),
            &app("Masked", "Hidden=true\n"),
        );
        write(
            &system.join("kde/konsole.desktop"),
            &app("Konsole", "Name[de]=Konsole DE\n"),
        );
        write(
            &system.join("omarchy-hidden.desktop"),
            &app("Hidden By Omarchy", ""),
        );
        write(
            &system.join("link.desktop"),
            "[Desktop Entry]\nType=Link\nName=Site\n",
        );
        write(
            &root.join("omarchy/launcher.hides"),
            "omarchy-hidden.desktop\n",
        );
        let env = AppsEnv {
            app_dirs: vec![user.clone(), flatpak.clone(), system.clone()],
            hide_scan_dirs: vec![user, flatpak, system],
            desktops: vec!["Hyprland".into(), "omarchy".into()],
            omarchy_hides: root.join("omarchy/launcher.hides"),
            panel_hides: root.join("config/katniss-panel/launcher.hides"),
            locale: Locale::parse("de_DE.UTF-8"),
        };
        (root, env)
    }

    #[test]
    fn visible_set_matches_omarchy_rules() {
        let (root, env) = fixture();
        let (index, counts) = AppIndex::scan(&env);
        let mut got: Vec<_> = ids(&index).into_iter().collect();
        got.sort();
        assert_eq!(
            got,
            ["HEY", "firefox", "kde-konsole", "nvim", "org.signal.Signal"]
        );
        assert_eq!(index.get("nvim").unwrap().name, "Neovim", "user dir wins");
        assert_eq!(
            index.get("kde-konsole").unwrap().name,
            "Konsole DE",
            "localized, subdir id"
        );
        assert_eq!(
            counts,
            HiddenCounts {
                computed: 1,
                omarchy: 1,
                panel: 0,
                try_exec: 1
            }
        );
        let _ = fs::remove_dir_all(root);
    }

    /// A dir missing at startup (the first Flatpak) is picked up through its ancestor, then
    /// watched itself.
    #[test]
    fn watch_picks_up_dirs_created_later() {
        let root =
            std::env::temp_dir().join(format!("katniss-panel-apps-watch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let late = root.join("flatpak/exports/share/applications");
        let env = AppsEnv {
            app_dirs: vec![late.clone()],
            hide_scan_dirs: vec![],
            desktops: vec![],
            omarchy_hides: root.join("none/launcher.hides"),
            panel_hides: root.join("none2/launcher.hides"),
            locale: Locale::default(),
        };
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h = std::sync::Arc::clone(&hits);
        let _w = watch(&env, move || {
            h.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })
        .unwrap();
        let wait_for = |n: usize| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while hits.load(std::sync::atomic::Ordering::SeqCst) < n {
                assert!(Instant::now() < deadline, "no rescan #{n}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        fs::create_dir_all(&late).unwrap();
        write(&late.join("one.desktop"), &app("One", ""));
        wait_for(1);
        // Now the dir itself is watched: a second app is seen too.
        std::thread::sleep(RESCAN_DEBOUNCE);
        let before = hits.load(std::sync::atomic::Ordering::SeqCst);
        write(&late.join("two.desktop"), &app("Two", ""));
        wait_for(before + 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hide_round_trip() {
        let (root, env) = fixture();
        write_hide(&env.panel_hides, "HEY", true).unwrap();
        write_hide(&env.panel_hides, "HEY", true).unwrap();
        assert_eq!(fs::read_to_string(&env.panel_hides).unwrap(), "HEY\n");
        let (index, counts) = AppIndex::scan(&env);
        assert!(index.get("HEY").is_none());
        assert_eq!(counts.panel, 1);
        write_hide(&env.panel_hides, "HEY", false).unwrap();
        assert!(AppIndex::scan(&env).0.get("HEY").is_some());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn query_rows_and_frecency() {
        let (root, env) = fixture();
        let (index, _) = AppIndex::scan(&env);
        let none = HashMap::new();
        let unlearned = HashMap::new();
        let rows = index.query("fire", 5, &none, &unlearned, 0);
        assert_eq!(rows[0].id, "firefox");
        assert_eq!(rows[0].matched, vec![[0, 4]]);
        assert_eq!(rows[0].actions[0].id, "new-private-window");
        assert_eq!(rows[0].generic.as_deref(), Some("Web Browser"));
        let hey = &index.query("hey", 1, &none, &unlearned, 0)[0];
        assert!(hey.icon.is_none(), "missing absolute icon is dropped");
        assert!(
            hey.icon_name.is_none(),
            "absolute Icon= is not a theme name"
        );
        assert!(rows[0].learned.is_none(), "never opened");
        // Empty query: frecency first, then A–Z.
        let mut used = HashMap::new();
        used.insert(
            "nvim".to_string(),
            Launches {
                count: 3,
                last: 100,
                score: 3.0,
            },
        );
        let mut learned = HashMap::new();
        learned.insert("app:nvim".to_string(), crate::learn::record(None, 100, "e"));
        let root_rows = index.query("", 10, &used, &learned, 100);
        assert_eq!(root_rows[0].id, "nvim");
        assert_eq!(root_rows[0].launches, 3);
        assert_eq!(root_rows[1].id, "firefox");
        // "e" opened Neovim once, so Neovim leads "e" whatever the text order, and says why.
        let e = index.query("e", 10, &used, &learned, 100);
        assert_eq!(e[0].id, "nvim");
        let l = e[0].learned.as_ref().unwrap();
        assert_eq!(l.term.as_deref(), Some("exact"));
        assert!((l.frecency - 101.0).abs() < 1e-6);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn launch_commands() {
        let (root, env) = fixture();
        let (index, _) = AppIndex::scan(&env);
        let ff = index.get("firefox").unwrap();
        assert_eq!(
            launch_argv(ff, None, true).unwrap(),
            ["uwsm-app", "--", "gtk-launch", "firefox.desktop"]
        );
        assert_eq!(
            launch_argv(ff, Some("new-private-window"), true).unwrap(),
            ["uwsm-app", "--", "firefox", "--private-window"]
        );
        assert!(launch_argv(ff, Some("nope"), true).is_err());
        let _ = fs::remove_dir_all(root);
    }
}
