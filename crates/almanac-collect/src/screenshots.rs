//! Screenshots (PLAN A2.7): new image files in `sources.screenshots_dir` become `screenshot` events
//! with the path and time. Only names and sizes are read: never the pixels, never the file contents,
//! and nothing about them leaves the machine (§1.10). Attaching them to the session or meeting that
//! was running is A3.3. A scan per minute instead of inotify: the dir is flat and small.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use almanac_core::store::{self, NewEvent, RunReport};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use serde_json::json;

use crate::Ctx;

const SOURCE: &str = "screenshot";
const EXTS: &[&str] = &["png", "jpg", "jpeg", "webp"];

pub fn run(ctx: &Ctx<'_>) -> Result<RunReport, String> {
    let mut report = RunReport::default();
    let dir = ctx.paths.expand(&ctx.config.sources.screenshots_dir);
    if !dir.is_dir() {
        report.note = Some(format!("{} doesn't exist", dir.display()));
        return Ok(report);
    }
    let mut files = Vec::new();
    list(&dir, 0, &mut files);
    files.sort();
    let since = ctx.since();
    let db = |e: rusqlite::Error| format!("database: {e}");
    for f in files {
        report.seen += 1;
        let Ok(meta) = std::fs::metadata(&f) else {
            continue;
        };
        let name = f
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let ts = name_time(&name, ctx).unwrap_or_else(|| meta.mtime());
        if ts < since {
            continue;
        }
        let path = f.to_string_lossy();
        let payload = json!({"path": path, "name": name, "bytes": meta.len()});
        let e = NewEvent {
            ts,
            kind: "screenshot",
            source: SOURCE,
            source_ref: &path,
            project_id: None,
            payload: &payload,
        };
        if store::insert_event(ctx.conn, ctx.clock, &e).map_err(db)? {
            report.records += 1;
        }
    }
    Ok(report)
}

/// Image files named like a screenshot, at most one folder down (`Pictures/Screenshots`).
fn list(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.filter_map(Result::ok) {
        let p = e.path();
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() && depth == 0 {
            list(&p, 1, out);
        } else if t.is_file() && is_screenshot(&p) {
            out.push(p);
        }
    }
}

fn is_screenshot(p: &Path) -> bool {
    let name = p
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().to_ascii_lowercase());
    let ext_ok = p
        .extension()
        .is_some_and(|e| EXTS.contains(&e.to_string_lossy().to_ascii_lowercase().as_str()));
    ext_ok && (name.starts_with("screenshot") || name.starts_with("screen shot"))
}

/// `screenshot-2026-08-28_15-02-27.png` or `screenshot_20260801_215250.jpg`, in local time.
fn name_time(name: &str, ctx: &Ctx<'_>) -> Option<i64> {
    let digits: String = name.chars().filter(char::is_ascii_digit).collect();
    if digits.len() < 14 {
        return None;
    }
    let d = NaiveDate::from_ymd_opt(
        digits[0..4].parse().ok()?,
        digits[4..6].parse().ok()?,
        digits[6..8].parse().ok()?,
    )?;
    let t = NaiveTime::from_hms_opt(
        digits[8..10].parse().ok()?,
        digits[10..12].parse().ok()?,
        digits[12..14].parse().ok()?,
    )?;
    ctx.clock
        .tz
        .from_local_datetime(&NaiveDateTime::new(d, t))
        .earliest()
        .map(|dt| dt.timestamp())
}

/// Times of screenshots in the window, for the backfill dry run.
pub fn times(ctx: &Ctx<'_>, since: i64) -> Vec<i64> {
    let dir = ctx.paths.expand(&ctx.config.sources.screenshots_dir);
    let mut files = Vec::new();
    list(&dir, 0, &mut files);
    files
        .iter()
        .filter_map(|f| {
            let name = f
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            name_time(&name, ctx).or_else(|| std::fs::metadata(f).ok().map(|m| m.mtime()))
        })
        .filter(|t| *t >= since)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{write, Env};

    // 2026-11-19 12:00 UTC = 17:30 IST.
    const NOW: i64 = 1_795_089_600;

    #[test]
    fn new_screenshots_become_events_once_and_only_names_matter() {
        let mut env = Env::new("shots");
        let pics = env.home().join("Pictures");
        env.config.sources.screenshots_dir = "~/Pictures".into();
        write(
            &pics.join("screenshot-2026-11-19_15-02-27.png"),
            "not really a png",
        );
        write(&pics.join("screenshot_20261119_160000.jpg"), "x");
        write(
            &pics.join("Screenshots/screenshot-2026-11-18_10-00-00.png"),
            "x",
        );
        write(&pics.join("screenshot-2026-08-01_10-00-00.png"), "x"); // outside the 7-day window
        write(&pics.join("holiday.png"), "x");
        write(
            &pics.join("Wallpapers/screenshot-2026-11-19_10-00-00.png"),
            "x",
        ); // folder is scanned one level
        let r = run(&env.ctx(NOW)).unwrap();
        assert_eq!(r.errors, 0);
        assert_eq!(env.count("events"), 4);
        let ts: i64 = env
            .conn
            .query_row(
                "SELECT ts FROM events WHERE source_ref LIKE '%15-02-27%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        // 15:02:27 IST on 2026-11-19 = 09:32:27 UTC.
        assert_eq!(ts, 1_795_089_600 - (12 * 3600) + (9 * 3600 + 32 * 60 + 27));
        let day: String = env
            .conn
            .query_row("SELECT day FROM events WHERE ts=?1", [ts], |r| r.get(0))
            .unwrap();
        assert_eq!(day, "2026-11-19");
        let r2 = run(&env.ctx(NOW + 60)).unwrap();
        assert_eq!((r2.records, env.count("events")), (0, 4));
        // A new one appears later.
        write(&pics.join("screenshot-2026-11-19_17-00-00.png"), "x");
        assert_eq!(run(&env.ctx(NOW + 120)).unwrap().records, 1);
        let payload: String = env
            .conn
            .query_row("SELECT payload FROM events LIMIT 1", [], |r| r.get(0))
            .unwrap();
        assert!(payload.contains("\"bytes\""));
    }

    #[test]
    fn a_missing_directory_is_a_note() {
        let mut env = Env::new("shots-none");
        env.config.sources.screenshots_dir = "~/Nowhere".into();
        let r = run(&env.ctx(NOW)).unwrap();
        assert!(r.note.unwrap().contains("doesn't exist"));
    }

    #[test]
    fn name_parsing_handles_both_forms_and_rejects_others() {
        let env = Env::new("shots-name");
        let c = env.ctx(NOW);
        assert!(name_time("screenshot-2026-08-28_15-02-27.png", &c).is_some());
        assert_eq!(
            name_time("screenshot-2026-08-28_15-02-27.png", &c),
            name_time("screenshot_20260828_150227.jpg", &c)
        );
        assert!(name_time("screenshot-bdfdabe.png", &c).is_none());
        assert!(name_time("screenshot-2026-13-45_99-99-99.png", &c).is_none());
    }
}
