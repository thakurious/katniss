//! Recording a call (PLAN A6.3, D12): one `pw-record` per track (`me` = the default microphone, `them` = the
//! default speakers' monitor), 16 kHz mono s16, cut into 30 s WAV segments named by the local wall-clock time
//! they began (`<dir>/<track>/YYYYmmdd-HHMMSS.wav`, what `wav::scan_track` reads) with a sidecar `index.jsonl`
//! (`{seq, start_ms, frames}` per segment, `{gap_ms}` where the recorder had to restart).
//!
//! A track restarts by itself when the default device changes or its recorder dies (restart-and-stitch). The
//! WAV header is refreshed every second, so a crash loses at most a second. Levels are measured per 100 ms for
//! the bar widget; `silent_for_ms` says how long both tracks have been quiet (auto-stop).

use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use chrono::Local;

use crate::wav::rms_dbfs;
use crate::RATE;

/// Quieter than this is silence (PLAN A6.3).
pub const SILENT_DBFS: f64 = -50.0;
/// A level below this reads as an empty meter.
const FLOOR_DBFS: f64 = -60.0;
/// Samples per level reading: 100 ms.
const LEVEL_FRAMES: usize = (RATE / 10) as usize;

#[derive(Debug, Clone)]
pub struct Tools {
    pub pw_record: PathBuf,
    pub pactl: PathBuf,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            pw_record: "pw-record".into(),
            pactl: "pactl".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Params {
    pub dir: PathBuf,
    pub meeting_id: String,
    /// False: only the `them` track (config `meetings.record_mic`).
    pub record_mic: bool,
    pub segment_secs: u32,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[derive(Default)]
struct TrackState {
    /// Latest level, dBFS × 10 (−1200 = silence).
    db10: AtomicI32,
    frames: AtomicU64,
    last_loud_ms: AtomicI64,
    segments: AtomicU64,
    degraded: Mutex<Option<String>>,
}

struct Shared {
    stop: AtomicBool,
    paused: AtomicBool,
    started_ms: i64,
    me: TrackState,
    them: TrackState,
}

pub struct Recorder {
    shared: Arc<Shared>,
    handles: Vec<JoinHandle<()>>,
    dir: PathBuf,
    mic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub me: u64,
    pub them: u64,
}

impl Recorder {
    /// Starts both recorders. The directories are made; audio is not yet flowing when this returns (see `audio_seen`).
    pub fn start(tools: &Tools, p: &Params) -> std::io::Result<Self> {
        for t in ["me", "them"] {
            std::fs::create_dir_all(p.dir.join(t))?;
        }
        let started = now_ms();
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            started_ms: started,
            me: TrackState::default(),
            them: TrackState::default(),
        });
        for t in [&shared.me, &shared.them] {
            t.db10.store(-1200, Ordering::Relaxed);
            t.last_loud_ms.store(started, Ordering::Relaxed);
        }
        let mut handles = Vec::new();
        let tracks: &[(&'static str, &'static str)] = if p.record_mic {
            &[("me", "source"), ("them", "sink")]
        } else {
            &[("them", "sink")]
        };
        for &(name, kind) in tracks {
            let (shared, tools, p) = (shared.clone(), tools.clone(), p.clone());
            handles.push(std::thread::spawn(move || {
                run_track(&shared, &tools, &p, name, kind)
            }));
        }
        Ok(Self {
            shared,
            handles,
            dir: p.dir.clone(),
            mic: p.record_mic,
        })
    }

    /// Levels of both tracks, 0..1 for a meter (−60 dBFS and below is 0).
    pub fn levels(&self) -> (f32, f32) {
        let l = |t: &TrackState| {
            let db = f64::from(t.db10.load(Ordering::Relaxed)) / 10.0;
            ((db - FLOOR_DBFS) / -FLOOR_DBFS).clamp(0.0, 1.0) as f32
        };
        (l(&self.shared.me), l(&self.shared.them))
    }

    /// Whether any audio has arrived on each track (me, them); a track that isn't recorded counts as true.
    pub fn audio_seen(&self) -> (bool, bool) {
        (
            !self.mic || self.shared.me.frames.load(Ordering::Relaxed) > 0,
            self.shared.them.frames.load(Ordering::Relaxed) > 0,
        )
    }

    /// How long every recorded track has been below `SILENT_DBFS`, in ms.
    pub fn silent_for_ms(&self, now: i64) -> i64 {
        let last = self
            .shared
            .them
            .last_loud_ms
            .load(Ordering::Relaxed)
            .max(if self.mic {
                self.shared.me.last_loud_ms.load(Ordering::Relaxed)
            } else {
                0
            });
        now - last
    }

    /// A track that keeps failing: what its recorder said.
    pub fn degraded(&self) -> Option<String> {
        [&self.shared.me, &self.shared.them]
            .iter()
            .find_map(|t| t.degraded.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    pub fn pause(&self) {
        self.shared.paused.store(true, Ordering::Relaxed);
    }

    pub fn resume(&self) {
        self.shared.paused.store(false, Ordering::Relaxed);
    }

    pub fn paused(&self) -> bool {
        self.shared.paused.load(Ordering::Relaxed)
    }

    pub fn started_ms(&self) -> i64 {
        self.shared.started_ms
    }

    /// A moment the person marked, in ms since the start (A6.3 "Mark moment").
    pub fn mark(&self) -> std::io::Result<i64> {
        let at = (now_ms() - self.shared.started_ms).max(0);
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("moments.jsonl"))?;
        writeln!(f, "{{\"ms\":{at}}}")?;
        Ok(at)
    }

    /// Ends the recording; the last segments are closed and complete when this returns.
    pub fn stop(mut self) -> Summary {
        self.shared.stop.store(true, Ordering::Relaxed);
        for h in std::mem::take(&mut self.handles) {
            let _ = h.join();
        }
        Summary {
            me: self.shared.me.segments.load(Ordering::Relaxed),
            them: self.shared.them.segments.load(Ordering::Relaxed),
        }
    }
}

/// The moments marked so far, ms since the start.
pub fn read_moments(dir: &Path) -> Vec<i64> {
    std::fs::read_to_string(dir.join("moments.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()?["ms"].as_i64())
        .collect()
}

fn default_of(tools: &Tools, kind: &str) -> String {
    Command::new(&tools.pactl)
        .arg(format!("get-default-{kind}"))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

/// Writes one track's segments and measures its level.
struct Segmenter {
    dir: PathBuf,
    index: PathBuf,
    segment_frames: u64,
    writer: Option<hound::WavWriter<BufWriter<std::fs::File>>>,
    frames: u64,
    started_ms: i64,
    seq: u64,
    /// The time the previous segment ended, for gap records.
    last_end_ms: Option<i64>,
    odd: Option<u8>,
    level: Vec<i16>,
    since_flush: u64,
}

impl Segmenter {
    fn new(dir: PathBuf, secs: u32) -> Self {
        let index = dir.join("index.jsonl");
        Self {
            dir,
            index,
            segment_frames: u64::from(secs.max(1)) * u64::from(RATE),
            writer: None,
            frames: 0,
            started_ms: 0,
            seq: 0,
            last_end_ms: None,
            odd: None,
            level: Vec::with_capacity(LEVEL_FRAMES),
            since_flush: 0,
        }
    }

    fn open(&mut self) -> std::io::Result<()> {
        let mut at = Local::now();
        // Two segments never share a name, even after a quick restart.
        let path = loop {
            let p = self.dir.join(format!("{}.wav", at.format("%Y%m%d-%H%M%S")));
            if !p.exists() {
                break p;
            }
            at += chrono::Duration::seconds(1);
        };
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let w = hound::WavWriter::create(&path, spec).map_err(std::io::Error::other)?;
        self.started_ms = at.timestamp_millis();
        if let Some(end) = self.last_end_ms.take() {
            let gap = self.started_ms - end;
            if gap > 1500 {
                self.line(&format!("{{\"gap_ms\":{gap}}}"));
            }
        }
        self.writer = Some(w);
        self.frames = 0;
        self.since_flush = 0;
        Ok(())
    }

    fn line(&self, text: &str) {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.index)
        {
            let _ = writeln!(f, "{text}");
        }
    }

    /// Closes the open segment (header final, index line written).
    fn close(&mut self) -> bool {
        let Some(w) = self.writer.take() else {
            return false;
        };
        let _ = w.finalize();
        self.line(&format!(
            "{{\"seq\":{},\"start_ms\":{},\"frames\":{}}}",
            self.seq, self.started_ms, self.frames
        ));
        self.seq += 1;
        self.last_end_ms = Some(self.started_ms + (self.frames * 1000 / u64::from(RATE)) as i64);
        true
    }

    /// Raw s16le bytes in; the level of each completed 100 ms goes to `on_level`. Returns segments completed.
    fn feed(&mut self, bytes: &[u8], mut on_level: impl FnMut(f64)) -> std::io::Result<u64> {
        let mut done = 0;
        let mut data: Vec<u8> = Vec::with_capacity(bytes.len() + 1);
        if let Some(b) = self.odd.take() {
            data.push(b);
        }
        data.extend_from_slice(bytes);
        if data.len() % 2 == 1 {
            self.odd = data.pop();
        }
        for pair in data.as_chunks::<2>().0 {
            let s = i16::from_le_bytes(*pair);
            if self.writer.is_none() {
                self.open()?;
            }
            if let Some(w) = self.writer.as_mut() {
                w.write_sample(s).map_err(std::io::Error::other)?;
            }
            self.frames += 1;
            self.since_flush += 1;
            self.level.push(s);
            if self.level.len() >= LEVEL_FRAMES {
                on_level(rms_dbfs(&self.level));
                self.level.clear();
            }
            if self.since_flush >= u64::from(RATE) {
                if let Some(w) = self.writer.as_mut() {
                    let _ = w.flush();
                }
                self.since_flush = 0;
            }
            if self.frames >= self.segment_frames && self.close() {
                done += 1;
            }
        }
        Ok(done)
    }
}

fn run_track(
    shared: &Arc<Shared>,
    tools: &Tools,
    p: &Params,
    name: &'static str,
    kind: &'static str,
) {
    let state = if name == "me" {
        &shared.me
    } else {
        &shared.them
    };
    let dir = p.dir.join(name);
    let mut seg = Segmenter::new(dir, p.segment_secs);
    let mut fails = 0;
    let tag = format!("almanacrec-{}-{name}", p.meeting_id);
    while !shared.stop.load(Ordering::Relaxed) {
        if shared.paused.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let device = default_of(tools, kind);
        let mut args: Vec<String> = [
            "--raw",
            "--rate",
            "16000",
            "--channels",
            "1",
            "--format",
            "s16",
            "-P",
        ]
        .map(String::from)
        .to_vec();
        args.push(if kind == "sink" {
            format!("node.name={tag} stream.capture.sink=true")
        } else {
            format!("node.name={tag}")
        });
        args.push("-".into());
        let err = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p.dir.join(format!("{name}.err")))
            .map_or_else(|_| Stdio::null(), Stdio::from);
        let started = std::time::Instant::now();
        let child = Command::new(&tools.pw_record)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(err)
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                *state.degraded.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(format!("{}: {e}", tools.pw_record.display()));
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        let mut out = child.stdout.take();
        let child = Arc::new(Mutex::new(child));
        let changed = Arc::new(AtomicBool::new(false));
        // Ends the recorder when the default device changes, or we are told to stop or pause.
        let watcher = {
            let (child, changed, shared, tools, device) = (
                child.clone(),
                changed.clone(),
                shared.clone(),
                tools.clone(),
                device.clone(),
            );
            std::thread::spawn(move || {
                let mut waited = 0;
                loop {
                    std::thread::sleep(Duration::from_millis(200));
                    waited += 200;
                    let dead = child
                        .lock()
                        .map(|mut c| c.try_wait().map_or(true, |s| s.is_some()))
                        .unwrap_or(true);
                    if dead {
                        return;
                    }
                    let stop = shared.stop.load(Ordering::Relaxed)
                        || shared.paused.load(Ordering::Relaxed);
                    let switched = waited % 2000 == 0 && default_of(&tools, kind) != device;
                    if stop || switched {
                        changed.store(switched, Ordering::Relaxed);
                        if let Ok(mut c) = child.lock() {
                            let _ = c.kill();
                        }
                        return;
                    }
                }
            })
        };
        let mut buf = vec![0u8; 16_384];
        if let Some(out) = out.as_mut() {
            loop {
                match out.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        state.frames.fetch_add((n / 2) as u64, Ordering::Relaxed);
                        let on_level = |db: f64| {
                            state.db10.store((db * 10.0) as i32, Ordering::Relaxed);
                            if db > SILENT_DBFS {
                                state.last_loud_ms.store(now_ms(), Ordering::Relaxed);
                            }
                        };
                        match seg.feed(&buf[..n], on_level) {
                            Ok(done) => {
                                state.segments.fetch_add(done, Ordering::Relaxed);
                            }
                            Err(e) => {
                                *state.degraded.lock().unwrap_or_else(|e| e.into_inner()) =
                                    Some(format!("can't write audio: {e}"));
                                shared.stop.store(true, Ordering::Relaxed);
                                break;
                            }
                        }
                    }
                }
            }
        }
        if let Ok(mut c) = child.lock() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = watcher.join();
        // Close the segment so a restart starts a new file; the gap goes to the index.
        if seg.close() {
            state.segments.fetch_add(1, Ordering::Relaxed);
        }
        if shared.stop.load(Ordering::Relaxed) {
            break;
        }
        // A recorder that exits within 4 s on its own is failing (PipeWire down, device gone), not finishing.
        if !changed.load(Ordering::Relaxed)
            && !shared.paused.load(Ordering::Relaxed)
            && started.elapsed() < Duration::from_secs(4)
        {
            fails += 1;
            if fails >= 3 {
                let last = std::fs::read_to_string(p.dir.join(format!("{name}.err")))
                    .ok()
                    .and_then(|t| t.lines().last().map(str::to_string))
                    .unwrap_or_default();
                *state.degraded.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(format!("{name} recorder keeps exiting: {last}"));
                std::thread::sleep(Duration::from_secs(4));
            }
        } else {
            fails = 0;
            *state.degraded.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        // Restart in a new segment.
        std::thread::sleep(Duration::from_millis(1000));
    }
    if seg.close() {
        state.segments.fetch_add(1, Ordering::Relaxed);
    }
}

/// The wall-clock end of the last segment of a recording folder, epoch ms (crash recovery: when did it stop).
pub fn last_audio_ms(dir: &Path) -> Option<i64> {
    ["me", "them"]
        .iter()
        .filter_map(|t| crate::wav::scan_track(&dir.join(t)).ok())
        .flatten()
        .map(|s| s.end_ms())
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::{scan_track, testutil::dir};
    use std::os::unix::fs::PermissionsExt;

    fn script(path: &Path, body: &str) {
        std::fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A fake PipeWire: `pw-record` writes a loud tone (1 s per second) forever; `pactl` answers from a file.
    fn fakes(d: &Path, loud: bool) -> Tools {
        let raw = d.join("tone.raw");
        let mut bytes = Vec::new();
        for i in 0..16_000 {
            let v = if loud {
                (8000.0 * (f64::from(i) * 440.0 * std::f64::consts::TAU / 16_000.0).sin()) as i16
            } else {
                0
            };
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(&raw, bytes).unwrap();
        std::fs::write(d.join("device"), "speakers\n").unwrap();
        script(
            &d.join("pw-record"),
            &format!("while true; do cat {}; sleep 1; done\n", raw.display()),
        );
        script(
            &d.join("pactl"),
            &format!("cat {}\n", d.join("device").display()),
        );
        Tools {
            pw_record: d.join("pw-record"),
            pactl: d.join("pactl"),
        }
    }

    fn params(d: &Path, mic: bool) -> Params {
        Params {
            dir: d.join("meeting"),
            meeting_id: "t1".into(),
            record_mic: mic,
            segment_secs: 2,
        }
    }

    fn wait(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(secs);
        while !f() {
            assert!(std::time::Instant::now() < end, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn both_tracks_are_cut_into_readable_segments_with_an_index_and_levels() {
        let d = dir("cap1");
        let tools = fakes(&d, true);
        let p = params(&d, true);
        let r = Recorder::start(&tools, &p).unwrap();
        wait("audio on both tracks", 10, || {
            r.audio_seen() == (true, true)
        });
        wait("a few segments", 12, || {
            scan_track(&p.dir.join("them")).map_or(0, |s| s.len()) >= 2
        });
        let (me, them) = r.levels();
        assert!(me > 0.3 && them > 0.3, "{me} {them}");
        assert!(
            r.silent_for_ms(now_ms()) < 2000,
            "loud audio is not silence"
        );
        let sum = r.stop();
        assert!(sum.me >= 2 && sum.them >= 2, "{sum:?}");
        for t in ["me", "them"] {
            let segs = scan_track(&p.dir.join(t)).unwrap();
            assert!(segs.len() >= 2);
            assert_eq!(
                segs[0].len_ms(),
                2000,
                "a full segment is segment_secs long"
            );
            let idx = std::fs::read_to_string(p.dir.join(t).join("index.jsonl")).unwrap();
            assert!(
                idx.lines().count() >= 2
                    && idx.contains("\"start_ms\"")
                    && idx.contains("\"seq\":0"),
                "{idx}"
            );
        }
    }

    #[test]
    fn a_changed_default_device_restarts_the_track_and_the_recording_goes_on() {
        let d = dir("cap2");
        let tools = fakes(&d, true);
        let p = params(&d, false);
        let r = Recorder::start(&tools, &p).unwrap();
        wait("first audio", 10, || r.audio_seen().1);
        let before = r.shared.them.frames.load(Ordering::Relaxed);
        std::fs::write(d.join("device"), "headset\n").unwrap();
        wait("the restart to bring more audio", 20, || {
            r.shared.them.frames.load(Ordering::Relaxed) > before + 3 * 16_000
        });
        assert!(
            !p.dir.join("me").join("index.jsonl").exists(),
            "record_mic = false: no me track audio"
        );
        let sum = r.stop();
        assert_eq!(sum.me, 0);
        assert!(sum.them >= 2, "{sum:?}");
        let segs = scan_track(&p.dir.join("them")).unwrap();
        assert!(segs.len() >= 3);
    }

    #[test]
    fn a_recorder_that_keeps_dying_is_reported_not_hidden() {
        let d = dir("cap3");
        let tools = fakes(&d, true);
        script(&d.join("pw-record"), "echo 'no PipeWire' >&2\nexit 1\n");
        let p = params(&d, false);
        let r = Recorder::start(&tools, &p).unwrap();
        wait("the failure to show", 20, || r.degraded().is_some());
        assert!(
            r.degraded().unwrap().contains("no PipeWire"),
            "{:?}",
            r.degraded()
        );
        assert_eq!(r.audio_seen(), (true, false));
        r.stop();
    }

    #[test]
    fn pausing_stops_the_audio_and_resuming_brings_it_back_with_a_gap_in_the_index() {
        let d = dir("cap4");
        let tools = fakes(&d, true);
        let p = params(&d, false);
        let r = Recorder::start(&tools, &p).unwrap();
        wait("first audio", 10, || r.audio_seen().1);
        r.pause();
        std::thread::sleep(Duration::from_millis(800));
        let frozen = r.shared.them.frames.load(Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(1800));
        assert_eq!(
            r.shared.them.frames.load(Ordering::Relaxed),
            frozen,
            "nothing is recorded while paused"
        );
        assert!(r.paused());
        r.resume();
        wait("audio after resume", 15, || {
            r.shared.them.frames.load(Ordering::Relaxed) > frozen + 16_000
        });
        r.stop();
        let idx = std::fs::read_to_string(p.dir.join("them/index.jsonl")).unwrap();
        assert!(idx.contains("gap_ms"), "{idx}");
    }

    #[test]
    fn silence_is_measured_and_moments_are_marked() {
        let d = dir("cap5");
        let tools = fakes(&d, false);
        let p = params(&d, true);
        let r = Recorder::start(&tools, &p).unwrap();
        wait("audio", 10, || r.audio_seen() == (true, true));
        std::thread::sleep(Duration::from_millis(1500));
        assert!(r.silent_for_ms(now_ms()) >= 1000, "silent tracks count up");
        assert_eq!(r.levels(), (0.0, 0.0));
        let at = r.mark().unwrap();
        assert!(at >= 1000);
        assert_eq!(read_moments(&p.dir), vec![at]);
        r.stop();
        assert!(last_audio_ms(&p.dir).is_some());
    }

    #[test]
    fn a_segment_killed_mid_write_is_still_readable_up_to_the_last_second() {
        let d = dir("cap6");
        let tools = fakes(&d, true);
        let mut p = params(&d, false);
        p.segment_secs = 60;
        let r = Recorder::start(&tools, &p).unwrap();
        wait("3 seconds of audio", 15, || {
            r.shared.them.frames.load(Ordering::Relaxed) > 3 * 16_000
        });
        // Not stopped: the header was refreshed each second, as after a crash.
        // (The header is rewritten once a second: a read at that instant can miss the file, so look again.)
        let mut segs = Vec::new();
        wait("a readable, unfinished segment", 10, || {
            segs = scan_track(&p.dir.join("them")).unwrap();
            segs.len() == 1 && segs[0].frames >= 16_000
        });
        assert_eq!(segs.len(), 1);
        r.stop();
    }
}
