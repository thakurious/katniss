//! `POST /v1/voice` (PLAN A33.8): hold-to-talk audio from the phone, in pieces. The phone sends ~250 ms of 16 kHz mono s16
//! PCM per request (`Content-Type: audio/L16;rate=16000;channels=1`, little-endian as the phone's own memory has it, or an
//! `audio/mp4` / `audio/webm` container when its worklet can't run), each with `X-Voice-Turn` (the phone's id for this hold),
//! `X-Voice-Seq` (rising), and on release one more with `X-Voice-Final: 1` (empty body). Sliding away sends `X-Voice-Cancel: 1`.
//!
//! The gateway keeps the pieces **in memory only** (never a file, never a log line, never a model) until the final one, then
//! hands the whole to the daemon as one `phone_voice` op, where her ears hear it and the words become a turn exactly as a typed
//! request does. The first piece also tells the daemon to warm the ears, so whisper loads while the person is still talking.
//! A hold nobody finishes is dropped after 90 seconds. Judging (what a phone may ask, the six requests a minute) is the
//! daemon's; this keeps only what the HTTP edge must: sizes, how many holds are open, and how fast pieces arrive.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use hyper::body::Incoming;
use hyper::Request;
use serde_json::json;

use super::{call_phone, err, header, read_body, reply_resp, Caller, Gateway, Resp};
use std::sync::Arc;

/// 60 s of 16 kHz s16 is 1 920 000 bytes; the phone's timer can run a chunk past it.
const MAX_BYTES: usize = 2_000_000;
/// One request's body: a piece is ~8 kB (250 ms); the last flush is never more than a few of them.
const PIECE_CAP: usize = 256 * 1024;
/// A hold nobody finishes.
const STALE: Duration = Duration::from_secs(90);
/// Open holds per device and in all (memory: 2 MB each).
const PER_DEVICE: usize = 2;
const IN_ALL: usize = 8;
/// Pieces per device per minute: a 60 s hold is ~245; a second hold in the same minute, a retry or two.
const PIECES_PER_MINUTE: usize = 600;
/// Less than this much audio (0.1 s of PCM) is no request.
const MIN_PCM_BYTES: usize = 3200;

struct Rec {
    mime: Mime,
    parts: BTreeMap<u32, Vec<u8>>,
    bytes: usize,
    last: Instant,
}

#[derive(Clone, Copy, PartialEq)]
enum Mime {
    Pcm,
    Mp4,
    Webm,
}

impl Mime {
    fn of(content_type: &str) -> Option<Mime> {
        let ct: String = content_type
            .to_lowercase()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let (kind, params) = ct.split_once(';').unwrap_or((ct.as_str(), ""));
        let has = |k: &str| params.split(';').any(|p| p == k);
        match kind {
            "audio/l16" if has("rate=16000") && has("channels=1") => Some(Mime::Pcm),
            "audio/mp4" | "audio/x-m4a" | "audio/aac" => Some(Mime::Mp4),
            "audio/webm" => Some(Mime::Webm),
            _ => None,
        }
    }
    fn word(self) -> &'static str {
        match self {
            Mime::Pcm => "pcm",
            Mime::Mp4 => "mp4",
            Mime::Webm => "webm",
        }
    }
}

#[derive(Default)]
struct Holds {
    by: HashMap<(String, String), Rec>,
    pieces: HashMap<String, VecDeque<Instant>>,
}

/// One per process: the gateway is one process, and what is here is only ever audio on its way through.
static HOLDS: LazyLock<Mutex<Holds>> = LazyLock::new(|| Mutex::new(Holds::default()));

fn holds() -> std::sync::MutexGuard<'static, Holds> {
    HOLDS.lock().unwrap_or_else(|e| e.into_inner())
}

enum Took {
    /// Kept; `first` when this piece opened the hold.
    Kept {
        first: bool,
    },
    TooLong,
    Busy,
    Fast,
}

fn take_piece(device: &str, turn: &str, seq: u32, mime: Mime, body: Vec<u8>) -> Took {
    let mut h = holds();
    let now = Instant::now();
    h.by.retain(|_, r| now.duration_since(r.last) < STALE);
    let q = h.pieces.entry(device.to_string()).or_default();
    while q
        .front()
        .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60))
    {
        q.pop_front();
    }
    if q.len() >= PIECES_PER_MINUTE {
        return Took::Fast;
    }
    q.push_back(now);
    let key = (device.to_string(), turn.to_string());
    let first = !h.by.contains_key(&key);
    if first {
        // A new hold from the same phone ends an old one it never finished (the phone started over).
        let mine: Vec<_> =
            h.by.iter()
                .filter(|((d, _), _)| d == device)
                .map(|(k, r)| (k.clone(), r.last))
                .collect();
        if mine.len() >= PER_DEVICE {
            if let Some((old, _)) = mine.into_iter().min_by_key(|(_, t)| *t) {
                h.by.remove(&old);
            }
        }
        if h.by.len() >= IN_ALL {
            return Took::Busy;
        }
        h.by.insert(
            key.clone(),
            Rec {
                mime,
                parts: BTreeMap::new(),
                bytes: 0,
                last: now,
            },
        );
    }
    let Some(r) = h.by.get_mut(&key) else {
        return Took::Busy;
    };
    if r.mime != mime {
        // The phone changed its mind mid-hold: nothing coherent can be made of that.
        h.by.remove(&key);
        return Took::Busy;
    }
    r.last = now;
    // The same seq again (a retry) replaces itself.
    let had = r.parts.get(&seq).map_or(0, Vec::len);
    if r.bytes - had + body.len() > MAX_BYTES {
        h.by.remove(&key);
        return Took::TooLong;
    }
    r.bytes = r.bytes - had + body.len();
    r.parts.insert(seq, body);
    Took::Kept { first }
}

/// The hold, taken out of memory (it is gone from here whatever happens next).
fn take_hold(device: &str, turn: &str) -> Option<Rec> {
    holds().by.remove(&(device.to_string(), turn.to_string()))
}

fn turn_id(h: &hyper::header::HeaderMap) -> Option<String> {
    let t = header(h, "x-voice-turn")?.trim();
    (!t.is_empty()
        && t.len() <= 64
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
    .then(|| t.to_string())
}

/// Standard base64 with padding (the daemon decodes it): the one place the gateway needs it, so no crate for it.
fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub(super) async fn voice(gw: &Arc<Gateway>, who: &Caller, req: Request<Incoming>) -> Resp {
    let h = req.headers().clone();
    let Some(turn) = turn_id(&h) else {
        return err(400, "bad_request", "", "That recording had no name.");
    };
    if header(&h, "x-voice-cancel") == Some("1") {
        drop(take_hold(&who.device, &turn));
        return reply_resp(json!({"ok": true, "cancelled": true}), &[]);
    }
    let Some(mime) = Mime::of(header(&h, "content-type").unwrap_or("")) else {
        return err(
            415,
            "bad_request",
            "unsupported",
            "I can't hear that kind of recording. Type your request, or use the keyboard's dictation key.",
        );
    };
    let seq: u32 = header(&h, "x-voice-seq")
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    let last = header(&h, "x-voice-final") == Some("1");
    let body = match read_body(req, PIECE_CAP).await {
        Ok(b) => b.to_vec(),
        Err(r) => return r,
    };
    // A piece, or the last one (which carries nothing, or the last of the audio).
    if !body.is_empty() || !last {
        match take_piece(&who.device, &turn, seq, mime, body) {
            Took::Kept { first } => {
                if first && !last {
                    // Whisper loads while she is still being talked to (as the talk key does). Its answer is no one's business.
                    let (gw, device) = (gw.clone(), who.device.clone());
                    tokio::spawn(async move {
                        let _ = gw
                            .daemon
                            .once(
                                json!({"scope": "phone", "device": device}),
                                "phone_voice",
                                json!({"stage": "begin"}),
                            )
                            .await;
                    });
                }
            }
            Took::TooLong => {
                return err(
                    413,
                    "bad_request",
                    "too_long",
                    "That was longer than a minute. Hold the mic for less and try again.",
                )
            }
            Took::Fast => {
                return err(
                    429,
                    "busy",
                    "rate_limited",
                    "Slow down a little. Try again in a moment.",
                )
            }
            Took::Busy => {
                return err(
                    429,
                    "busy",
                    "in_flight",
                    "She's busy hearing something else. Try again in a moment.",
                )
            }
        }
    }
    if !last {
        return reply_resp(json!({"ok": true}), &[]);
    }
    let Some(rec) = take_hold(&who.device, &turn) else {
        return err(
            404,
            "not_found",
            "no_recording",
            "I didn't get any of that. Hold the mic and try again.",
        );
    };
    let mut audio = Vec::with_capacity(rec.bytes);
    for part in rec.parts.values() {
        audio.extend_from_slice(part);
    }
    if rec.mime == Mime::Pcm && audio.len() < MIN_PCM_BYTES {
        return err(
            400,
            "bad_request",
            "too_short",
            "That was too short. Hold the mic while you talk.",
        );
    }
    let params = json!({"turn": turn, "mime": rec.mime.word(), "audio": base64(&audio)});
    drop(audio);
    match call_phone(gw, who, "phone_voice", params).await {
        Ok(v) => reply_resp(v, &[]),
        Err(r) => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard_alphabet_and_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
    }

    #[test]
    fn only_the_phones_own_formats_are_heard() {
        assert!(Mime::of("audio/L16;rate=16000;channels=1") == Some(Mime::Pcm));
        assert!(Mime::of("audio/L16; rate=16000; channels=1") == Some(Mime::Pcm));
        assert!(Mime::of("audio/L16;rate=44100;channels=1").is_none());
        assert!(Mime::of("audio/L16;rate=16000;channels=2").is_none());
        assert!(Mime::of("audio/mp4") == Some(Mime::Mp4));
        assert!(Mime::of("audio/webm;codecs=opus") == Some(Mime::Webm));
        assert!(Mime::of("application/json").is_none());
    }

    #[test]
    fn pieces_join_in_order_a_retry_replaces_itself_and_a_minute_is_the_cap() {
        let dev = "dev-t1";
        assert!(matches!(
            take_piece(dev, "t1", 1, Mime::Pcm, vec![3; 4]),
            Took::Kept { first: true }
        ));
        assert!(matches!(
            take_piece(dev, "t1", 0, Mime::Pcm, vec![1; 4]),
            Took::Kept { first: false }
        ));
        // A retry of piece 1 with the same bytes counts once.
        assert!(matches!(
            take_piece(dev, "t1", 1, Mime::Pcm, vec![3; 4]),
            Took::Kept { first: false }
        ));
        let rec = take_hold(dev, "t1").expect("the hold");
        assert_eq!(rec.bytes, 8);
        let joined: Vec<u8> = rec.parts.values().flatten().copied().collect();
        assert_eq!(joined, [1, 1, 1, 1, 3, 3, 3, 3]);
        assert!(take_hold(dev, "t1").is_none(), "taken once");
        // Over the cap: the hold is dropped, not kept.
        assert!(matches!(
            take_piece("dev-t2", "t2", 0, Mime::Pcm, vec![0; 200_000]),
            Took::Kept { .. }
        ));
        let mut over = Took::Fast;
        for s in 1..20 {
            over = take_piece("dev-t2", "t2", s, Mime::Pcm, vec![0; 200_000]);
            if matches!(over, Took::TooLong) {
                break;
            }
        }
        assert!(matches!(over, Took::TooLong));
        assert!(take_hold("dev-t2", "t2").is_none());
    }

    #[test]
    fn a_phone_that_starts_over_ends_the_hold_it_never_finished() {
        let dev = "dev-t3";
        for t in ["a", "b", "c"] {
            assert!(matches!(
                take_piece(dev, t, 0, Mime::Pcm, vec![0; 8]),
                Took::Kept { first: true }
            ));
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(take_hold(dev, "a").is_none(), "the oldest was dropped");
        assert!(take_hold(dev, "b").is_some());
        assert!(take_hold(dev, "c").is_some());
    }

    #[test]
    fn turn_ids_are_plain() {
        let mut h = hyper::header::HeaderMap::new();
        h.insert("x-voice-turn", "3f2c-AB_9".parse().unwrap());
        assert_eq!(turn_id(&h).as_deref(), Some("3f2c-AB_9"));
        h.insert("x-voice-turn", "a b".parse().unwrap());
        assert!(turn_id(&h).is_none());
        h.insert("x-voice-turn", "../x".parse().unwrap());
        assert!(turn_id(&h).is_none());
    }
}
