//! Meeting audio (PLAN A6): reading the 30 s segments the recorder writes, cutting them into windows for
//! the speech worker, running whisper.cpp, and removing the remote voice the microphone heard (echo).
//! Nothing here touches the database or the network.

pub mod capture;
pub mod detect;
pub mod diarize;
pub mod echo;
pub mod wav;
pub mod whisper;
pub mod window;

/// The sample rate of every recording (16 kHz mono s16).
pub const RATE: u32 = 16_000;
