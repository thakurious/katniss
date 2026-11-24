//! The recorder's segment files: `<dir>/<track>/YYYYMMDD-HHMMSS.wav`, named by the local wall-clock time
//! the segment started (`scripts/almanac-rec`, D18), 16 kHz mono s16, about 30 s each.

use std::path::{Path, PathBuf};

use chrono::{Local, NaiveDateTime, TimeZone};

use crate::RATE;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seg {
    pub path: PathBuf,
    /// Epoch milliseconds of the first sample.
    pub start_ms: i64,
    pub frames: u64,
}

impl Seg {
    pub fn len_ms(&self) -> i64 {
        (self.frames * 1000 / u64::from(RATE)) as i64
    }
    pub fn end_ms(&self) -> i64 {
        self.start_ms + self.len_ms()
    }
}

/// Epoch milliseconds of a segment file name, or None for a file that isn't one.
pub fn parse_name(name: &str) -> Option<i64> {
    let stem = name.strip_suffix(".wav")?;
    let t = NaiveDateTime::parse_from_str(stem, "%Y%m%d-%H%M%S").ok()?;
    Some(Local.from_local_datetime(&t).earliest()?.timestamp() * 1000)
}

/// Every readable segment of a track directory, oldest first. A file that can't be read (the recorder
/// was killed mid-write) is skipped, not an error: the rest is still a meeting.
pub fn scan_track(dir: &Path) -> std::io::Result<Vec<Seg>> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e),
    };
    for e in entries {
        let path = e?.path();
        let Some(start_ms) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(parse_name)
        else {
            continue;
        };
        let Ok(r) = hound::WavReader::open(&path) else {
            continue;
        };
        let spec = r.spec();
        if spec.sample_rate != RATE || spec.channels != 1 || spec.bits_per_sample != 16 {
            continue;
        }
        let frames = u64::from(r.duration());
        if frames > 0 {
            out.push(Seg {
                path,
                start_ms,
                frames,
            });
        }
    }
    out.sort_by_key(|s| s.start_ms);
    Ok(out)
}

/// Root-mean-square level of a block of samples, in dBFS (−120 for silence).
pub fn rms_dbfs(samples: &[i16]) -> f64 {
    if samples.is_empty() {
        return -120.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    let rms = (sum / samples.len() as f64).sqrt() / 32768.0;
    if rms <= 0.0 {
        -120.0
    } else {
        (20.0 * rms.log10()).max(-120.0)
    }
}

/// The loudest 1 s block of a segment, in dBFS: how a silent track is told from a spoken one.
pub fn peak_dbfs(path: &Path) -> Option<f64> {
    let mut r = hound::WavReader::open(path).ok()?;
    let samples: Vec<i16> = r.samples::<i16>().filter_map(Result::ok).collect();
    samples
        .chunks(RATE as usize)
        .map(rms_dbfs)
        .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))))
}

#[cfg(test)]
pub(crate) mod testutil {
    use std::path::{Path, PathBuf};

    pub fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("almanac-audio-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A WAV of `secs` seconds: a 440 Hz tone at `amp`, or silence for 0.
    pub fn write(path: &Path, secs: f64, amp: i16) {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..(secs * 16_000.0) as usize {
            let t = i as f64 / 16_000.0;
            let v = f64::from(amp) * (t * 440.0 * std::f64::consts::TAU).sin();
            w.write_sample(v as i16).unwrap();
        }
        w.finalize().unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;

    #[test]
    fn names_parse_in_local_time_and_others_are_ignored() {
        let t = parse_name("20261119-151020.wav").unwrap();
        let again = parse_name("20261119-151050.wav").unwrap();
        assert_eq!(again - t, 30_000);
        assert!(parse_name("notes.txt").is_none());
        assert!(parse_name("20261119-151020.wav.part").is_none());
    }

    #[test]
    fn scan_orders_segments_and_skips_broken_files() {
        let d = dir("scan");
        write(&d.join("20261119-151050.wav"), 30.0, 3000);
        write(&d.join("20261119-151020.wav"), 30.0, 3000);
        std::fs::write(d.join("20261119-151120.wav"), b"RIFF").unwrap();
        std::fs::write(d.join("readme.txt"), b"x").unwrap();
        let segs = scan_track(&d).unwrap();
        assert_eq!(segs.len(), 2);
        assert!(segs[0].start_ms < segs[1].start_ms);
        assert_eq!(segs[0].len_ms(), 30_000);
        assert!(scan_track(&d.join("missing")).unwrap().is_empty());
    }

    #[test]
    fn levels() {
        assert_eq!(rms_dbfs(&[]), -120.0);
        assert_eq!(rms_dbfs(&[0; 100]), -120.0);
        let loud = rms_dbfs(&[16384; 100]);
        assert!((loud + 6.02).abs() < 0.05, "{loud}");
        let d = dir("peak");
        write(&d.join("a.wav"), 3.0, 0);
        assert_eq!(peak_dbfs(&d.join("a.wav")), Some(-120.0));
        write(&d.join("b.wav"), 3.0, 10_000);
        assert!(peak_dbfs(&d.join("b.wav")).unwrap() > -20.0);
    }
}
