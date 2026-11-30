//! katniss-phonon: a warm Phonon voice for Katniss (D63; Gradium's Phonon 31m, Apache-2.0, through the `ptts` crate,
//! MIT OR Apache-2.0, on the CPU). The same line protocol as katniss-tts (native/katniss-tts.cpp), so katnissd's
//! voice_warm drives it unchanged:
//!   READY <ms> 24000         on stderr after loading (the model and the voice), and one warm-up line
//!   FIRST <ms>               when a line's first audio chunk is ready (from reading the line)
//!   DONE <ms> <audio_s>      when the line is finished
//! With <out> "-", audio goes to stdout as it is made: chunks of 24 kHz mono f32le, each after its length in bytes
//! (u32 LE), and a zero length after every line; else each line is written to <out><n>.wav. SIGUSR1 stops the line
//! being spoken (its stream is dropped, which stops the model). A line "@<take>\t<text>" is spoken as <text> (moods are
//! the daemon's business). Measured here (2026-11-30): first audio 30–60 ms, 6.6 x faster than real time on one core.
//!
//!   katniss-phonon <model_dir> <voice.safetensors> <out|-> [threads] [temperature]

use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use ptts::checkpoint::{Checkpoint, ResolveOptions};
use ptts::preprocess::Lang;
use ptts::synth::{DeviceKind, Quant, SpeechOptions};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_usr1(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

fn put(out: &mut impl Write, samples: &[f32]) -> std::io::Result<()> {
    out.write_all(&((samples.len() * 4) as u32).to_le_bytes())?;
    for s in samples {
        out.write_all(&s.to_le_bytes())?;
    }
    out.flush()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!(
            "usage: {} <model_dir> <voice.safetensors> <out|-> [threads] [temperature]",
            args[0]
        );
        std::process::exit(2);
    }
    // SAFETY: the handler only stores to an atomic.
    unsafe {
        libc::signal(libc::SIGUSR1, on_usr1 as *const () as libc::sighandler_t);
    }
    let t0 = Instant::now();
    let threads: usize = args.get(4).and_then(|t| t.parse().ok()).unwrap_or(2);
    let temperature: Option<f32> = args.get(5).and_then(|t| t.parse().ok());
    xn::set_num_threads(threads);
    let fail = |what: &str, e: &dyn std::fmt::Display| -> ! {
        eprintln!("ERROR {what}: {e}");
        std::process::exit(1);
    };
    let checkpoint = Checkpoint::resolve(
        &args[1],
        ResolveOptions {
            quant: Quant::Q80,
            weights: None,
        },
    )
    .unwrap_or_else(|e| fail("can't read the model", &e));
    let mut builder = checkpoint
        .builder(Lang::En)
        .device(DeviceKind::Cpu)
        .add_voice("katniss", &args[2])
        .voice("katniss");
    if let Some(t) = temperature {
        builder = builder.temperature(t);
    }
    let tts = builder
        .build()
        .unwrap_or_else(|e| fail("can't load the voice", &e));
    let rate = tts.sample_rate();
    let opts = SpeechOptions::default().voice("katniss");
    // The voice is primed once and kept (a fresh request feeds the voice's 10 s prompt again: first audio 100-370 ms
    // instead of tens of ms, measured 2026-11-30); each line gets its own seed so lines don't all sound alike.
    let session = tts
        .session_default(&opts)
        .unwrap_or_else(|e| fail("can't prime the voice", &e));
    // Warm the graphs once so the first real line pays no first-run cost.
    let _ = session.stream("Ready.").map(|s| s.for_each(drop));
    eprintln!("READY {} {rate}", t0.elapsed().as_millis());
    let pcm = args[3] == "-";
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut n = 0usize;
    let mut n_lines = 0u64;
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line == "exit" {
            break;
        }
        let text = match line.strip_prefix('@').and_then(|r| r.split_once('\t')) {
            Some((_, t)) => t,
            None => line,
        };
        STOP.store(false, Ordering::SeqCst);
        n_lines += 1;
        let t = Instant::now();
        let (mut first, mut made, mut whole) = (true, 0usize, Vec::new());
        match session.stream_seeded(text, 0x6b61_746e + n_lines) {
            Ok(stream) => {
                for chunk in stream {
                    let chunk = match chunk {
                        Ok(c) => c,
                        Err(e) => {
                            eprintln!("ERROR {e}");
                            break;
                        }
                    };
                    if first {
                        eprintln!("FIRST {}", t.elapsed().as_millis());
                        first = false;
                    }
                    made += chunk.len();
                    if pcm {
                        if put(&mut out, &chunk).is_err() {
                            return;
                        }
                    } else {
                        whole.extend_from_slice(&chunk);
                    }
                    if STOP.load(Ordering::SeqCst) {
                        break; // dropping the stream stops the model
                    }
                }
            }
            Err(e) => eprintln!("ERROR {e}"),
        }
        if pcm {
            if out
                .write_all(&0u32.to_le_bytes())
                .and_then(|_| out.flush())
                .is_err()
            {
                return;
            }
        } else {
            let path = format!("{}{n}.wav", args[3]);
            n += 1;
            if let Err(e) = ptts::wav::write_wav_file(&path, &whole, rate) {
                eprintln!("ERROR {e}");
            }
        }
        eprintln!(
            "DONE {} {:.2}",
            t.elapsed().as_millis(),
            made as f64 / rate as f64
        );
    }
}
