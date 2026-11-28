//! Who spoke when on the other side of a call (PLAN A6.5, P-D14 → D21). `katniss-diarize` (native/, built against
//! sherpa-onnx) runs as a child process per window, so its memory goes back when it exits. Each window gives
//! segments and a voice embedding per speaker; `Clusterer` joins the speakers of different windows into one set
//! by cosine similarity, and `speaker_at` puts a name on a stretch of transcript.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;

/// Two voices this alike (cosine) are the same person across windows.
pub const SAME_VOICE: f32 = 0.60;
/// A remembered voiceprint this close names a voice (PLAN A6.5).
pub const KNOWN_VOICE: f32 = 0.75;

#[derive(Debug, Clone)]
pub struct Config {
    pub bin: PathBuf,
    pub segmentation: PathBuf,
    pub embedding: PathBuf,
    pub threshold: f32,
    pub threads: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Seg {
    pub start_ms: i64,
    pub end_ms: i64,
    pub speaker: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Voice {
    pub id: usize,
    pub seconds: f64,
    /// Empty when the voice spoke for less than a second.
    pub embedding: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Diarization {
    pub segments: Vec<Seg>,
    pub voices: Vec<Voice>,
}

pub fn parse(text: &str) -> Result<Diarization, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("diarization output: {e}"))?;
    let segments = v["segments"]
        .as_array()
        .ok_or("no segments")?
        .iter()
        .filter_map(|s| {
            Some(Seg {
                start_ms: (s["start"].as_f64()? * 1000.0) as i64,
                end_ms: (s["end"].as_f64()? * 1000.0) as i64,
                speaker: usize::try_from(s["speaker"].as_i64()?).ok()?,
            })
        })
        .collect();
    let voices = v["speakers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            Some(Voice {
                id: usize::try_from(s["id"].as_i64()?).ok()?,
                seconds: s["seconds"].as_f64()?,
                embedding: s["embedding"]
                    .as_array()?
                    .iter()
                    .filter_map(|x| x.as_f64().map(|f| f as f32))
                    .collect(),
            })
        })
        .collect();
    Ok(Diarization { segments, voices })
}

#[derive(Debug)]
pub enum RunError {
    Interrupted,
    Failed(String),
}

/// Runs the helper on one WAV. Killed when `stop` is set; a helper killed by a signal is an interruption.
pub fn run(c: &Config, wav: &Path, stop: &AtomicBool) -> Result<Diarization, RunError> {
    let libs = c.bin.parent().map(Path::to_path_buf).unwrap_or_default();
    let ld = match std::env::var("LD_LIBRARY_PATH") {
        Ok(old) if !old.is_empty() => format!("{}:{old}", libs.display()),
        _ => libs.display().to_string(),
    };
    let mut child = Command::new(&c.bin)
        .env("LD_LIBRARY_PATH", ld)
        .arg(wav)
        .arg(&c.segmentation)
        .arg(&c.embedding)
        .arg(c.threads.max(1).to_string())
        .arg(c.threshold.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| RunError::Failed(format!("{}: {e}", c.bin.display())))?;
    // Read both pipes on threads so a full pipe never stalls the child.
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let t_out = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(o) = out.as_mut() {
            let _ = std::io::Read::read_to_string(o, &mut s);
        }
        s
    });
    let t_err = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = err.as_mut() {
            let _ = std::io::Read::read_to_string(e, &mut s);
        }
        s
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {}
            Err(e) => return Err(RunError::Failed(e.to_string())),
        }
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(RunError::Interrupted);
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let stdout = t_out.join().unwrap_or_default();
    let stderr = t_err.join().unwrap_or_default();
    if status.code().is_none() {
        return Err(RunError::Interrupted);
    }
    if !status.success() {
        return Err(RunError::Failed(format!(
            "katniss-diarize exited {status}: {}",
            stderr.lines().last().unwrap_or("")
        )));
    }
    parse(&stdout).map_err(RunError::Failed)
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

/// A voice found in the whole meeting.
#[derive(Debug, Clone, PartialEq)]
pub struct Global {
    pub seconds: f64,
    pub embedding: Vec<f32>,
}

/// Joins the voices of the windows of one meeting into one set.
#[derive(Debug, Default)]
pub struct Clusterer {
    pub globals: Vec<Global>,
    /// `(global voice, start, end)` in meeting time, ms.
    pub segments: Vec<(usize, i64, i64)>,
}

impl Clusterer {
    /// Adds a window (its segments are relative to `offset_ms`). A voice with no embedding (too short) is left out.
    pub fn add(&mut self, offset_ms: i64, d: &Diarization) {
        let mut map: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        for v in d.voices.iter().filter(|v| !v.embedding.is_empty()) {
            let best = self
                .globals
                .iter()
                .enumerate()
                .map(|(i, g)| (i, cosine(&g.embedding, &v.embedding)))
                .filter(|(_, c)| *c >= SAME_VOICE)
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let to = match best {
                Some((i, _)) => {
                    let g = &mut self.globals[i];
                    // The running mean, weighted by how long each voice spoke.
                    let (wa, wb) = (g.seconds as f32, v.seconds as f32);
                    for (x, y) in g.embedding.iter_mut().zip(&v.embedding) {
                        *x = (*x * wa + y * wb) / (wa + wb).max(f32::EPSILON);
                    }
                    g.seconds += v.seconds;
                    i
                }
                None => {
                    self.globals.push(Global {
                        seconds: v.seconds,
                        embedding: v.embedding.clone(),
                    });
                    self.globals.len() - 1
                }
            };
            map.insert(v.id, to);
        }
        for s in &d.segments {
            if let Some(&g) = map.get(&s.speaker) {
                self.segments
                    .push((g, offset_ms + s.start_ms, offset_ms + s.end_ms));
            }
        }
    }

    /// Removes voices that spoke less than `secs` altogether, and their segments.
    pub fn drop_short(&mut self, secs: f64) {
        let keep: Vec<bool> = self.globals.iter().map(|g| g.seconds >= secs).collect();
        let mut new_index = vec![usize::MAX; keep.len()];
        let mut next = 0;
        for (i, k) in keep.iter().enumerate() {
            if *k {
                new_index[i] = next;
                next += 1;
            }
        }
        let mut i = 0;
        self.globals.retain(|_| {
            i += 1;
            keep[i - 1]
        });
        self.segments.retain(|s| keep[s.0]);
        for s in &mut self.segments {
            s.0 = new_index[s.0];
        }
    }

    /// Voice numbers reordered so 0 is the one who spoke most: `order[global] = rank`.
    pub fn ranks(&self) -> Vec<usize> {
        let mut idx: Vec<usize> = (0..self.globals.len()).collect();
        idx.sort_by(|&a, &b| self.globals[b].seconds.total_cmp(&self.globals[a].seconds));
        let mut rank = vec![0; idx.len()];
        for (r, g) in idx.into_iter().enumerate() {
            rank[g] = r;
        }
        rank
    }

    /// The (global) voice that covers most of `[start, end)`, if any covers at least a third of it.
    pub fn speaker_at(&self, start: i64, end: i64) -> Option<usize> {
        let mut by: std::collections::HashMap<usize, i64> = std::collections::HashMap::new();
        for &(g, a, b) in &self.segments {
            let ov = b.min(end) - a.max(start);
            if ov > 0 {
                *by.entry(g).or_default() += ov;
            }
        }
        let (g, ov) = by.into_iter().max_by_key(|(_, ov)| *ov)?;
        (ov * 3 >= (end - start).max(1)).then_some(g)
    }
}

/// A voice embedding as bytes (f32 little-endian) and back, for the database.
pub fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

pub fn from_blob(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(id: usize, secs: f64, e: &[f32]) -> Voice {
        Voice {
            id,
            seconds: secs,
            embedding: e.to_vec(),
        }
    }

    const OUT: &str = r#"{"seconds":34.0,"segments":[{"start":0.03,"end":2.76,"speaker":0},{"start":2.76,"end":7.81,"speaker":1},{"start":8.0,"end":8.6,"speaker":2}],
        "speakers":[{"id":0,"seconds":15.5,"embedding":[1.0,0.0]},{"id":1,"seconds":11.0,"embedding":[0.0,1.0]},{"id":2,"seconds":0.6,"embedding":[]}]}"#;

    #[test]
    fn helper_output_is_parsed() {
        let d = parse(OUT).unwrap();
        assert_eq!(d.segments.len(), 3);
        assert_eq!(
            d.segments[0],
            Seg {
                start_ms: 30,
                end_ms: 2760,
                speaker: 0
            }
        );
        assert_eq!(d.voices[1], v(1, 11.0, &[0.0, 1.0]));
        assert!(d.voices[2].embedding.is_empty());
        assert!(parse("nope").is_err() && parse("{}").is_err());
    }

    #[test]
    fn cosine_and_blobs() {
        assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(cosine(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
        assert_eq!(cosine(&[], &[]), 0.0);
        assert_eq!(cosine(&[1.0], &[1.0, 2.0]), 0.0);
        let e = vec![0.5f32, -1.25, 3.0];
        assert_eq!(from_blob(&to_blob(&e)), e);
    }

    #[test]
    fn voices_of_different_windows_are_joined_by_how_alike_they_sound() {
        let mut c = Clusterer::default();
        // Window one: A speaks most, B less. Window two: the numbering is the other way round.
        c.add(
            0,
            &Diarization {
                segments: vec![
                    Seg {
                        start_ms: 0,
                        end_ms: 4000,
                        speaker: 0,
                    },
                    Seg {
                        start_ms: 4000,
                        end_ms: 6000,
                        speaker: 1,
                    },
                ],
                voices: vec![v(0, 4.0, &[1.0, 0.1]), v(1, 2.0, &[0.0, 1.0])],
            },
        );
        c.add(
            600_000,
            &Diarization {
                segments: vec![
                    Seg {
                        start_ms: 0,
                        end_ms: 3000,
                        speaker: 0,
                    },
                    Seg {
                        start_ms: 3000,
                        end_ms: 9000,
                        speaker: 1,
                    },
                ],
                voices: vec![v(0, 3.0, &[0.05, 1.0]), v(1, 6.0, &[0.95, 0.1])],
            },
        );
        assert_eq!(c.globals.len(), 2, "two people, not four");
        assert_eq!(c.segments.len(), 4);
        // The same global voice covers 0..4000 in window one and 603000..609000 in window two.
        assert_eq!(c.segments[0].0, c.segments[3].0);
        assert_eq!(c.segments[1].0, c.segments[2].0);
        assert_eq!(c.ranks(), vec![0, 1], "voice A spoke 10 s, B 8 s");
        assert_eq!(c.speaker_at(500, 3500), Some(c.segments[0].0));
        assert_eq!(c.speaker_at(603_500, 608_000), Some(c.segments[3].0));
        assert_eq!(c.speaker_at(100_000, 101_000), None, "nobody spoke there");
        // A line that mostly overlaps nobody is not labelled.
        assert_eq!(c.speaker_at(5900, 9000), None);
    }

    #[test]
    fn voices_that_barely_spoke_are_dropped_with_their_segments_and_the_rest_renumbered() {
        let mut c = Clusterer::default();
        c.add(
            0,
            &Diarization {
                segments: vec![
                    Seg {
                        start_ms: 0,
                        end_ms: 2000,
                        speaker: 0,
                    },
                    Seg {
                        start_ms: 2000,
                        end_ms: 4000,
                        speaker: 1,
                    },
                    Seg {
                        start_ms: 4000,
                        end_ms: 9000,
                        speaker: 2,
                    },
                ],
                voices: vec![
                    v(0, 3.0, &[1.0, 0.0, 0.0]),
                    v(1, 40.0, &[0.0, 1.0, 0.0]),
                    v(2, 25.0, &[0.0, 0.0, 1.0]),
                ],
            },
        );
        c.drop_short(20.0);
        assert_eq!(c.globals.len(), 2);
        assert_eq!(c.segments, vec![(0, 2000, 4000), (1, 4000, 9000)]);
        assert_eq!(
            c.speaker_at(100, 1900),
            None,
            "the dropped voice's lines are nobody's"
        );
        assert_eq!(c.ranks(), vec![0, 1]);
    }

    #[test]
    fn a_voice_too_short_to_embed_is_left_out() {
        let mut c = Clusterer::default();
        c.add(
            0,
            &Diarization {
                segments: vec![Seg {
                    start_ms: 0,
                    end_ms: 600,
                    speaker: 2,
                }],
                voices: vec![v(2, 0.6, &[])],
            },
        );
        assert!(c.globals.is_empty() && c.segments.is_empty());
    }

    #[test]
    fn a_missing_helper_is_a_clear_error_and_stop_is_honoured() {
        let c = Config {
            bin: "/nonexistent/katniss-diarize".into(),
            segmentation: "s".into(),
            embedding: "e".into(),
            threshold: 0.5,
            threads: 1,
        };
        match run(&c, Path::new("x.wav"), &AtomicBool::new(false)) {
            Err(RunError::Failed(m)) => assert!(m.contains("nonexistent"), "{m}"),
            other => panic!("{other:?}"),
        }
        let dir = std::env::temp_dir().join(format!("katniss-diar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let slow = dir.join("slow");
        std::fs::write(&slow, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&slow, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let c2 = Config { bin: slow, ..c };
        assert!(matches!(
            run(&c2, Path::new("x.wav"), &AtomicBool::new(true)),
            Err(RunError::Interrupted)
        ));
    }
}
