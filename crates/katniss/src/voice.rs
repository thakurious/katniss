//! `katniss voice …` (A17.11, D45): Katniss's voices. `list` and `preview` ask the daemon (the same ops Katniss and the
//! assistant use); `use` saves `assistant.voice` like `katniss settings set`, with the voice named as a person says it.

use std::process::ExitCode;

use clap::Subcommand;
use katniss_core::paths::Paths;
use katniss_core::voices;
use serde_json::{json, Value};

use crate::client::Client;

#[derive(Subcommand)]
pub enum VoiceCmd {
    /// Every voice, how deep and clear it is, and the one Katniss uses now.
    List,
    /// Hear a voice: `katniss voice preview vera` (default: the current one).
    Preview {
        voice: Option<String>,
        /// What to say instead of the sample line.
        #[arg(long)]
        text: Option<String>,
    },
    /// Make it Katniss's voice: `katniss voice use "low and even"`.
    Use { voice: String },
    /// Stop a preview that is playing.
    Stop,
    /// What happened in a conversation, moment by moment: the key, her ears, her thinking, each line of her voice (how
    /// fast it was made, where the player ran dry, what else was busy), and the Island. `--turns 3` shows more.
    Trace {
        /// The conversation (default: the last one).
        #[arg(long)]
        conversation: Option<i64>,
        /// How many of its last turns.
        #[arg(long, default_value_t = 1)]
        turns: usize,
        /// Every voice chunk, not only the gaps.
        #[arg(long)]
        all: bool,
    },
    /// Teach her your voice, from recordings of you (16 kHz mono WAVs; default: the requests you recorded for the
    /// speech benchmark). Turn on "Katniss acts only on your voice" afterwards.
    Enroll { paths: Vec<String> },
}

pub fn run(cli: &crate::Cli, paths: &Paths, cmd: &VoiceCmd) -> anyhow::Result<ExitCode> {
    if let VoiceCmd::Trace {
        conversation,
        turns,
        all,
    } = cmd
    {
        return crate::trace::show(cli, paths, *conversation, *turns, *all);
    }
    if let VoiceCmd::Enroll { paths: wavs } = cmd {
        let mut p = json!({});
        if !wavs.is_empty() {
            p["paths"] = json!(wavs);
        }
        let r = Client::connect(&paths.socket())?.call_slow(
            "voiceprint_enroll",
            p,
            std::time::Duration::from_secs(120),
        )?;
        crate::print(cli.json, &r, || {
            format!("{}\n", r["said"].as_str().unwrap_or("Done."))
        });
        return Ok(ExitCode::SUCCESS);
    }
    match cmd {
        VoiceCmd::List => {
            let r = Client::connect(&paths.socket())?.call("voice_list", json!({}))?;
            crate::print(cli.json, &r, || {
                let mut out = String::new();
                for v in r["voices"].as_array().into_iter().flatten() {
                    out.push_str(&format!(
                        "{} {:<18} {:<28} {:>4} Hz {:>3} % clear\n",
                        if v["current"] == json!(true) {
                            "*"
                        } else {
                            " "
                        },
                        v["id"].as_str().unwrap_or(""),
                        v["label"].as_str().unwrap_or(""),
                        v["pitch_hz"],
                        v["clarity"]
                    ));
                }
                out
            });
        }
        VoiceCmd::Preview { voice, text } => {
            let mut p = json!({});
            if let Some(v) = voice {
                p["voice"] = json!(v);
            }
            if let Some(t) = text {
                p["text"] = json!(t);
            }
            let r = Client::connect(&paths.socket())?.call_slow(
                "voice_preview",
                p,
                std::time::Duration::from_secs(30),
            )?;
            crate::print(cli.json, &r, || {
                format!("{}\n", r["said"].as_str().unwrap_or("Playing."))
            });
        }
        VoiceCmd::Use { voice } => {
            let Some(v) = voices::by_name(voice) else {
                anyhow::bail!(
                    "no voice called {voice:?}; the voices are: {}",
                    voices::LABELS.join(", ")
                );
            };
            crate::settings::change(cli, paths, "assistant.voice", Some(&v.id.to_string()))?;
        }
        VoiceCmd::Enroll { .. } | VoiceCmd::Trace { .. } => {}
        VoiceCmd::Stop => {
            let r: Value = Client::connect(&paths.socket())?.call("voice_stop", json!({}))?;
            crate::print(cli.json, &r, || "Stopped.\n".into());
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// `katniss listen …` (A17.4, A17.6): the talk key. Bound by `katniss setup keys` with Omarchy's `o.bind_hold`: the
/// key going down runs `start`, letting go runs `stop`. `cancel` drops what was heard.
#[derive(Subcommand)]
pub enum ListenCmd {
    /// Open the mic: Katniss listens until `stop` (60 s at most).
    Start,
    /// Stop listening and hand her what was said.
    Stop,
    /// Stop listening and drop it: nothing runs.
    Cancel,
}

pub fn listen(cli: &crate::Cli, paths: &Paths, cmd: &ListenCmd) -> anyhow::Result<ExitCode> {
    let op = match cmd {
        ListenCmd::Start => "listen_start",
        ListenCmd::Stop => "listen_stop",
        ListenCmd::Cancel => "listen_cancel",
    };
    let mut c = Client::connect(&paths.socket())?;
    let r = c.call_slow(op, json!({}), std::time::Duration::from_secs(30))?;
    crate::print(cli.json, &r, || {
        let heard = r["heard"].as_str().unwrap_or("");
        if heard.is_empty() {
            format!("{}\n", r["said"].as_str().unwrap_or("Okay."))
        } else {
            format!("Heard: {heard}\n")
        }
    });
    Ok(ExitCode::SUCCESS)
}
