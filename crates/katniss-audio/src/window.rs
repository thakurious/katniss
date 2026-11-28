//! Cutting a track into windows for the speech worker (PLAN A6.5: "long meetings: process in 10-minute
//! windows; memory bounded"). A window is a run of consecutive segments; a short gap between two
//! segments is filled with silence so times stay true, a long one starts a new window.

use std::path::Path;

use crate::wav::Seg;
use crate::RATE;

pub const WINDOW_MS: i64 = 10 * 60 * 1000;
/// A gap up to this long is padded with silence inside a window; longer starts a new window.
pub const PAD_MS: i64 = 30_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub seg: usize,
    /// Where the segment starts inside the window.
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    /// Epoch milliseconds of the window's first sample.
    pub start_ms: i64,
    pub len_ms: i64,
    pub parts: Vec<Part>,
}

impl Window {
    pub fn end_ms(&self) -> i64 {
        self.start_ms + self.len_ms
    }
}

/// `segs` must be sorted by start (`wav::scan_track` does). Overlapping segments are laid end to end.
pub fn plan(segs: &[Seg], window_ms: i64) -> Vec<Window> {
    let mut out: Vec<Window> = Vec::new();
    for (i, s) in segs.iter().enumerate() {
        let fits = out.last().is_some_and(|w| {
            let gap = s.start_ms - w.end_ms();
            gap <= PAD_MS && w.len_ms < window_ms
        });
        if !fits {
            out.push(Window {
                start_ms: s.start_ms,
                len_ms: 0,
                parts: Vec::new(),
            });
        }
        let w = out.last_mut().expect("a window was just pushed");
        let at = (s.start_ms - w.start_ms).max(w.len_ms);
        w.parts.push(Part { seg: i, at_ms: at });
        w.len_ms = at + s.len_ms();
    }
    out
}

/// Writes the window as one WAV (silence in the gaps).
pub fn render(w: &Window, segs: &[Seg], out: &Path) -> Result<(), String> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(out, spec).map_err(|e| e.to_string())?;
    let mut written: u64 = 0;
    for p in &w.parts {
        let want = (p.at_ms as u64) * u64::from(RATE) / 1000;
        for _ in written..want {
            writer.write_sample(0i16).map_err(|e| e.to_string())?;
        }
        written = written.max(want);
        let seg = &segs[p.seg];
        let mut r = hound::WavReader::open(&seg.path)
            .map_err(|e| format!("{}: {e}", seg.path.display()))?;
        for s in r.samples::<i16>() {
            writer
                .write_sample(s.map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            written += 1;
        }
    }
    writer.finalize().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::testutil::*;
    use std::path::PathBuf;

    fn seg(start_ms: i64, secs: u64) -> Seg {
        Seg {
            path: PathBuf::new(),
            start_ms,
            frames: secs * 16_000,
        }
    }

    #[test]
    fn consecutive_segments_share_a_window_until_it_is_full() {
        let segs: Vec<Seg> = (0..45).map(|i| seg(i * 30_000, 30)).collect();
        let w = plan(&segs, WINDOW_MS);
        assert_eq!(w.len(), 3, "45 x 30 s = 22.5 min in 10 min windows");
        assert_eq!(w[0].parts.len(), 20);
        assert_eq!(w[0].len_ms, 600_000);
        assert_eq!(w[1].start_ms, 600_000);
        assert_eq!(w[2].end_ms(), 1_350_000);
    }

    #[test]
    fn a_short_gap_is_padded_and_a_long_one_splits() {
        let segs = vec![seg(0, 30), seg(40_000, 30), seg(500_000, 30)];
        let w = plan(&segs, WINDOW_MS);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].parts[1].at_ms, 40_000, "10 s of silence between");
        assert_eq!(w[1].start_ms, 500_000);
    }

    #[test]
    fn overlapping_segments_are_laid_end_to_end() {
        let segs = vec![seg(0, 30), seg(20_000, 30)];
        let w = plan(&segs, WINDOW_MS);
        assert_eq!(w[0].parts[1].at_ms, 30_000);
        assert_eq!(w[0].len_ms, 60_000);
    }

    #[test]
    fn render_pads_the_gap_with_silence() {
        let d = dir("render");
        write(&d.join("a.wav"), 2.0, 8000);
        write(&d.join("b.wav"), 2.0, 8000);
        let mk = |n: &str, start| Seg {
            path: d.join(n),
            start_ms: start,
            frames: 32_000,
        };
        let segs = vec![mk("a.wav", 0), mk("b.wav", 5_000)];
        let w = plan(&segs, WINDOW_MS);
        render(&w[0], &segs, &d.join("w.wav")).unwrap();
        let r = hound::WavReader::open(d.join("w.wav")).unwrap();
        assert_eq!(r.duration(), 7 * 16_000);
        let s: Vec<i16> = hound::WavReader::open(d.join("w.wav"))
            .unwrap()
            .samples::<i16>()
            .map(Result::unwrap)
            .collect();
        assert!(s[3 * 16_000..4 * 16_000].iter().all(|&v| v == 0));
        assert!(s[5 * 16_000..].iter().any(|&v| v != 0));
    }
}
