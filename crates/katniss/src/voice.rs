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
}

pub fn run(cli: &crate::Cli, paths: &Paths, cmd: &VoiceCmd) -> anyhow::Result<ExitCode> {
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
        VoiceCmd::Stop => {
            let r: Value = Client::connect(&paths.socket())?.call("voice_stop", json!({}))?;
            crate::print(cli.json, &r, || "Stopped.\n".into());
        }
    }
    Ok(ExitCode::SUCCESS)
}
