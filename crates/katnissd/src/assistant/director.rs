//! The director (PLAN A22, D56): Katniss as the middle-man. Every request goes, as heard, to one persistent model
//! session a day, which decides what was meant, which topic (tab) it belongs to, which tools to use, what to say and
//! what to show, and drives the console through its tools. The host keeps the body and the rails: the ears and the
//! voice, the screen and the "now" in every message, drawing the console, the session's life (resumed after a
//! restart, compacted when long), and safety: redaction, previews, and the yes/no gate (D31: a bare yes or no while a
//! preview of the topic in front waits is matched here, run here, and given to her as a note; she never confirms).
//!
//! A turn starts in the session's own conversation (never a tab) and moves into its topic as soon as her reply's first
//! line (`topic: <title>`) or her `topic_open` call names it. Topics are conversations of the engine (`Conv` with
//! `topic`), so the console, the cards, the floor and the journal work on them as they did on streams.
//!
//! One turn runs at a time (one session). A new request while she works interrupts her (spike S3: the session keeps
//! everything); she hears what she had done with the new words. News reported by tasks reaches her at a pause, and she
//! decides whether and how to say it (D56 (9)).

use std::collections::VecDeque;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use katniss_core::capabilities::Target;
use katniss_core::proto::{self, Code};
use katniss_llm::assistant::{self as model, Line, TurnEnd};
use katniss_llm::director::{self as dm, TopicLine};
use rusqlite::params;
use serde_json::{json, Map, Value};

use super::brain::{self, Brain};
use super::engine::{self as eng, lock, Conv, Proposal, State, Turn, ENGINE};
use super::mouth::{self, slot, Kind};
use super::{floor, speech};
use crate::state::{now, Daemon};

type Tx = tokio::sync::mpsc::UnboundedSender<Value>;

/// A tab the person chose themselves stays in front this long, even while she answers elsewhere (D55 (5) amended).
const CHOSE: Duration = Duration::from_secs(8);
/// At most one `say` line this often.
const SAY_EVERY: Duration = Duration::from_millis(2500);

/// Nothing said for this long while she works, and nothing said yet this turn: the host says one plain line (D74). Found in
/// the audit of 2026-12-01: 30 of 121 spoken requests heard no word for over ten seconds (the worst 54 s, 30 steps), because
/// her opening line before the tools was optional and she often skipped it. Six seconds at first (D74); three since the two
/// real days of 2026-12-01/02 (D76): her own first words came after 6 s in 73% of the turns that used tools, and before the
/// host's line existed a quarter of those turns had no spoken word at all before the answer.
const SILENT_FIRST: Duration = Duration::from_secs(3);
/// ... and, once she has spoken, how long a silence in a long chain may last before the next such line.
const SILENT_AGAIN: Duration = Duration::from_secs(15);

/// Whether the host says its line now: she is working and has been quiet long enough. `said_any`: something was said in this
/// turn already; `since_line`: how long ago the host's own last line was; `tool_started`: she began a tool call (the stream
/// says so while its arguments are still being written) without having said a word, so there is nothing to wait for (D76).
fn silence_line_due(
    quiet: Duration,
    said_any: bool,
    since_line: Option<Duration>,
    tool_started: bool,
) -> bool {
    let need = if said_any {
        SILENT_AGAIN
    } else if tool_started {
        Duration::ZERO
    } else {
        SILENT_FIRST
    };
    quiet >= need && since_line.is_none_or(|t| t >= SILENT_AGAIN)
}

/// What the host says, never a result and never a guess at what she is doing: the first words of a turn, then the "still"
/// lines (`narrate::still`).
fn silence_line(n: usize) -> String {
    if n == 0 {
        // Not the one just said, nor one of the last few (the daemon's history keeps them).
        let pool: Vec<String> = super::ack::HOST_FIRST
            .iter()
            .map(|s| s.to_string())
            .collect();
        let mut h = super::ack::HISTORY
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(l) = h.pick("host_first", &pool, super::ack::roll()) {
            return l;
        }
    }
    let pool = super::narrate::still(0, None);
    pool[(now() as usize + n) % pool.len()].clone()
}

/// Whether the director runs her (`assistant.mode`).
pub fn on(d: &Daemon) -> bool {
    eng::config(d).assistant.mode == "director"
}

/// Today's session.
struct Sess {
    /// `assistant_sessions.id`.
    row: i64,
    /// Its own conversation: the tag of her tool calls, where a turn waits for its topic.
    conv: i64,
    day: String,
    /// The model process's session id.
    claude: String,
    /// Start it with `--resume` (today's session, after a restart).
    resume: bool,
    brain: Option<Brain>,
    starting: bool,
    /// The last request's context, in tokens (A22.3: compacted past `assistant.compact_tokens`).
    context: i64,
    /// What the first message of a fresh session carries over (a compaction's carry-over, or what the day held).
    carry: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Why {
    /// The person said, typed or clicked something.
    Person,
    /// The host ran the person's yes or no: she says the outcome.
    Outcome,
    /// News at a pause: she decides whether to say it.
    News,
}

struct Req {
    heard: String,
    /// voice, typed, cli, click; news for news.
    source: String,
    speak: bool,
    doubt: Vec<(String, f64)>,
    notes: Vec<String>,
    tx: Option<Tx>,
    why: Why,
    t0: Instant,
    /// The person spoke about the preview in front: if she makes a new one, the one waiting is dropped.
    replace: bool,
    /// What waited for the person's answer in the topic in front when their words arrived: hers to answer for them
    /// with `answer_preview` when their words answer it (D57 (2)).
    gate: Option<(i64, Vec<Proposal>)>,
    /// Typed in the console (A23, D58): it stays in the tab in front, and what it asks runs without a yes.
    text: bool,
    /// What the person attached to it (A24, D59): file paths.
    attachments: Vec<String>,
    /// The id the phone gave this request (A33): the turn keeps it wherever it moves, so the phone follows it.
    tag: Option<String>,
}

/// The preview the running turn may answer for the person (D57 (2)): set from the person's own request, used once.
struct Gate {
    conv: i64,
    proposals: Vec<Proposal>,
    heard: String,
    used: bool,
}

#[derive(Default)]
struct Dir {
    sess: Option<Sess>,
    /// The conversation the running turn is in (the session's, then its topic's).
    running: Option<i64>,
    /// The runner thread is up.
    runner: bool,
    queue: VecDeque<Req>,
    /// The person asked something new (or said stop) while she works: her turn is cut short.
    interrupt: bool,
    /// For her next message.
    notes: Vec<String>,
    last_say: Option<Instant>,
    /// Previews waiting in the topic the running turn moved into: kept unless she replaces them.
    carried: Vec<Proposal>,
    /// Topics the host made because she named none (`PLACEHOLDER`): her next title names them.
    placeholders: Vec<i64>,
    /// The running turn's: what waited for the person's answer when they spoke.
    gate: Option<Gate>,
    /// The running turn was typed in text mode (A23, D58).
    text: bool,
    /// The running turn is the person's own request (not news, an outcome or a routine's report): what it asks of
    /// their coding threads, Jira and Slack runs without a yes (D64).
    person: bool,
    /// The running turn was spoken and the ears were unsure of some of its words: what she writes to another person from
    /// them waits for the person's yes (D64 amended by D74).
    doubtful: bool,
    /// The running turn came from the phone (A33.4): what only the laptop may do is refused when she calls it.
    phone: bool,
    /// ... from the Siri Shortcut (A33.12): D64's run-at-once does not apply, what it changes waits for a tap in the app.
    shortcut: bool,
    /// The running phone turn's tag (`Turn::tag`), so a refusal can be told to the request that made it.
    tag: String,
}

static DIR: LazyLock<Mutex<Dir>> = LazyLock::new(Default::default);
/// One session is made at a time.
static ENSURE: Mutex<()> = Mutex::new(());

fn uuid4() -> String {
    use std::io::Read;
    let mut b = [0u8; 16];
    let ok = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .is_ok();
    if !ok {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        b = (t ^ (u128::from(std::process::id()) << 64)).to_le_bytes();
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: Vec<String> = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        h[0..4].concat(),
        h[4..6].concat(),
        h[6..8].concat(),
        h[8..10].concat(),
        h[10..16].concat()
    )
}

fn norm(t: &str) -> String {
    t.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

// ---- the session ---------------------------------------------------------------------------------------------------

/// Today's session, made (or found, after a restart) if needed. Returns its conversation.
fn ensure_session(d: &Arc<Daemon>) -> Result<i64, String> {
    let _one = lock(&ENSURE);
    let today = d.clock.day_key(now());
    let old = {
        let mut g = lock(&DIR);
        match &g.sess {
            Some(s) if s.day == today => return Ok(s.conv),
            Some(_) if g.running.is_some() => return Ok(g.sess.as_ref().map_or(0, |s| s.conv)),
            Some(_) => g.sess.take(),
            None => None,
        }
    };
    if let Some(mut o) = old {
        if let Some(b) = o.brain.take() {
            b.stop();
        }
        end_session(d, o.row, "day", None);
    }
    // Today's session still open (the daemon restarted): resumed (A22.3, spike S4).
    let open: Option<(i64, i64, String)> = d
        .db()
        .query_row(
            "SELECT id, conversation, claude_session FROM assistant_sessions
             WHERE day = ?1 AND ended_at IS NULL ORDER BY id DESC LIMIT 1",
            [&today],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let sess = match open {
        Some((row, conv, claude)) => Sess {
            row,
            conv,
            day: today.clone(),
            claude,
            resume: true,
            brain: None,
            starting: false,
            context: 0,
            carry: None,
        },
        None => new_session(d, &today, None)?,
    };
    let conv = sess.conv;
    {
        let mut convs = lock(&ENGINE.convs);
        let c = convs.entry(conv).or_insert_with(|| Conv::new(conv, false));
        c.session = true;
        // The turns it already has keep their numbers: after a restart it started again at 1 and collided with them
        // (found 2026-12-02: the evening of 2026-12-01 was overwritten in the log).
        let last: i64 = d
            .db()
            .query_row(
                "SELECT COALESCE(MAX(n), 0) FROM assistant_turns WHERE conversation = ?1",
                [conv],
                |r| r.get(0),
            )
            .unwrap_or(0);
        c.n = c.n.max(last);
    }
    load_topics(d, &today);
    lock(&DIR).sess = Some(sess);
    Ok(conv)
}

/// A fresh session for `day` (the first of the day, after a compaction, or when resuming failed), carrying over what
/// it is given, else what the day's topics held.
fn new_session(d: &Arc<Daemon>, day: &str, carry: Option<String>) -> Result<Sess, String> {
    let conv = {
        let prev: Option<i64> = d
            .db()
            .query_row(
                "SELECT conversation FROM assistant_sessions WHERE day = ?1 ORDER BY id DESC LIMIT 1",
                [day],
                |r| r.get(0),
            )
            .ok();
        match prev {
            // The same day keeps its tag: what her calls in the old session made stays hers.
            Some(c) => c,
            None => eng::new_conversation(d, "voice", false)?,
        }
    };
    let carry = carry.or_else(|| day_so_far(d, day));
    let claude = uuid4();
    let row = {
        let db = d.db();
        db.execute(
            "INSERT INTO assistant_sessions(day, conversation, claude_session, started_at) VALUES(?1, ?2, ?3, ?4)",
            params![day, conv, claude, now()],
        )
        .map_err(|e| e.to_string())?;
        db.last_insert_rowid()
    };
    Ok(Sess {
        row,
        conv,
        day: day.to_string(),
        claude,
        resume: false,
        brain: None,
        starting: false,
        context: 0,
        carry,
    })
}

fn end_session(d: &Daemon, row: i64, why: &str, carry: Option<&str>) {
    let _ = d.db().execute(
        "UPDATE assistant_sessions SET ended_at = ?2, ended_why = ?3, carry = COALESCE(?4, carry) WHERE id = ?1",
        params![row, now(), why, carry.map(eng::redacted)],
    );
}

/// What the day's topics held, for a fresh session that can't resume: each topic's last few exchanges.
fn day_so_far(d: &Daemon, day: &str) -> Option<String> {
    let db = d.db();
    let carry: Option<String> = db
        .query_row(
            "SELECT carry FROM assistant_sessions WHERE day = ?1 AND carry IS NOT NULL ORDER BY id DESC LIMIT 1",
            [day],
            |r| r.get(0),
        )
        .ok()
        .flatten();
    let topics: Vec<(i64, String)> = db
        .prepare(
            "SELECT conversation, title FROM assistant_topics WHERE day = ?1 ORDER BY conversation",
        )
        .and_then(|mut st| {
            st.query_map([day], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })
        .unwrap_or_default();
    let mut out = String::new();
    if let Some(c) = carry {
        out.push_str(&c);
        out.push('\n');
    }
    for (conv, title) in topics {
        let turns: Vec<(String, String)> = db
            .prepare(
                "SELECT heard, COALESCE(say, '') FROM assistant_turns WHERE conversation = ?1 ORDER BY n DESC LIMIT 4",
            )
            .and_then(|mut st| {
                st.query_map([conv], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect()
            })
            .unwrap_or_default();
        if turns.is_empty() {
            continue;
        }
        out.push_str(&format!("Topic {conv} \"{title}\":\n"));
        for (heard, say) in turns.into_iter().rev() {
            out.push_str(&format!("- they: \"{heard}\" / me: \"{say}\"\n"));
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

/// Today's topics back as tabs after a restart, each with its last exchange.
fn load_topics(d: &Arc<Daemon>, day: &str) {
    let rows: Vec<(i64, String, Option<i64>)> = d
        .db()
        .prepare("SELECT conversation, title, closed_at FROM assistant_topics WHERE day = ?1")
        .and_then(|mut st| {
            st.query_map([day], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
        })
        .unwrap_or_default();
    for (conv, title, closed) in rows {
        if lock(&ENGINE.convs).contains_key(&conv) {
            continue;
        }
        restore(d, conv, &title);
        if closed.is_some() {
            lock(&eng::CONSOLE).closed.push(conv);
        }
    }
}

/// A turn's row: id, n, source, heard, say, screen, state, show.
type LastTurn = (i64, i64, String, String, String, String, String, String);

/// A topic of today, back in the engine from the database (its number of turns and its last exchange).
fn restore(d: &Daemon, conv: i64, title: &str) {
    // Its last few turns, oldest first: the console shows the conversation (A24), not only its last answer.
    let rows: Vec<LastTurn> = d
        .db()
        .prepare(
            "SELECT id, n, source, heard, COALESCE(say, ''), COALESCE(screen, ''), state, show FROM assistant_turns
             WHERE conversation = ?1 ORDER BY n DESC LIMIT 6",
        )
        .and_then(|mut st| {
            st.query_map([conv], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            })?
            .collect()
        })
        .unwrap_or_default();
    let mut convs = lock(&ENGINE.convs);
    let c = convs.entry(conv).or_insert_with(|| Conv::new(conv, false));
    c.topic = true;
    c.title = Some(title.to_string());
    for (row, n, source, heard, say, screen, state, show) in rows.into_iter().rev() {
        c.n = n;
        let mut t = Turn::at(n, &source, &heard, false, Instant::now());
        t.row = row;
        t.say = say;
        t.screen = screen;
        t.state = if state == "error" {
            State::Error
        } else {
            State::Done
        };
        t.show = serde_json::from_str::<Vec<Value>>(&show).unwrap_or_default();
        if t.show.iter().any(|b| b["type"] == "results") {
            c.card = t.show.clone();
        }
        c.set_turn(t);
    }
}

/// Her prompt for today and her process, for the session's conversation.
/// What her prompt says her voice can do: styled sentences, sounds (D63). Her voice can change in Settings at any time.
fn voice_caps(d: &Daemon) -> (bool, bool) {
    (
        crate::clips::styles_available(d),
        crate::clips::sounds_available(d),
    )
}

/// Where a session's voice abilities are kept: written when it starts fresh, since a resumed session keeps the
/// instructions it started with (live test 2026-12-01: resumed after sounds were added, she said she had no sounds).
fn caps_file(d: &Daemon, claude: &str) -> std::path::PathBuf {
    d.paths
        .data_dir
        .join("assistant-sessions")
        .join(format!("{claude}.caps"))
}

/// The voice abilities session `claude` was started with; `None` when not known (a session from before D63).
fn session_caps(d: &Daemon, claude: &str) -> Option<(bool, bool)> {
    let t = std::fs::read_to_string(caps_file(d, claude)).ok()?;
    match t.trim() {
        "styles=1 sounds=1" => Some((true, true)),
        "styles=1 sounds=0" => Some((true, false)),
        "styles=0 sounds=1" => Some((false, true)),
        "styles=0 sounds=0" => Some((false, false)),
        _ => None,
    }
}

/// The list of other tools her running process was started with (`assistant.outside_mcp`, trimmed).
static BRAIN_OUTSIDE: Mutex<String> = Mutex::new(String::new());

fn outside_list(d: &Daemon) -> String {
    eng::config(d).assistant.outside_mcp.trim().to_string()
}

fn start_brain(d: &Arc<Daemon>, conv: i64, claude: &str, resume: bool) -> Result<Brain, String> {
    let cfg = eng::config(d);
    let dir = d.paths.runtime_dir.join("assistant").join("director");
    katniss_core::paths::ensure_private_dir(&dir).map_err(|e| e.to_string())?;
    let system_file = dir.join("system.md");
    let mcp_file = dir.join("mcp.json");
    let knowledge =
        std::fs::read_to_string(d.paths.data_dir.join("knowledge.md")).unwrap_or_default();
    let memory = super::memory::lines(&d.db());
    let caps = voice_caps(d);
    let system = dm::prompt(&eng::redacted(&knowledge), &memory, caps.0, caps.1, false);
    if !resume {
        let f = caps_file(d, claude);
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(
            &f,
            format!("styles={} sounds={}", u8::from(caps.0), u8::from(caps.1)),
        );
    }
    let account = if cfg.assistant.claude_config_dir.trim().is_empty() {
        &cfg.llm.claude_config_dir
    } else {
        &cfg.assistant.claude_config_dir
    };
    // Claude's other tools she may use directly (D81): their servers join hers, and each of their tools passes the gate.
    *lock(&BRAIN_OUTSIDE) = cfg.assistant.outside_mcp.trim().to_string();
    let outside = super::outside::servers(&d.paths.expand(account), &cfg.assistant.outside_mcp);
    let mut mcp = dm::mcp_config(&brain::katniss_bin(), conv, false);
    let settings_file = dir.join("settings.json");
    let mut system = system;
    if !outside.is_empty() {
        let names: Vec<String> = outside.keys().cloned().collect();
        if let Some(m) = mcp["mcpServers"].as_object_mut() {
            m.extend(outside);
        }
        brain::write_private(
            &settings_file,
            &super::outside::settings(&brain::katniss_bin(), &names).to_string(),
        )?;
        system.push_str(super::outside::NOTE);
    }
    brain::write_private(&system_file, &system)?;
    brain::write_private(&mcp_file, &mcp.to_string())?;
    let args = dm::args(&dm::Brain {
        model: &cfg.llm.models.assistant,
        effort: &cfg.assistant.effort,
        system_file: &system_file,
        mcp_config: &mcp_file,
        settings: mcp["mcpServers"]
            .as_object()
            .is_some_and(|m| m.len() > 1)
            .then_some(settings_file.as_path()),
        session: if resume {
            dm::Session::Resume(claude)
        } else {
            dm::Session::New(claude)
        },
    });
    let bin = std::env::var("KATNISS_CLAUDE_BIN").unwrap_or_else(|_| "claude".into());
    crate::trace::ev(
        "director",
        "start",
        json!({"conv": conv, "resume": resume, "model": cfg.llm.models.assistant, "effort": cfg.assistant.effort}),
    );
    Brain::spawn(
        &bin,
        &d.paths.expand(account),
        &d.paths.llm_runs_dir(),
        &args,
    )
}

/// Starts her process in the background (the talk key went down), so it is up when the words are.
fn prewarm(d: &Arc<Daemon>) {
    let job = {
        let mut g = lock(&DIR);
        let running = g.running.is_some();
        let Some(s) = g.sess.as_mut() else {
            return;
        };
        if s.brain.is_some() || s.starting || running {
            return;
        }
        s.starting = true;
        (s.conv, s.claude.clone(), s.resume)
    };
    let d = d.clone();
    std::thread::spawn(move || {
        let (conv, claude, resume) = job;
        let b = start_brain(&d, conv, &claude, resume);
        let mut g = lock(&DIR);
        match (g.sess.as_mut(), b) {
            (Some(s), Ok(b)) if s.claude == claude && s.brain.is_none() => {
                s.brain = Some(b);
                s.starting = false;
                s.resume = false;
            }
            (Some(s), other) => {
                if s.claude == claude {
                    s.starting = false;
                }
                if let Ok(b) = other {
                    b.stop();
                }
            }
            (None, Ok(b)) => b.stop(),
            (None, Err(_)) => {}
        }
    });
}

/// Her process for a turn: the warm one, else a new one. `(brain, resumed, carry for the first message)`.
fn take_brain(d: &Arc<Daemon>) -> Result<(Brain, bool, Option<String>), String> {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        let mut g = lock(&DIR);
        let s = g.sess.as_mut().ok_or("no session")?;
        if s.starting && Instant::now() < end {
            drop(g);
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        let carry = s.carry.take();
        let mut stale_tools = false;
        if let Some(mut b) = s.brain.take() {
            // The list of other tools she may use changed (by voice or in Settings): the warm process has the old one.
            stale_tools = *lock(&BRAIN_OUTSIDE) != outside_list(d);
            if b.alive() && !stale_tools {
                return Ok((b, false, carry));
            }
            b.stop();
        }
        let (conv, claude, resume) = (s.conv, s.claude.clone(), s.resume || stale_tools);
        s.resume = false;
        drop(g);
        let b = start_brain(d, conv, &claude, resume)?;
        return Ok((b, resume, carry));
    }
}

fn put_brain(b: Brain) {
    let mut g = lock(&DIR);
    match g.sess.as_mut() {
        Some(s) if s.brain.is_none() => s.brain = Some(b),
        _ => b.stop(),
    }
}

// ---- topics --------------------------------------------------------------------------------------------------------

/// The topic titled `title` today: open, or back from earlier today, or new. Its conversation.
fn open_topic(d: &Arc<Daemon>, title: &str) -> Result<i64, String> {
    let title = title.trim();
    if title.is_empty() {
        return Err("a topic needs a title".into());
    }
    let today = d.clock.day_key(now());
    // By its number (the screen lists them).
    if let Ok(n) = title.trim_start_matches('#').trim().parse::<i64>() {
        if lock(&ENGINE.convs).get(&n).is_some_and(|c| c.topic) {
            reopen(d, n);
            return Ok(n);
        }
    }
    let key = norm(title);
    let open = lock(&ENGINE.convs)
        .values()
        .filter(|c| c.topic && c.title.as_deref().map(norm).as_deref() == Some(key.as_str()))
        .map(|c| c.id)
        .max();
    if let Some(id) = open {
        reopen(d, id);
        return Ok(id);
    }
    let earlier: Option<(i64, String)> = d
        .db()
        .prepare("SELECT conversation, title FROM assistant_topics WHERE day = ?1 ORDER BY conversation DESC")
        .and_then(|mut st| {
            st.query_map([&today], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<(i64, String)>>>()
        })
        .unwrap_or_default()
        .into_iter()
        .find(|(_, t)| norm(t) == key);
    if let Some((id, t)) = earlier {
        restore(d, id, &t);
        reopen(d, id);
        return Ok(id);
    }
    let id = eng::new_conversation(d, "voice", false)?;
    d.db()
        .execute(
            "INSERT INTO assistant_topics(conversation, day, title, opened_at) VALUES(?1, ?2, ?3, ?4)",
            params![id, today, title, now()],
        )
        .map_err(|e| e.to_string())?;
    let mut convs = lock(&ENGINE.convs);
    let c = convs.entry(id).or_insert_with(|| Conv::new(id, false));
    c.topic = true;
    c.title = Some(title.chars().take(60).collect());
    crate::trace::ev(
        "director",
        "topic_new",
        json!({"topic": id, "title": title}),
    );
    Ok(id)
}

/// A topic closed earlier is a tab again.
fn reopen(d: &Daemon, conv: i64) {
    lock(&eng::CONSOLE).closed.retain(|c| *c != conv);
    let _ = d.db().execute(
        "UPDATE assistant_topics SET closed_at = NULL WHERE conversation = ?1",
        [conv],
    );
}

/// The topic comes to the front, unless the person chose another tab a moment ago; what it waits for holds the floor.
fn front(conv: i64) {
    // She (or the person) set the console in this turn ("bigger", "hide it", another tab): it stays as set.
    if eng::console_set_in(conv) {
        return;
    }
    let chose = lock(&eng::LAST_SWITCH).is_some_and(|t| t.elapsed() < CHOSE);
    if chose && *lock(&eng::VISIBLE) != conv {
        return;
    }
    *lock(&eng::VISIBLE) = conv;
    {
        let mut st = lock(&eng::CONSOLE);
        st.overview = false;
        st.hidden = false;
        st.scroll = 0;
        st.closed.retain(|c| *c != conv);
    }
    eng::mark_seen(conv);
    match floor::of_stream(conv) {
        Some(i) => floor::said(i.id),
        None => floor::release(),
    }
}

/// The running turn moves into its topic (her `topic:` line, her `topic_open`): its row, what it waits for, its undos
/// and its connection go with it; previews waiting there join it.
fn move_turn(d: &Arc<Daemon>, from: i64, to: i64) {
    if from == to {
        return;
    }
    let moved = {
        let mut convs = lock(&ENGINE.convs);
        if !convs.contains_key(&to) {
            return;
        }
        let Some(f) = convs.get_mut(&from) else {
            return;
        };
        let Some(mut t) = f.turn.take() else {
            return;
        };
        let tx = f.tx.clone();
        let undos = std::mem::take(&mut f.undos);
        f.busy = false;
        let Some(c) = convs.get_mut(&to) else {
            return;
        };
        // What still waits in the topic (a preview made earlier) stays waiting, now with this turn.
        let waiting: Vec<Proposal> = c
            .turn
            .as_ref()
            .filter(|o| o.state == State::Confirm)
            .map(|o| o.proposals.clone())
            .unwrap_or_default();
        for p in &waiting {
            if !t.proposals.contains(p) {
                t.proposals.insert(0, p.clone());
            }
        }
        c.n += 1;
        let old_n = t.n;
        t.n = c.n;
        let (row, n) = (t.row, t.n);
        c.set_turn(t);
        c.busy = true;
        if tx.is_some() {
            c.tx = tx;
        }
        c.undos.extend(undos);
        c.last_used = Instant::now();
        c.asked = Some(Instant::now());
        (row, n, waiting, old_n)
    };
    let (row, n, waiting, old_n) = moved;
    {
        let db = d.db();
        let _ = db.execute(
            "UPDATE assistant_turns SET conversation = ?2, n = ?3 WHERE id = ?1",
            params![row, to, n],
        );
        // What she said while the turn waited for its topic is the topic's too.
        let _ = db.execute(
            "UPDATE assistant_lines SET conversation = ?2, turn = ?3 WHERE conversation = ?1 AND turn = ?4",
            params![from, to, n, old_n],
        );
    }
    floor::move_stream(from, to);
    {
        let mut g = lock(&DIR);
        if g.running == Some(from) {
            g.running = Some(to);
        }
        g.carried.extend(waiting);
    }
    *lock(&eng::FOCUS) = to;
    front(to);
    let title = lock(&ENGINE.convs)
        .get(&to)
        .and_then(|c| c.title.clone())
        .unwrap_or_default();
    crate::trace::ev(
        "director",
        "topic",
        json!({"from": from, "to": to, "title": title}),
    );
    eng::update(to, "state", json!({"topic": title}), |_| {});
    eng::attention_changed();
}

/// The topic a turn without a `topic:` line belongs to: the one in front, else the last one used, else a new one.
/// A new topic, even when one with that title is open (the person's own new tab).
fn fresh_topic(d: &Arc<Daemon>, title: &str) -> Result<i64, String> {
    let today = d.clock.day_key(now());
    let id = eng::new_conversation(d, "voice", false)?;
    d.db()
        .execute(
            "INSERT INTO assistant_topics(conversation, day, title, opened_at) VALUES(?1, ?2, ?3, ?4)",
            params![id, today, title, now()],
        )
        .map_err(|e| e.to_string())?;
    let mut convs = lock(&ENGINE.convs);
    let c = convs.entry(id).or_insert_with(|| Conv::new(id, false));
    c.topic = true;
    c.title = Some(title.chars().take(60).collect());
    crate::trace::ev(
        "director",
        "topic_new",
        json!({"topic": id, "title": title}),
    );
    Ok(id)
}

/// The person's new tab (`console_new_tab`, A23): an empty topic they opened, kept until they close it; named by the
/// title given, else by her first title in it.
pub fn new_tab(d: &Arc<Daemon>, title: Option<&str>) -> Result<i64, String> {
    if !on(d) {
        return Err("New tabs are the director's topics: switch \"How Katniss understands you\" to the director.".into());
    }
    let id = fresh_topic(d, title.unwrap_or(NEW_TAB))?;
    if title.is_none() {
        lock(&DIR).placeholders.push(id);
    }
    if let Some(c) = lock(&ENGINE.convs).get_mut(&id) {
        c.manual = true;
    }
    Ok(id)
}

/// The running turn was typed in text mode (A23, D58).
pub fn text_turn() -> bool {
    let g = lock(&DIR);
    g.running.is_some() && g.text
}

/// The running turn is the person's own request, spoken or typed (D64): news she reports never runs anything unasked.
pub fn persons_turn() -> bool {
    let g = lock(&DIR);
    g.running.is_some() && g.person
}

/// The daemon is stopping (SIGTERM): no new turn starts, the one running gets time to finish (`lost::drain`).
static DRAINING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn begin_drain() {
    DRAINING.store(true, std::sync::atomic::Ordering::SeqCst);
}

fn draining() -> bool {
    DRAINING.load(std::sync::atomic::Ordering::SeqCst)
}

/// A turn is running now.
/// The conversation her running turn is in (a change one of her outside tools wants waits there, D81).
pub(super) fn running_stream() -> Option<i64> {
    lock(&DIR).running
}

pub(super) fn turn_running() -> bool {
    lock(&DIR).running.is_some()
}

/// The session's own conversation, where a request that never got to run is recorded.
pub(super) fn session_conv() -> Option<i64> {
    lock(&DIR).sess.as_ref().map(|s| s.conv)
}

/// What the person said that is still in line, taken out: `(source, heard)`. Only their own words (news and outcomes are
/// regenerated by their events).
pub(super) fn take_waiting() -> Vec<(String, String)> {
    let mut g = lock(&DIR);
    g.queue
        .drain(..)
        .filter(|r| r.why == Why::Person && !r.heard.trim().is_empty())
        .map(|r| (r.source, r.heard))
        .collect()
}

/// The running turn is a spoken request whose words the ears were unsure of (D74): a message she places for another
/// person from them is a preview, not sent at once.
pub fn doubtful_turn() -> bool {
    let g = lock(&DIR);
    g.running.is_some() && g.doubtful
}

/// The running turn came from the person's phone (A33.4).
pub fn phone_turn() -> bool {
    let g = lock(&DIR);
    g.running.is_some() && g.phone
}

pub fn running_tag() -> String {
    let g = lock(&DIR);
    if g.running.is_some() {
        g.tag.clone()
    } else {
        String::new()
    }
}

/// The running turn came from a Siri Shortcut (A33.12).
pub fn shortcut_turn() -> bool {
    let g = lock(&DIR);
    g.running.is_some() && g.shortcut
}

/// A tab not named yet (a new tab, the host's "Conversation") takes `title`.
fn name_placeholder(d: &Arc<Daemon>, id: i64, title: &str) {
    let key = norm(title);
    if key.is_empty() || key == norm(PLACEHOLDER) || key == norm(NEW_TAB) {
        return;
    }
    if !lock(&DIR).placeholders.contains(&id) {
        return;
    }
    lock(&DIR).placeholders.retain(|p| *p != id);
    let mut q = Map::new();
    q.insert("topic".into(), json!(id));
    q.insert("title".into(), json!(title));
    let _ = topic_op(d, "topic_rename", &q);
}

/// What a new tab is called until her first title names it.
const NEW_TAB: &str = "New tab";

fn default_topic(d: &Arc<Daemon>) -> i64 {
    let vis = *lock(&eng::VISIBLE);
    let pick = {
        let convs = lock(&ENGINE.convs);
        if convs.get(&vis).is_some_and(|c| c.topic) && !eng::tab_closed(vis) {
            Some(vis)
        } else {
            convs
                .values()
                .filter(|c| c.topic && !eng::tab_closed(c.id))
                .max_by_key(|c| c.last_used)
                .map(|c| c.id)
        }
    };
    pick.or_else(|| {
        let t = open_topic(d, PLACEHOLDER).ok()?;
        lock(&DIR).placeholders.push(t);
        Some(t)
    })
    .unwrap_or(0)
}

/// The title of a topic the host had to make because she named none.
const PLACEHOLDER: &str = "Conversation";

/// Her title for a turn: a placeholder topic in front (made because she named none last time) takes it, so the thread
/// it holds isn't split in two (live, 2026-11-30: a first answer without a topic line, then its follow-up named
/// "Refund escalation"); otherwise the topic of that title.
fn topic_for(d: &Arc<Daemon>, title: &str) -> Result<i64, String> {
    let key = norm(title);
    let exists = lock(&ENGINE.convs)
        .values()
        .any(|c| c.topic && c.title.as_deref().map(norm).as_deref() == Some(key.as_str()));
    let vis = *lock(&eng::VISIBLE);
    let placeholder = lock(&DIR).placeholders.contains(&vis);
    if !exists && placeholder && key != norm(PLACEHOLDER) && key != norm(NEW_TAB) {
        lock(&DIR).placeholders.retain(|p| *p != vis);
        let mut q = Map::new();
        q.insert("topic".into(), json!(vis));
        q.insert("title".into(), json!(title));
        topic_op(d, "topic_rename", &q).map_err(|e| e.1)?;
        return Ok(vis);
    }
    open_topic(d, title)
}

/// `topic_open {title}`, `topic_rename {topic, title}`, `topic_list {closed?}`: her topics (A22.5).
pub fn topic_op(d: &Arc<Daemon>, op: &str, p: &Map<String, Value>) -> crate::ops::OpResult {
    let bad = |m: &str| (Code::BadRequest, m.to_string());
    match op {
        "topic_open" => {
            let title = p
                .get("title")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("\"title\" is required"))?;
            ensure_session(d).map_err(|e| (Code::Internal, e))?;
            let t = open_topic(d, title).map_err(|e| bad(&e))?;
            let running = lock(&DIR).running;
            match running {
                Some(r) if r != t => move_turn(d, r, t),
                _ => {
                    front(t);
                    eng::attention_changed();
                }
            }
            let title = lock(&ENGINE.convs)
                .get(&t)
                .and_then(|c| c.title.clone())
                .unwrap_or_default();
            Ok(json!({"topic": t, "title": title, "said": format!("{title}.")}))
        }
        "topic_rename" => {
            let t = p
                .get("topic")
                .and_then(Value::as_i64)
                .ok_or_else(|| bad("\"topic\" (its number) is required"))?;
            let title = p
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or_else(|| bad("\"title\" is required"))?;
            let old = {
                let mut convs = lock(&ENGINE.convs);
                let c = convs.get_mut(&t).filter(|c| c.topic).ok_or((
                    Code::NotFound,
                    "There's no topic with that number.".to_string(),
                ))?;
                c.title.replace(title.chars().take(60).collect())
            };
            let _ = d.db().execute(
                "UPDATE assistant_topics SET title = ?2 WHERE conversation = ?1",
                params![t, title],
            );
            eng::attention_changed();
            Ok(json!({"topic": t, "title": title, "was": old,
                      "undo": {"op": "topic_rename", "params": {"topic": t, "title": old}, "label": "the old title back"},
                      "said": format!("Renamed to {title}.")}))
        }
        // Deletes a topic (a tab) and everything said in it: the conversation, its turns and its lines. It can't be taken back, so
        // her own call of it waits for the person's yes (class `system`); the phone's button asks first.
        "topic_delete" => {
            let t = p
                .get("topic")
                .and_then(Value::as_i64)
                .ok_or_else(|| bad("\"topic\" (its number) is required"))?;
            let known = lock(&ENGINE.convs).get(&t).is_some_and(|c| c.topic)
                || d.db()
                    .query_row(
                        "SELECT COUNT(*) FROM assistant_topics WHERE conversation = ?1",
                        [t],
                        |r| r.get::<_, i64>(0),
                    )
                    .unwrap_or(0)
                    > 0;
            if !known {
                return Err((Code::NotFound, "There's no topic with that number.".into()));
            }
            if lock(&DIR).running == Some(t) {
                return Err((
                    Code::Busy,
                    "She's working in that tab. Stop her first, then delete it.".into(),
                ));
            }
            let title = lock(&ENGINE.convs)
                .get(&t)
                .and_then(|c| c.title.clone())
                .or_else(|| {
                    d.db()
                        .query_row(
                            "SELECT title FROM assistant_topics WHERE conversation = ?1",
                            [t],
                            |r| r.get::<_, String>(0),
                        )
                        .ok()
                })
                .unwrap_or_default();
            lock(&ENGINE.convs).remove(&t);
            lock(&eng::CONSOLE).closed.retain(|c| *c != t);
            super::working::forget_stream(t);
            if *lock(&eng::VISIBLE) == t {
                *lock(&eng::VISIBLE) = eng::tab_streams().into_iter().next_back().unwrap_or(0);
            }
            // The turns, the lines and the topic row go with the conversation (ON DELETE CASCADE).
            d.db()
                .execute("DELETE FROM assistant_conversations WHERE id = ?1", [t])
                .map_err(|e| (Code::Internal, e.to_string()))?;
            eng::attention_changed();
            // A phone redraws its tabs from the laptop's picture.
            crate::phone::broadcast("resync", json!({}));
            Ok(json!({"topic": t, "title": title,
                      "said": if title.is_empty() { "Deleted that tab and everything said in it.".to_string() } else { format!("Deleted {title} and everything said in it.") }}))
        }
        "topic_list" => {
            let closed_too = p.get("closed") == Some(&json!(true));
            let list = topics(closed_too);
            let n = list.len();
            let said = match n {
                0 => "No topics yet today.".to_string(),
                1 => "One topic.".into(),
                n => format!("{} topics.", super::tasks::number_word(n)),
            };
            Ok(json!({"topics": list, "count": n, "said": said}))
        }
        other => Err((Code::UnknownOp, format!("unknown topic op {other:?}"))),
    }
}

/// Today's topics as she sees them: number, title, state, in front, what waits.
fn topics(closed_too: bool) -> Vec<Value> {
    let vis = *lock(&eng::VISIBLE);
    let closed = lock(&eng::CONSOLE).closed.clone();
    let mut waits: Vec<(i64, String)> = floor::waiting()
        .into_iter()
        .filter_map(|i| Some((i.stream?, i.title)))
        .collect();
    if let Some(h) = floor::holder() {
        if let Some(s) = h.stream {
            waits.push((s, h.title));
        }
    }
    let convs = lock(&ENGINE.convs);
    let mut v: Vec<&Conv> = convs.values().filter(|c| c.topic).collect();
    v.sort_by_key(|c| c.id);
    v.into_iter()
        .filter(|c| closed_too || !closed.contains(&c.id))
        .map(|c| {
            let state = if c.busy {
                "working"
            } else if waits.iter().any(|w| w.0 == c.id) {
                "waits for a yes"
            } else if c.turn.as_ref().is_some_and(|t| t.state == State::Asking) {
                "waits for an answer"
            } else if c.turn.as_ref().is_some_and(|t| t.state == State::Error) {
                "failed"
            } else {
                "done"
            };
            json!({"topic": c.id, "title": c.title, "state": state, "front": c.id == vis,
                   "closed": closed.contains(&c.id), "turns": c.n,
                   "waiting": waits.iter().filter(|w| w.0 == c.id).map(|w| w.1.clone()).collect::<Vec<_>>()})
        })
        .collect()
}

// ---- what every message carries (A22.4) --------------------------------------------------------------------------

fn screen_block(d: &Daemon) -> String {
    let block = eng::console_block();
    let mut s = String::from("Screen: ");
    match block["shape"].as_str() {
        Some("hidden") | None => s.push_str("the console is folded away"),
        Some(shape) => s.push_str(&format!(
            "the console is open ({shape}, {} wide{})",
            block["width"],
            if block["pinned"] == json!(true) {
                ", pinned"
            } else {
                ""
            }
        )),
    }
    let list = topics(false);
    if list.is_empty() {
        s.push_str("; no topics yet today.\n");
    } else {
        let t: Vec<String> = list
            .iter()
            .map(|t| {
                let mut x = format!(
                    "{} \"{}\" ({}{})",
                    t["topic"],
                    t["title"].as_str().unwrap_or(""),
                    t["state"].as_str().unwrap_or(""),
                    if t["front"] == json!(true) {
                        ", in front"
                    } else {
                        ""
                    }
                );
                if let Some(w) = t["waiting"].as_array().filter(|w| !w.is_empty()) {
                    let w: Vec<&str> = w.iter().filter_map(Value::as_str).collect();
                    x.push_str(&format!(": waiting for a yes on {}", w.join("; ")));
                }
                x
            })
            .collect();
        s.push_str(&format!("; topics: {}.\n", t.join("; ")));
    }
    let closed: Vec<String> = topics(true)
        .iter()
        .filter(|t| t["closed"] == json!(true))
        .map(|t| format!("{} \"{}\"", t["topic"], t["title"].as_str().unwrap_or("")))
        .collect();
    if !closed.is_empty() {
        s.push_str(&format!("Closed today: {}.\n", closed.join("; ")));
    }
    let _ = d;
    s.push_str(&eng::card_text(*lock(&eng::VISIBLE)));
    s
}

fn now_block(d: &Arc<Daemon>) -> String {
    use chrono::TimeZone;
    let at = d
        .clock
        .tz
        .timestamp_opt(now(), 0)
        .single()
        .map(|t| t.format("%A %-d %B %Y, %H:%M").to_string())
        .unwrap_or_default();
    let mut parts = vec![at];
    {
        let sys = d.sys();
        if let Some(pct) = sys.battery_pct {
            parts.push(format!(
                "battery {pct:.0} %, {}",
                if sys.on_battery == Some(true) {
                    "on battery"
                } else {
                    "on AC power"
                }
            ));
        }
        match sys.online {
            Some(false) => parts.push("offline".into()),
            Some(true) => parts.push("online".into()),
            None => {}
        }
        if sys.locked == Some(true) {
            parts.push("screen locked".into());
        }
    }
    if crate::face::dnd() {
        parts.push("Do Not Disturb on".into());
    }
    if crate::capture::get().recording() {
        parts.push("a call is being recorded".into());
    }
    if let Ok(r) = eng::run_op(d, Target::Katniss, "time_running", json!({"peek": true})) {
        if let Some(s) = r["said"].as_str() {
            parts.push(format!("time tracking: {}", s.trim_end_matches('.')));
        }
    }
    let live = super::tasks::list(&d.db(), super::tasks::LIVE);
    if !live.is_empty() {
        let names: Vec<String> = live
            .iter()
            .take(5)
            .map(|t| format!("{} ({})", t.name(), t.state))
            .collect();
        parts.push(format!("watching for you: {}", names.join(", ")));
    }
    let mut out = format!("Now: {}.\n", parts.join("; "));
    // The coding threads she follows, as they are now (A24: answer "how's it going?" from this, read the thread for
    // more; report what it did from its own last words, never from its first message).
    let threads = crate::t3::live_lines();
    if !threads.is_empty() {
        out.push_str("Coding threads you follow:\n");
        for l in threads {
            out.push_str(&format!("- {l}\n"));
        }
    }
    out
}

/// The lessons that bear on this request, as the block the message ends with; their numbers go on the turn.
fn learned_for(d: &Arc<Daemon>, staging: i64, req: &Req) -> String {
    if req.why == Why::News {
        return String::new();
    }
    let picked = super::learn::pick(d, &req.heard);
    if let Some(t) = lock(&ENGINE.convs)
        .get_mut(&staging)
        .and_then(|c| c.turn.as_mut())
    {
        t.lessons = picked.ids;
    }
    eng::redacted(&picked.text)
}

fn message(
    d: &Arc<Daemon>,
    req: &Req,
    notes: &[String],
    carry: Option<&str>,
    learned: &str,
) -> String {
    let mut m = String::new();
    if let Some(c) = carry {
        m.push_str("Carried over from earlier today (your own notes and what was said):\n");
        m.push_str(c.trim());
        m.push_str("\n\n");
    }
    if req.why != Why::News && !req.heard.is_empty() {
        let how = match req.source.as_str() {
            "voice" => "by voice; speech recognition, may be misheard",
            "cli" => "typed in the terminal",
            "click" => "clicked on the console",
            "phone" => "typed on the person's phone",
            "phone_voice" => "by voice on the person's phone; speech recognition, may be misheard",
            _ => "typed",
        };
        m.push_str(&format!("Heard ({how}): \"{}\"\n", req.heard));
        if !req.doubt.is_empty() {
            let w: Vec<String> = req
                .doubt
                .iter()
                .map(|(w, p)| format!("\"{w}\" ({:.0} %)", p * 100.0))
                .collect();
            m.push_str(&format!("Least sure of: {}.\n", w.join(", ")));
            m.push_str(
                "Because of that, anything you place for another person from these words (a Slack message) waits for their yes: \
                 say what you took them to mean and ask.\n",
            );
        }
    }
    m.push_str(&screen_block(d));
    m.push_str(&now_block(d));
    // Her skills (D68): one line each at the end of the message, so the cached prefix stays the same when one changes.
    m.push_str(&super::skills::block(&katniss_core::skills::dir(&d.paths)));
    // What she has learned that bears on this request (D73), also at the end: the cached prefix stays the same.
    m.push_str(learned);
    if !notes.is_empty() {
        m.push_str("Notes:\n");
        for n in notes {
            m.push_str("- ");
            m.push_str(n);
            m.push('\n');
        }
    }
    // Live, 2026-11-30: a first answer after several tool calls named no topic. One line keeps it in mind.
    m.push_str("(Your reply starts with `topic: <title>`.)\n");
    eng::redacted(&m)
}

// ---- requests ------------------------------------------------------------------------------------------------------

fn doubt_of(p: &Map<String, Value>) -> Vec<(String, f64)> {
    p.get("doubt")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| Some((x["w"].as_str()?.to_string(), x["p"].as_f64()?)))
        .take(5)
        .collect()
}

fn speaks(d: &Daemon, source: &str, p: &Map<String, Value>) -> bool {
    let on = eng::config(d).assistant.speak;
    on && p
        .get("speak")
        .and_then(Value::as_bool)
        .unwrap_or(source != "cli")
}

/// Puts a request in line and starts the runner; a person's request cuts a running turn short.
fn enqueue(d: &Arc<Daemon>, req: Req) {
    // While the daemon stops, the turn that is finishing is left alone: what is said now waits in line and is told lost.
    let cut = req.why == Why::Person && !draining();
    {
        let mut g = lock(&DIR);
        if cut && g.running.is_some() {
            g.interrupt = true;
        }
        g.queue.push_back(req);
    }
    if cut {
        // Her voice stops at once for a typed request too (the talk key already stopped it for a spoken one).
        eng::stop_voice();
    }
    kick(d);
}

fn kick(d: &Arc<Daemon>) {
    {
        let mut g = lock(&DIR);
        if g.runner {
            return;
        }
        g.runner = true;
    }
    let d = d.clone();
    std::thread::Builder::new()
        .name("director".into())
        .spawn(move || loop {
            let req = {
                let mut g = lock(&DIR);
                if draining() {
                    g.runner = false;
                    break;
                }
                match g.queue.pop_front() {
                    Some(r) => r,
                    None => {
                        g.runner = false;
                        break;
                    }
                }
            };
            run_one(&d, req);
            let idle = lock(&DIR).queue.is_empty();
            if idle {
                maybe_compact(&d);
            }
        })
        .expect("director thread");
}

/// `assistant_begin` in director mode: the talk key went down. The rising sound, her voice stops (barge-in), her
/// process is warmed, the console says it listens.
pub fn begin(d: &Arc<Daemon>, id: u64, p: &Map<String, Value>, tx: &Tx) -> Value {
    let _ = p;
    let speak = eng::config(d).assistant.speak;
    if let Some(cut) = eng::stop_voice() {
        lock(&DIR).notes.push(if cut.heard.is_empty() {
            format!(
                "The person cut you off before hearing any of \"{}\".",
                cut.text
            )
        } else {
            format!(
                "The person cut you off: they heard only \"{}…\" of \"{}\".",
                cut.heard, cut.text
            )
        });
    }
    crate::voice_warm::preempt_render();
    crate::gpu::claim();
    let conv = match ensure_session(d) {
        Ok(c) => c,
        Err(e) => return proto::err(Some(id), Code::Internal, e),
    };
    prewarm(d);
    if speak && mouth::Paced::from_env().is_none() {
        let voice = crate::voice_ops::chosen(d);
        crate::voice_warm::warm_up(voice, &katniss_core::voices::tts_dir(&d.paths.data_dir));
        if crate::trace::on_ac() {
            crate::clips::warm_styles(d);
        }
    }
    {
        let mut convs = lock(&ENGINE.convs);
        if let Some(c) = convs.get_mut(&conv) {
            c.tx = Some(tx.clone());
            c.last_used = Instant::now();
        }
    }
    // Her chime and listening face only once the key is held (A24): a tap (the console to type) stays silent and
    // shows nothing in between.
    let d2 = d.clone();
    std::thread::spawn(move || {
        std::thread::sleep(crate::ears::TAP);
        if !crate::ears::holding() {
            return;
        }
        // The key's sound plays with her voice off too: it is the mic opening, not her reply (A25).
        eng::chime(&d2, false);
        {
            let mut convs = lock(&ENGINE.convs);
            if let Some(c) = convs.get_mut(&conv) {
                if !c.busy {
                    let saved = c.turn.take();
                    eng::emit(c, "listening", json!({}));
                    c.turn = saved;
                }
            }
        }
        // The console's fresh card listens too (A28.1).
        eng::console_listening(Some("listening"));
    });
    proto::ok(id, json!({"conversation": conv, "said": "Listening."}))
}

/// `assistant_turn` in director mode: everything goes to her as heard, except a bare yes or no while a preview of the
/// topic in front waits (the gate, D31).
pub fn turn(
    d: &Arc<Daemon>,
    id: u64,
    text: &str,
    source: &str,
    p: &Map<String, Value>,
    tx: &Tx,
) -> Value {
    let conv = match ensure_session(d) {
        Ok(c) => c,
        Err(e) => return proto::err(Some(id), Code::Internal, e),
    };
    let vis = *lock(&eng::VISIBLE);
    let waiting = floor::of_stream(vis);
    let preview = waiting
        .as_ref()
        .is_some_and(|i| matches!(i.kind, floor::Kind::Preview));
    let laptop = !source.starts_with("phone");
    // Changes one of Claude's other tools wants to make wait on this yes (D81): her running turn is blocked on them, side
    // by side when she asked for several at once, and one yes or no answers them all (a preview in the topic in front
    // keeps its own yes).
    if laptop && !preview && (eng::is_yes(text) || eng::is_no(text)) {
        let yes = eng::is_yes(text);
        let mut items: Vec<floor::Item> = floor::holder().into_iter().collect();
        items.extend(floor::waiting());
        let gates: Vec<(u64, u64, Option<i64>)> = items
            .iter()
            .filter_map(|i| match i.kind {
                floor::Kind::Gate { gate } => Some((gate, i.id, i.stream)),
                _ => None,
            })
            .collect();
        if !gates.is_empty() {
            let mut heard = false;
            for (gate, item, _) in &gates {
                heard |= super::outside::answer(*gate, yes);
                floor::remove(*item);
            }
            eng::attention_changed();
            return if heard {
                proto::ok(
                    id,
                    json!({"conversation": gates[0].2, "answered": true, "said": "", "director": true}),
                )
            } else {
                proto::err(
                    Some(id),
                    Code::NotFound,
                    "That change isn't waiting any more.",
                )
            };
        }
    }
    // "yes to both", "send all of them", "cancel them all": every waiting preview, in every topic, at once. Said for
    // one thing it is the same as a yes. What names a topic or a condition ("all except the Jira one") goes to her.
    if laptop {
        if let Some(yes) = super::orchestra::plural_answer(text) {
            if let Some(r) = answer_all(d, id, yes, text, source, tx) {
                return r;
            }
        }
    }
    // A bare "yes" is the laptop's confirm; on the phone a preview is answered by its own button, by id (A33.4).
    if preview && laptop && (eng::is_yes(text) || eng::is_no(text)) {
        return decide(d, id, vis, eng::is_yes(text), text, source, tx);
    }
    let mut notes = Vec::new();
    // With full control (D71) the app's own turns are the person's at the laptop: nothing is held back for being on a phone. A Shortcut's never.
    let phone_full =
        source.starts_with("phone") && source != "phone_shortcut" && crate::phone::full_control(d);
    if source.starts_with("phone") {
        if phone_full {
            notes.push(
                "This turn is from the person's phone, and the phone has full control: do whatever they ask exactly as you would at the \
laptop (shell, windows, files, root, self-care, settings, the clipboard, the console's tabs included), under the same rules of \
preview and privacy. What you show is read on a small screen: short rows."
                    .into(),
            );
        } else {
            notes.push(
                "This turn is from the person's phone: shell, windows, files, root, self-care, settings and the clipboard can't \
run here (say \"That needs your laptop\"). What you show is read on a small screen: short rows."
                    .into(),
            );
        }
    }
    let mut replace = false;
    let mut gate = None;
    let text_mode = p.get("mode").and_then(Value::as_str) == Some("text");
    if text_mode {
        let tabs = if phone_full {
            "On the phone you may open, switch and close the console's tabs when they ask."
        } else {
            "Work in the tab in front (your topic line only names it); never open, switch or close topics or tabs, the person does that."
        };
        notes.push(format!(
            "Typed in text mode: {tabs} What they ask runs at once without a preview to confirm (their typing is their \
yes): do it, then say what you did; don't ask \"Send it?\". Ask only when you can't tell what they mean."
        ));
    }
    match waiting.as_ref().map(|i| &i.kind) {
        Some(floor::Kind::Question { .. }) => {
            let i = waiting.clone().unwrap_or_else(|| unreachable!());
            floor::remove(i.id);
            notes.push(format!(
                "They may be answering your question in topic {vis} (\"{}\").",
                i.ask
            ));
        }
        Some(floor::Kind::Preview) => {
            let i = waiting.clone().unwrap_or_else(|| unreachable!());
            replace = true;
            let proposals = lock(&ENGINE.convs)
                .get(&vis)
                .and_then(|c| c.turn.as_ref())
                .filter(|t| t.state == State::Confirm)
                .map(|t| t.proposals.clone())
                .unwrap_or_default();
            let listed = if proposals.len() > 1 {
                proposals
                    .iter()
                    .enumerate()
                    .map(|(n, p)| format!("{}) {}", n + 1, p.title()))
                    .collect::<Vec<_>>()
                    .join("; ")
            } else {
                i.title.clone()
            };
            notes.push(format!(
                "Waiting in topic {vis} for their yes: {listed}. If their words answer it, call answer_preview (with \
`which` for only some of them); if they change one, make the changed preview (the one it replaces is dropped for you; the \
others keep waiting); if it's about something else, they keep waiting."
            ));
            if !proposals.is_empty() {
                gate = Some((vis, proposals));
            }
        }
        _ => {}
    }
    enqueue(
        d,
        Req {
            heard: text.to_string(),
            source: source.to_string(),
            speak: speaks(d, source, p),
            doubt: doubt_of(p),
            notes,
            tx: Some(tx.clone()),
            why: Why::Person,
            t0: Instant::now(),
            replace,
            gate,
            text: text_mode,
            attachments: p
                .get("attachments")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            tag: p
                .get("phone_turn")
                .and_then(Value::as_str)
                .map(str::to_string),
        },
    );
    // The turn's events follow on this connection; the topic it lands in is hers to choose.
    proto::ok(
        id,
        json!({"conversation": conv, "turn": 0, "director": true}),
    )
}

/// What each preview run came to, in words, with what it made (the new key, link, thread).
fn outcomes(results: &[Value]) -> Vec<String> {
    results
        .iter()
        .map(|r| {
            if r["ok"] == json!(true) {
                let said = r["result"]["said"].as_str().unwrap_or("done");
                let made = ["key", "issue", "url", "ts", "permalink"]
                    .iter()
                    .filter_map(|k| {
                        r["result"]["result"][*k]
                            .as_str()
                            .or_else(|| r["result"][*k].as_str())
                            .map(|v| format!("{k} {v}"))
                    })
                    .collect::<Vec<_>>();
                format!(
                    "\"{}\": {said}{}",
                    r["title"].as_str().unwrap_or(""),
                    if made.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", made.join(", "))
                    }
                )
            } else {
                format!(
                    "\"{}\" failed: {}",
                    r["title"].as_str().unwrap_or(""),
                    r["message"].as_str().unwrap_or("it failed")
                )
            }
        })
        .collect()
}

/// A yes or no for several waiting things together (`orchestra::plural_answer`): every preview of every topic, and a waiting
/// change of one of Claude's other tools. `None` when nothing waits, so the words go to her.
fn answer_all(
    d: &Arc<Daemon>,
    id: u64,
    yes: bool,
    text: &str,
    source: &str,
    tx: &Tx,
) -> Option<Value> {
    let mut items: Vec<floor::Item> = floor::holder().into_iter().collect();
    items.extend(floor::waiting());
    items.retain(|i| {
        matches!(i.kind, floor::Kind::Preview | floor::Kind::Gate { .. }) && i.stream.is_some()
    });
    if items.is_empty() {
        return None;
    }
    let (mut results, mut said, mut conv) = (Vec::new(), Vec::new(), None);
    for i in &items {
        let Some(c) = i.stream else { continue };
        conv = Some(c);
        if let floor::Kind::Gate { gate } = i.kind {
            super::outside::answer(gate, yes);
            floor::remove(i.id);
            continue;
        }
        let r = decide(d, id, c, yes, text, source, tx);
        if let Some(rs) = r["results"].as_array() {
            results.extend(rs.iter().cloned());
        }
        if let Some(w) = r["said"].as_str() {
            said.push(w.to_string());
        }
    }
    eng::attention_changed();
    Some(proto::ok(
        id,
        json!({"conversation": conv, "results": results, "said": said.join(" "), "turn": 0,
               "director": true, "answered": items.len()}),
    ))
}

/// The person's yes or no to the previews of the topic in front (D31): run by the host now; she says what came of it.
pub fn decide(
    d: &Arc<Daemon>,
    id: u64,
    conv: i64,
    yes: bool,
    text: &str,
    source: &str,
    tx: &Tx,
) -> Value {
    let done = match eng::confirm_all(d, conv, yes, tx) {
        Ok(c) => c,
        Err(e) => return proto::err(Some(id), Code::NotFound, e),
    };
    let note = if yes {
        let parts = outcomes(&done.results);
        format!(
            "The person said yes in topic {conv}; I ran what waited: {}. Say the outcome briefly, with what it made.",
            parts.join("; ")
        )
    } else {
        format!(
            "The person said no in topic {conv}; dropped, nothing was sent: {}. Acknowledge it in a few words.",
            done.titles.join("; ")
        )
    };
    // The topic's waiting turn is answered; what the yes ran is kept with it (its receipts, A24).
    let record =
        json!({"titles": done.titles, "said": done.words, "failed": done.failed, "yes": yes});
    eng::update(conv, "state", json!({}), |t| {
        t.state = if done.failed {
            State::Error
        } else {
            State::Done
        };
        if yes {
            let mut v = t
                .timing
                .get("confirmed")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            v.push(record.clone());
            t.timing.insert("confirmed".into(), json!(v));
        }
    });
    let mut q = Map::new();
    q.insert("speak".into(), json!(true));
    enqueue(
        d,
        Req {
            heard: text.to_string(),
            source: source.to_string(),
            speak: speaks(d, source, &q),
            doubt: Vec::new(),
            notes: vec![note],
            tx: Some(tx.clone()),
            why: Why::Outcome,
            t0: Instant::now(),
            replace: false,
            gate: None,
            text: false,
            attachments: Vec::new(),
            tag: None,
        },
    );
    eng::attention_changed();
    proto::ok(
        id,
        json!({"conversation": conv, "results": done.results, "said": done.words, "turn": 0, "director": true}),
    )
}

/// News at a pause (the announcer chose the moment, D51 (4)): she decides whether and how to say it (D56 (9)).
pub fn news(d: &Arc<Daemon>, items: &[String], aloud: bool) {
    if items.is_empty() {
        return;
    }
    // News of work asked for in text mode is told as text (D58 (5)).
    let speak = eng::config(d).assistant.speak && aloud;
    enqueue(
        d,
        Req {
            heard: String::new(),
            source: "news".into(),
            speak,
            doubt: Vec::new(),
            notes: vec![format!(
                "News, at a pause in the conversation (nobody asked): {}. Decide whether it's worth saying now; if not, \
reply with the topic line and (quiet). When a coding thread's reply is given, end with what it asks or suggests, in your \
words: its question is yours to put to the person, its suggestion yours to offer; if it asks and suggests nothing, offer \
the next step its result makes obvious.",
                items.join(" | ")
            )],
            tx: None,
            why: Why::News,
            t0: Instant::now(),
            replace: false,
            gate: None,
            text: false,
            attachments: Vec::new(),
            tag: None,
        },
    );
}

/// She is working on something, or something waits for her (the announcer waits for her to be free).
pub fn busy() -> bool {
    let g = lock(&DIR);
    g.running.is_some() || !g.queue.is_empty()
}

/// The person said stop (the Island's Stop, the key let go): her running turn is cut short.
pub fn stopped(d: &Daemon) {
    if !on(d) {
        return;
    }
    let mut g = lock(&DIR);
    if g.running.is_some() {
        g.interrupt = true;
        g.notes.push("The person said stop.".into());
    }
}

/// The conversation her calls are about: the running turn's (the session's tag stands for it).
pub fn tag(conv: i64) -> i64 {
    let g = lock(&DIR);
    match (&g.sess, g.running) {
        (Some(s), Some(r)) if s.conv == conv => r,
        _ => conv,
    }
}

/// `say {text}` from her `say` tool: a short line of hers spoken now, while she works (A22.5).
pub fn say(d: &Arc<Daemon>, conv: i64, p: &Map<String, Value>) -> Result<Value, String> {
    let text = p
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or("\"text\" is required")?
        .chars()
        .take(200)
        .collect::<String>();
    {
        let mut g = lock(&DIR);
        if g.running.is_none() {
            return Err("there is no turn to speak in".into());
        }
        if g.last_say.is_some_and(|t| t.elapsed() < SAY_EVERY) {
            return Ok(json!({"said": false, "note": "You spoke a moment ago; carry on."}));
        }
        g.last_say = Some(Instant::now());
    }
    let (mood, words) = speech::strip_mood(&text);
    let step = speech::plain(&words);
    eng::update(conv, "step", json!({"say": step, "tools": []}), |t| {
        t.steps.push(step.clone());
    });
    let said = eng::say_line(
        d,
        conv,
        Kind::Speech,
        slot::STEP,
        &words,
        mood,
        None,
        json!({"say_tool": true}),
    );
    Ok(json!({"said": said}))
}

/// `answer_preview {yes, heard}` from her tool (D57 (2)): the person's own words answered the preview that waited in
/// the topic in front when they spoke. Run by the host only in the turn those words started, only for what waited then
/// (never a preview she made in this turn), once; her reading of their words is kept with the turn.
pub fn answer_preview(d: &Arc<Daemon>, p: &Map<String, Value>) -> Result<Value, String> {
    let yes = p
        .get("yes")
        .and_then(Value::as_bool)
        .ok_or("\"yes\" (true or false) is required")?;
    let words = p
        .get("heard")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or("\"heard\" (their words that answer it) is required")?
        .chars()
        .take(200)
        .collect::<String>();
    // `which`: only some of what waited (1-based, in the order her note listed them).
    let which: Option<Vec<usize>> = p.get("which").and_then(Value::as_array).map(|a| {
        a.iter()
            .filter_map(Value::as_u64)
            .map(|n| n as usize)
            .collect()
    });
    let (gate_conv, wanted, person_said, running) = {
        let mut g = lock(&DIR);
        let running = g.running.ok_or("there is no turn of theirs to answer in")?;
        let gate = g.gate.as_mut().ok_or(
            "Nothing waited for their answer when they spoke: only their own words to a waiting preview can answer it. Ask them.",
        )?;
        if gate.used {
            return Err("You answered it already in this turn.".into());
        }
        let wanted: Vec<Proposal> = match &which {
            Some(w) if !w.is_empty() => gate
                .proposals
                .iter()
                .enumerate()
                .filter(|(n, _)| w.contains(&(n + 1)))
                .map(|(_, p)| p.clone())
                .collect(),
            _ => gate.proposals.clone(),
        };
        if wanted.is_empty() {
            return Err(format!(
                "\"which\" names none of the {n} waiting (1 to {n}).",
                n = gate.proposals.len()
            ));
        }
        // Each answered once: what is left keeps waiting and may still be answered in this turn.
        gate.proposals.retain(|p| !wanted.contains(p));
        gate.used = gate.proposals.is_empty();
        (gate.conv, wanted, gate.heard.clone(), running)
    };
    // Where the waiting previews are now: still in their topic's turn, or carried into hers when she moved there.
    let found: Vec<Proposal> = {
        let mut convs = lock(&ENGINE.convs);
        let mut found = Vec::new();
        for id in [gate_conv, running] {
            if let Some(t) = convs.get_mut(&id).and_then(|c| c.turn.as_mut()) {
                t.proposals.retain(|pr| {
                    if wanted.contains(pr) && !found.contains(pr) {
                        found.push(pr.clone());
                        false
                    } else {
                        true
                    }
                });
            }
        }
        found
    };
    if found.is_empty() {
        return Err("That preview isn't waiting any more.".into());
    }
    lock(&DIR).carried.retain(|pr| !found.contains(pr));
    floor::remove_stream(gate_conv);
    let done = eng::run_answer(d, yes, &found);
    // Her reading of their words, kept with the turn (`assistant_turns.timing`) and traced.
    let record = json!({"yes": yes, "words": words, "person_said": person_said, "titles": done.titles,
                        "failed": done.failed});
    crate::trace::ev("director", "answer_preview", record.clone());
    if let Some(t) = lock(&ENGINE.convs)
        .get_mut(&running)
        .and_then(|c| c.turn.as_mut())
    {
        t.timing.insert("answered_preview".into(), record);
    }
    // The topic's waiting turn is answered (when it isn't the one she is in).
    if gate_conv != running {
        eng::update(gate_conv, "state", json!({}), |t| {
            if t.state == State::Confirm && t.proposals.is_empty() {
                t.state = if done.failed {
                    State::Error
                } else {
                    State::Done
                };
            }
        });
    }
    eng::attention_changed();
    Ok(
        json!({"yes": yes, "outcome": outcomes(&done.results), "results": done.results, "said": done.words}),
    )
}

// ---- a turn --------------------------------------------------------------------------------------------------------

/// One number per request she works on (A26: a routine isn't started in the request that drafted it). Her turn moves
/// between conversations (the session's, then its topic's), so their turn numbers can't say which request it is.
static REQUEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The request she is working on now.
pub fn request_no() -> u64 {
    REQUEST.load(std::sync::atomic::Ordering::SeqCst)
}

fn run_one(d: &Arc<Daemon>, req: Req) {
    REQUEST.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let staging = match ensure_session(d) {
        Ok(c) => c,
        Err(e) => {
            if let Some(tx) = &req.tx {
                let _ = tx.send(json!({"event": "assistant", "kind": "error", "error": {"code": "internal", "message": e}}));
            }
            return;
        }
    };
    // The turn waits in the session's conversation until its topic is known.
    let n = {
        let mut convs = lock(&ENGINE.convs);
        let c = convs
            .entry(staging)
            .or_insert_with(|| Conv::new(staging, false));
        c.session = true;
        c.busy = true;
        c.n += 1;
        c.last_used = Instant::now();
        if req.tx.is_some() {
            c.tx = req.tx.clone();
        }
        let t0 = c
            .released
            .take()
            .filter(|r| r.elapsed() < Duration::from_secs(20))
            .unwrap_or(req.t0);
        let mut t = Turn::at(c.n, &req.source, &req.heard, req.speak, t0);
        t.tag = req
            .tag
            .clone()
            .unwrap_or_else(|| format!("r{}", request_no()));
        t.timing.insert("tag".into(), json!(t.tag));
        // What the ears were unsure of, kept with the turn: why a message was held (D74), and what to audit later.
        if !req.doubt.is_empty() {
            t.timing.insert(
                "doubt".into(),
                json!(req
                    .doubt
                    .iter()
                    .map(|(w, p)| json!({"w": w, "p": p}))
                    .collect::<Vec<_>>()),
            );
        }
        t.timing
            .insert("request_ms".into(), json!(t0.elapsed().as_millis() as i64));
        c.set_turn(t);
        c.n
    };
    {
        let mut g = lock(&DIR);
        g.running = Some(staging);
        g.interrupt = false;
        g.carried.clear();
        // Only the person's own words may answer what waited (not news, not an outcome she reports).
        g.text = req.text;
        g.person = req.why == Why::Person;
        g.doubtful =
            req.why == Why::Person && !req.doubt.is_empty() && req.source.ends_with("voice");
        g.phone = req.source.starts_with("phone");
        g.shortcut = req.source == "phone_shortcut";
        g.tag = req.tag.clone().unwrap_or_default();
        g.gate = req
            .gate
            .clone()
            .filter(|_| req.why == Why::Person)
            .map(|(conv, proposals)| Gate {
                conv,
                proposals,
                heard: req.heard.clone(),
                used: false,
            });
    }
    // Her turn is the console's fresh card from here (A28.1; not under the director's lock).
    if req.why == Why::Person {
        eng::console_listening(None);
    }
    *lock(&eng::FOCUS) = staging;
    let fresh = lock(&ENGINE.convs)
        .get(&staging)
        .and_then(|c| c.turn.clone());
    if let Some(t) = fresh {
        let row = eng::save(d, staging, &t);
        if let Some(t) = lock(&ENGINE.convs)
            .get_mut(&staging)
            .and_then(|c| c.turn.as_mut())
            .filter(|t| t.n == n)
        {
            t.row = row;
        }
    }
    let heard = req.heard.clone();
    eng::update(
        staging,
        "heard",
        json!({"heard": heard, "understood": heard}),
        |t| t.state = State::Working,
    );
    eng::attention_changed();
    // Typed in text mode: the tab in front, now (her topic line only names it); the tab becomes the person's.
    if req.text {
        let to = default_topic(d);
        if let Some(c) = lock(&ENGINE.convs).get_mut(&to) {
            c.manual = true;
        }
        move_turn(d, staging, to);
    }
    let conv = turn_body(d, staging, &req);
    let conv = conv.unwrap_or_else(|| lock(&DIR).running.unwrap_or(staging));
    // Done: the conversation it ended in is free, and kept.
    {
        let mut convs = lock(&ENGINE.convs);
        for id in [staging, conv] {
            if let Some(c) = convs.get_mut(&id) {
                c.busy = false;
                c.last_used = Instant::now();
                c.ended = Some(Instant::now());
                c.prev_state = c.turn.as_ref().map(|t| t.state);
            }
        }
    }
    let t = lock(&ENGINE.convs).get(&conv).and_then(|c| c.turn.clone());
    if let Some(t) = t {
        eng::save(d, conv, &t);
    }
    {
        let mut g = lock(&DIR);
        g.running = None;
        g.interrupt = false;
        g.carried.clear();
        g.gate = None;
        g.text = false;
        g.person = false;
        g.doubtful = false;
        g.phone = false;
        g.shortcut = false;
        g.tag.clear();
    }
    eng::attention_changed();
}

/// Her turn, start to end; the conversation it ended in.
fn turn_body(d: &Arc<Daemon>, staging: i64, req: &Req) -> Option<i64> {
    // Her subscription: Claude until 90 % (§1.7's "Ask, voice" row).
    let cfg = eng::config(d);
    let client = eng::CLIENT.get_or_init(|| katniss_llm::Client::new(&d.llm(), &d.paths));
    let mut llm = d.llm();
    if !cfg.assistant.claude_config_dir.trim().is_empty() {
        llm.claude_config_dir = cfg.assistant.claude_config_dir.clone();
    }
    let client = client.with_cfg(&llm);
    let u = client.utilization(now());
    let route = katniss_llm::usage::route(
        katniss_llm::Class::Interactive,
        u.as_ref(),
        &llm,
        false,
        0,
        false,
        now(),
    );
    if route != katniss_llm::Route::Claude {
        let level = u
            .as_ref()
            .and_then(katniss_llm::Utilization::max)
            .map_or("nearly used".into(), |l| format!("at {:.0} %", l * 100.0));
        let to = default_topic(d);
        move_turn(d, staging, to);
        eng::fail(d, to, "not_ready", &format!("I can't think it through right now: your Claude subscription is {level}. Timers and recording still work."));
        return Some(to);
    }
    let mut notes: Vec<String> = std::mem::take(&mut lock(&DIR).notes);
    notes.extend(req.notes.iter().cloned());
    let (mut brain, resumed, carry) = match take_brain(d) {
        Ok(b) => b,
        Err(e) => {
            let to = default_topic(d);
            move_turn(d, staging, to);
            eng::fail(d, to, "not_ready", &format!("I can't start thinking: {e}"));
            return Some(to);
        }
    };
    let learned = learned_for(d, staging, req);
    let mut msg = message(d, req, &notes, carry.as_deref(), &learned);
    let mut retried = false;
    // What the person attached goes with her message as its parts (A24, D59).
    let (parts, attached) = crate::attach::parts(&req.attachments);
    loop {
        let text = if attached.is_empty() {
            msg.clone()
        } else {
            format!("{msg}{attached}\n")
        };
        let sent = if parts.is_empty() {
            brain.send(&text)
        } else {
            brain.send_parts(&text, &parts)
        };
        if let Err(e) = sent {
            brain.stop();
            if resumed && !retried {
                // Today's session couldn't be resumed: a fresh one, with what the day held (A22.3).
                retried = true;
                match restart_fresh(d) {
                    Ok((b, c)) => {
                        brain = b;
                        msg = message(d, req, &notes, c.as_deref(), &learned);
                        continue;
                    }
                    Err(e) => {
                        let to = default_topic(d);
                        move_turn(d, staging, to);
                        eng::fail(d, to, "not_ready", &format!("I can't start thinking: {e}"));
                        return Some(to);
                    }
                }
            }
            let to = default_topic(d);
            move_turn(d, staging, to);
            eng::fail(
                d,
                to,
                "not_ready",
                &format!("I lost my train of thought ({e}); ask me again."),
            );
            return Some(to);
        }
        break;
    }
    let out = stream(d, staging, req, &mut brain, resumed && !retried);
    match out {
        Streamed::Gone(e) if resumed && !retried => {
            // The resumed process died before answering: a fresh session, the same request once more.
            brain.stop();
            match restart_fresh(d) {
                Ok((mut b, c)) => {
                    let msg = message(d, req, &notes, c.as_deref(), &learned);
                    if b.send(&msg).is_err() {
                        b.stop();
                        let to = default_topic(d);
                        move_turn(d, staging, to);
                        eng::fail(
                            d,
                            to,
                            "not_ready",
                            &format!("I can't start thinking ({e})."),
                        );
                        return Some(to);
                    }
                    let out = stream(d, staging, req, &mut b, false);
                    end_turn(d, staging, req, b, out)
                }
                Err(e2) => {
                    let to = default_topic(d);
                    move_turn(d, staging, to);
                    eng::fail(d, to, "not_ready", &format!("I can't start thinking: {e2}"));
                    Some(to)
                }
            }
        }
        out => end_turn(d, staging, req, brain, out),
    }
}

/// Today's session couldn't go on: ended as failed, a fresh one carrying over what the day held. Her process and
/// the carry-over (a note when nothing could be carried, so she never pretends to remember).
fn restart_fresh(d: &Arc<Daemon>) -> Result<(Brain, Option<String>), String> {
    let today = d.clock.day_key(now());
    let row = lock(&DIR).sess.as_ref().map(|s| s.row);
    if let Some(r) = row {
        end_session(d, r, "failed", None);
    }
    let mut s = new_session(d, &today, None)?;
    let carry = s.carry.take().or_else(|| {
        Some("Nothing from earlier today could be carried over: if asked about earlier, say you lost it.".into())
    });
    let b = start_brain(d, s.conv, &s.claude, false)?;
    crate::trace::ev("director", "fresh", json!({"session": s.row}));
    lock(&DIR).sess = Some(s);
    Ok((b, carry))
}

enum Streamed {
    /// Her process ended (or never answered): why.
    Gone(String),
    /// A turn's end, with her texts in order and whether it was cut short.
    End {
        end: TurnEnd,
        texts: Vec<String>,
        cut: bool,
        held: Vec<(speech::Sentence, mouth::SlotCell)>,
        open_cells: Vec<mouth::SlotCell>,
        util: Option<f64>,
    },
    /// It took too long, or her tools didn't load: already failed.
    Failed,
}

/// Reads her process until the turn ends: her words are spoken as they come (after the topic line, which moves the
/// turn), her tool calls and their results are noted, an interrupt is sent when asked for.
fn stream(
    d: &Arc<Daemon>,
    staging: i64,
    req: &Req,
    brain: &mut Brain,
    first_of_resumed: bool,
) -> Streamed {
    let speak = req.speak;
    let news = req.why == Why::News;
    let text = req.text;
    let started = Instant::now();
    let mut last_line = Instant::now();
    let mut got_any = false;
    let mut texts: Vec<String> = Vec::new();
    let mut tool_names: std::collections::HashMap<String, String> = Default::default();
    let mut splitter = speech::Splitter::default();
    let mut streamed = String::new();
    // The start of the text block being written, until it is known whether it is a topic line.
    let mut head = String::new();
    let mut head_open = true;
    // Her topic is known (her line, or her topic_open moved the turn); until then the turn waits in the session.
    let mut chosen = false;
    let mut held: VecDeque<(speech::Sentence, mouth::SlotCell)> = VecDeque::new();
    let mut open_cells: Vec<mouth::SlotCell> = Vec::new();
    let mut sent_interrupt = false;
    let mut util: Option<f64> = None;
    // The last time she was heard in this turn (her words, her `say` tool), and the host's own lines (D74).
    let mut quiet_since = started;
    let mut said_any = false;
    // She began a tool call before saying anything (D76): the host's line need not wait for the silence to run out.
    let mut tool_started = false;
    let mut host_line: Option<Instant> = None;
    let mut host_lines = 0usize;
    let running = || lock(&DIR).running.unwrap_or(staging);
    let hold = |sentences: Vec<speech::Sentence>,
                held: &mut VecDeque<(speech::Sentence, mouth::SlotCell)>,
                open_cells: &mut Vec<mouth::SlotCell>,
                conv: i64| {
        for mut s in sentences {
            let cell: mouth::SlotCell = Arc::new(Mutex::new(slot::STEP));
            open_cells.push(cell.clone());
            if speak && !news {
                let first = held.is_empty() && open_cells.len() == 1 && !eng::spoke_before(conv);
                // A style spoken by a mood voice is instant and costs nothing: it may be the first sentence and
                // doesn't use the answer's one styled sentence, which is for the slow style voice (D63 (5); live test
                // 2026-12-01: an opening [concerned] cost the [sarcastic] after it its style).
                let instant = s.style.is_some_and(|st| crate::clips::instant_style(d, st));
                if s.style.is_some() && !instant && (first || !eng::claim_style(d, conv)) {
                    s.style = None;
                }
                if s.sound.is_some() && !eng::claim_sound(d, conv) {
                    s.sound = None;
                }
                eng::mouth(d).prepare(&s.text, s.mood, s.style);
                held.push_back((s, cell));
            }
        }
    };
    // Her topic line read (in whichever text block it comes: before her tools or after them): the turn moves into it.
    // News waits for the end (a quiet one makes no tab).
    let choose = |d: &Arc<Daemon>, title: String, chosen: &mut bool| {
        if *chosen {
            return;
        }
        *chosen = true;
        if news {
            NEWS_TOPIC
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .replace(title);
            return;
        }
        if running() != staging {
            // Her topic_open moved it already, or it was typed in the tab in front (text mode): a tab not named yet
            // takes her title.
            if text {
                name_placeholder(d, running(), &title);
            }
            return;
        }
        let to = topic_for(d, &title).unwrap_or_else(|_| default_topic(d));
        move_turn(d, staging, to);
    };
    loop {
        if started.elapsed() > eng::TURN_WAIT {
            brain.kill();
            let to = finish_topic(d, staging);
            eng::fail(
                d,
                to,
                "internal",
                "That took too long, so I stopped. Ask me again?",
            );
            return Streamed::Failed;
        }
        if !sent_interrupt && lock(&DIR).interrupt {
            sent_interrupt = true;
            let _ = brain.send_line(&dm::interrupt(&format!("cut-{}", now())));
            let conv = running();
            if let Some(t) = lock(&ENGINE.convs)
                .get_mut(&conv)
                .and_then(|c| c.turn.as_mut())
            {
                t.stopped = true;
            }
            held.clear();
            crate::trace::ev("director", "interrupt", json!({"conv": conv}));
        }
        // Her `say` tool spoke since: that counts as heard.
        if let Some(t) = lock(&DIR).last_say.filter(|t| *t > quiet_since) {
            quiet_since = t;
            said_any = true;
        }
        if speak
            && !news
            && silence_line_due(
                quiet_since.elapsed(),
                said_any,
                host_line.map(|t| t.elapsed()),
                tool_started,
            )
        {
            let line = silence_line(host_lines);
            host_lines += 1;
            host_line = Some(Instant::now());
            crate::trace::ev(
                "director",
                "silence_line",
                json!({"after_ms": quiet_since.elapsed().as_millis() as i64}),
            );
            let mut p = Map::new();
            p.insert("text".into(), json!(line));
            let _ = say(d, running(), &p);
            quiet_since = Instant::now();
            said_any = true;
        }
        let line = match brain.next(Duration::from_millis(100)) {
            Ok(Some(l)) => Some(l),
            Ok(None) => {
                if last_line.elapsed() > eng::LINE_WAIT {
                    brain.kill();
                    let to = finish_topic(d, staging);
                    eng::fail(
                        d,
                        to,
                        "internal",
                        "I stopped hearing back from my own tools. Ask me again?",
                    );
                    return Streamed::Failed;
                }
                None
            }
            Err(e) => {
                if first_of_resumed && !got_any {
                    return Streamed::Gone(e);
                }
                let to = finish_topic(d, staging);
                eng::fail(
                    d,
                    to,
                    "internal",
                    &format!("Something went wrong in my head ({e}). Ask me again?"),
                );
                return Streamed::Failed;
            }
        };
        let mut result = None;
        if let Some(line) = line {
            last_line = Instant::now();
            match model::parse_line(&line, now()) {
                Some(Line::TextDelta(t)) => {
                    got_any = true;
                    let mut piece = t;
                    if head_open {
                        head.push_str(&piece);
                        match dm::topic_line(&head, false) {
                            TopicLine::Pending => continue,
                            TopicLine::Found(title, took) => {
                                piece = head[took..].to_string();
                                head_open = false;
                                choose(d, title, &mut chosen);
                            }
                            TopicLine::Absent => {
                                piece = head.clone();
                                head_open = false;
                            }
                        }
                    }
                    streamed.push_str(&piece);
                    let conv = running();
                    if !piece.trim().is_empty() {
                        quiet_since = Instant::now();
                        said_any = true;
                        if let Some(t) = lock(&ENGINE.convs)
                            .get_mut(&conv)
                            .and_then(|c| c.turn.as_mut())
                        {
                            t.mark("first_words_ms");
                        }
                    }
                    let s = splitter.feed(&piece);
                    hold(s, &mut held, &mut open_cells, conv);
                    let spoken_part = streamed.split("\n---").next().unwrap_or("");
                    let draft = speech::plain(&speech::untag(spoken_part));
                    if let Some(t) = lock(&ENGINE.convs)
                        .get_mut(&conv)
                        .and_then(|c| c.turn.as_mut())
                    {
                        t.draft = draft;
                    }
                }
                Some(Line::ToolStart(_)) => {
                    if !said_any {
                        tool_started = true;
                    }
                }
                Some(Line::BlockStop) => {
                    if head_open && !head.is_empty() {
                        // A text block that is only the topic line.
                        if let TopicLine::Found(title, _) = dm::topic_line(&head, true) {
                            choose(d, title, &mut chosen);
                        }
                        head_open = false;
                    }
                    let s = splitter.flush();
                    hold(s, &mut held, &mut open_cells, running());
                    splitter = speech::Splitter::default();
                }
                Some(Line::Message {
                    texts: parts,
                    tools,
                }) => {
                    got_any = true;
                    let mut cleaned = Vec::new();
                    for (i, t) in parts.iter().enumerate() {
                        let mut t = t.clone();
                        if i == 0 {
                            if let TopicLine::Found(title, took) = dm::topic_line(&t, true) {
                                t = t[took..].trim_start().to_string();
                                choose(d, title, &mut chosen);
                            }
                        }
                        let t = dm::without_topic(&t);
                        if !t.trim().is_empty() {
                            cleaned.push(t);
                        }
                    }
                    let conv = running();
                    if !cleaned.is_empty() {
                        quiet_since = Instant::now();
                        said_any = true;
                        if let Some(t) = lock(&ENGINE.convs)
                            .get_mut(&conv)
                            .and_then(|c| c.turn.as_mut())
                        {
                            t.mark("first_words_ms");
                        }
                    }
                    if streamed.trim().is_empty() {
                        // Not streamed (the tests' fake): her text arrives whole.
                        for t in &cleaned {
                            let mut sp = speech::Splitter::default();
                            let mut s = sp.feed(t);
                            s.extend(sp.flush());
                            hold(s, &mut held, &mut open_cells, conv);
                        }
                    }
                    streamed.clear();
                    head.clear();
                    head_open = true;
                    texts.extend(cleaned.iter().cloned());
                    if !tools.is_empty() {
                        open_cells.clear();
                        if let Some(t) = lock(&ENGINE.convs)
                            .get_mut(&conv)
                            .and_then(|c| c.turn.as_mut())
                        {
                            t.draft.clear();
                        }
                        let lines: Vec<String> = std::mem::take(&mut texts)
                            .iter()
                            .map(|s| model::spoken(&speech::plain(&speech::untag(s))))
                            .filter(|s| !s.is_empty())
                            .collect();
                        for t in &tools {
                            tool_names.insert(t.id.clone(), t.name.clone());
                        }
                        let names: Vec<String> = tools.iter().map(|t| t.name.clone()).collect();
                        // Which tools she reaches for, so the always-loaded core (D68) can be tuned from use.
                        crate::trace::ev("director", "tools", json!({"names": names}));
                        let step_lines = lines.clone();
                        eng::update(
                            conv,
                            "step",
                            json!({"say": lines.join(" "), "tools": names}),
                            |t| {
                                t.steps.extend(step_lines.iter().cloned());
                                t.tools.extend(names.iter().cloned());
                                t.state = State::Working;
                            },
                        );
                    }
                }
                Some(Line::ToolResult { id, is_error, text }) => {
                    if !is_error {
                        if let Some(name) = tool_names.get(&id) {
                            let out = super::show::ToolOut {
                                name: name.rsplit("__").next().unwrap_or(name).to_string(),
                                value: super::show::parse_result(&text),
                            };
                            let conv = running();
                            if let Some(t) = lock(&ENGINE.convs)
                                .get_mut(&conv)
                                .and_then(|c| c.turn.as_mut())
                            {
                                t.outs.push(out);
                            }
                        }
                    }
                }
                Some(Line::Usage {
                    utilization: Some(x),
                    ..
                }) => {
                    util = x.max().or(util);
                }
                Some(Line::Usage { .. }) => {}
                Some(Line::Result(e)) => result = Some(e),
                Some(Line::Init { tools, connected }) if tools == 0 || !connected => {
                    crate::trace::ev(
                        "director",
                        "no_tools",
                        json!({"tools": tools, "connected": connected}),
                    );
                    eprintln!(
                        "katnissd: her tools didn't load (tools {tools}, connected {connected})"
                    );
                    brain.kill();
                    let to = finish_topic(d, staging);
                    eng::fail(d, to, "not_ready", "My tools didn't load, so I can't do that right now. Ask me again in a moment.");
                    return Streamed::Failed;
                }
                Some(Line::Init { .. }) => got_any = true,
                None => {}
            }
        }
        if let Some(end) = result {
            if head_open && !head.is_empty() {
                if let TopicLine::Found(title, _) = dm::topic_line(&head, true) {
                    choose(d, title, &mut chosen);
                }
            }
            // She named no topic: the one in front (or the last one used).
            if !news && running() == staging {
                let to = default_topic(d);
                move_turn(d, staging, to);
            }
            if !head.is_empty() && texts.is_empty() {
                texts.push(dm::without_topic(&head));
            }
            return Streamed::End {
                end,
                texts,
                cut: sent_interrupt,
                held: held.into_iter().collect(),
                open_cells,
                util,
            };
        }
        // Her sentences go to her voice as soon as each is complete (A22.18 (3)): the voice says those waiting together
        // in one breath, and the console shows them as they are heard.
        let conv = running();
        let quiet = lock(&ENGINE.convs)
            .get(&conv)
            .and_then(|c| c.turn.as_ref())
            .is_some_and(|t| t.settled || t.stopped);
        if speak && !news && !quiet {
            while let Some((s, cell)) = held.pop_front() {
                let slot_now = *cell.lock().unwrap_or_else(|e| e.into_inner());
                eng::say_line(
                    d,
                    conv,
                    Kind::Speech,
                    slot_now,
                    &s.text,
                    s.mood,
                    Some(cell),
                    json!({"style": s.style, "sound": s.sound}),
                );
            }
        }
    }
}

/// The topic for a turn that ends early: where it is, or the default one if it never left the session.
fn finish_topic(d: &Arc<Daemon>, staging: i64) -> i64 {
    let now_in = lock(&DIR).running.unwrap_or(staging);
    if now_in != staging {
        return now_in;
    }
    let to = default_topic(d);
    move_turn(d, staging, to);
    to
}

/// Her topic line for a news turn (read before the end; applied only if she speaks).
static NEWS_TOPIC: Mutex<Option<String>> = Mutex::new(None);

/// What a preview does, to tell a replacement from another preview: its tool (a Slack or Jira call), its op (a held
/// call), or the watch it arms.
fn kind_of(d: &Arc<Daemon>, p: &Proposal) -> String {
    match p {
        Proposal::Pending { action, .. } => d
            .db()
            .query_row(
                "SELECT COALESCE(json_extract(payload, '$.tool'), kind) FROM pending_actions WHERE id = ?1",
                [action],
                |r| r.get::<_, String>(0),
            )
            .unwrap_or_else(|_| format!("action {action}")),
        Proposal::Held { held, .. } => {
            super::held_op(*held).unwrap_or_else(|| format!("held {held}"))
        }
        Proposal::Arm { .. } => "arm".into(),
    }
}

fn end_turn(d: &Arc<Daemon>, staging: i64, req: &Req, brain: Brain, out: Streamed) -> Option<i64> {
    let Streamed::End {
        end,
        texts,
        cut,
        held,
        open_cells,
        util,
    } = out
    else {
        put_brain(brain);
        return None;
    };
    put_brain(brain);
    let cfg = eng::config(d);
    eng::record_usage(d, &cfg.llm.models.assistant, &end, util);
    {
        let mut g = lock(&DIR);
        if let Some(s) = g.sess.as_mut() {
            if end.context_tokens > 0 {
                s.context = end.context_tokens;
            }
            let _ = d.db().execute(
                "UPDATE assistant_sessions SET context_tokens = ?2, requests = requests + ?3 WHERE id = ?1",
                params![s.row, s.context, end.num_turns],
            );
        }
    }
    let news = req.why == Why::News;
    let reply = if texts.is_empty() {
        dm::without_topic(&end.text)
    } else {
        texts.join("\n")
    };
    // News she decided not to say: no tab, no sound (the turn stays in the session's conversation, hidden).
    if news && (dm::is_quiet(&reply) || cut) {
        NEWS_TOPIC.lock().unwrap_or_else(|e| e.into_inner()).take();
        let mut convs = lock(&ENGINE.convs);
        if let Some(t) = convs.get_mut(&staging).and_then(|c| c.turn.as_mut()) {
            t.state = State::Done;
            t.say = String::new();
        }
        crate::trace::ev("director", "news_quiet", json!({}));
        return Some(staging);
    }
    if news {
        let title = NEWS_TOPIC.lock().unwrap_or_else(|e| e.into_inner()).take();
        let to = match title {
            Some(t) => topic_for(d, &t).unwrap_or_else(|_| default_topic(d)),
            None => default_topic(d),
        };
        move_turn(d, staging, to);
    }
    let conv = lock(&DIR).running.unwrap_or(staging);
    eng::update(conv, "state", json!({}), |t| {
        t.model_turns = end.num_turns;
        t.mark("result_ms");
        for (k, v) in [
            ("requests", end.num_turns),
            ("model_ms", end.duration_ms),
            ("input_tokens", end.input_tokens),
            ("cache_read_tokens", end.cache_read_tokens),
            ("cache_write_tokens", end.cache_write_tokens),
            ("output_tokens", end.output_tokens),
            ("context_tokens", end.context_tokens),
        ] {
            t.timing.insert(k.into(), json!(v));
        }
    });
    if cut {
        // Cut short by a new request (A22.8): ended quietly; she hears what she had done with the new words.
        let note = {
            let mut convs = lock(&ENGINE.convs);
            let title = convs
                .get(&conv)
                .and_then(|c| c.title.clone())
                .unwrap_or_default();
            convs.get_mut(&conv).and_then(|c| c.turn.as_mut()).map(|t| {
                t.state = if t.proposals.is_empty() {
                    State::Done
                } else {
                    State::Confirm
                };
                if t.say.is_empty() {
                    t.say = t.draft.clone();
                }
                format!(
                    "You were cut short while working on \"{}\" (topic \"{title}\"): {}{}. Say in a few words what you had \
done if it matters, then do the new request.",
                    t.heard,
                    if t.tools.is_empty() {
                        "no tools had run".to_string()
                    } else {
                        format!("tools that ran: {}", t.tools.join(", "))
                    },
                    if t.said.is_empty() {
                        String::new()
                    } else {
                        format!("; you had said: \"{}\"", t.said.join(" "))
                    }
                )
            })
        };
        if let Some(n) = note {
            lock(&DIR).notes.push(n);
        }
        let state = lock(&ENGINE.convs)
            .get(&conv)
            .and_then(|c| c.turn.as_ref().map(|t| t.state))
            .unwrap_or(State::Done);
        eng::take_floor(conv, state);
        eng::update(conv, "done", json!({"interrupted": true}), |_| {});
        return Some(conv);
    }
    if !end.ok {
        let (code, words) = if end.rate_limited {
            ("not_ready", "Claude's usage limit is reached, so I can't think it through now. Timers and recording still work.".to_string())
        } else {
            (
                "internal",
                "I couldn't finish that. Ask me again?".to_string(),
            )
        };
        eng::fail(d, conv, code, &words);
        return Some(conv);
    }
    let (say, screen) = model::split_reply(&speech::untag(&reply));
    if let Some(c) = lock(&ENGINE.convs).get_mut(&conv) {
        if let Some(t) = c.turn.as_mut() {
            let fetch = |tool: &str| eng::fetch_read(d, tool);
            t.show = super::show::build_with(&screen, &t.outs, &fetch);
            if t.show.iter().any(|b| b["type"] == "results") {
                c.card = t.show.clone();
            }
        }
    }
    // Previews that waited in the topic: replaced by her new one when the person spoke about them, else kept.
    let carried = std::mem::take(&mut lock(&DIR).carried);
    // Only what a new one replaces goes: a preview of the same kind (the changed message, the worklog moved), never
    // the others the person spoke about (2026-11-30: "…and still delete the Sprint 9 worklog" was dropped with the rest).
    let drop_old = {
        let fresh_kinds: Vec<String> = {
            let fresh: Vec<Proposal> = lock(&ENGINE.convs)
                .get(&conv)
                .and_then(|c| c.turn.as_ref())
                .map(|t| {
                    t.proposals
                        .iter()
                        .filter(|p| !carried.contains(p))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            fresh.iter().map(|p| kind_of(d, p)).collect()
        };
        let replaced: Vec<Proposal> = if req.replace {
            carried
                .iter()
                .filter(|p| fresh_kinds.contains(&kind_of(d, p)))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        if let Some(t) = lock(&ENGINE.convs)
            .get_mut(&conv)
            .and_then(|c| c.turn.as_mut())
        {
            t.proposals.retain(|p| !replaced.contains(p));
        }
        replaced
    };
    for old in drop_old {
        match old {
            Proposal::Pending { action, .. } => {
                let _ = eng::run_op(
                    d,
                    Target::Katniss,
                    "pending_discard",
                    json!({"action": action}),
                );
            }
            Proposal::Held { held, .. } => {
                let _ = super::take(held);
            }
            Proposal::Arm { task, .. } => {
                let _ = eng::run_op(d, Target::Katniss, "task_cancel", json!({"task": task}));
            }
        }
    }
    let (state, say) = {
        let mut convs = lock(&ENGINE.convs);
        let Some(t) = convs.get_mut(&conv).and_then(|c| c.turn.as_mut()) else {
            return Some(conv);
        };
        if t.question.is_some() {
            let q = t.question.clone().unwrap_or_default();
            (State::Asking, if say.is_empty() { q } else { say })
        } else if !t.proposals.is_empty() {
            let s = if say.is_empty() {
                format!("{} Send it?", t.proposals[0].title())
            } else {
                say
            };
            (State::Confirm, s)
        } else {
            let s = if say.is_empty() {
                t.did.last().map_or(String::new(), |x| x.said.clone())
            } else {
                say
            };
            (State::Done, s)
        }
    };
    let reply_slot = eng::slot_of(state);
    for c in &open_cells {
        *c.lock().unwrap_or_else(|e| e.into_inner()) = reply_slot;
    }
    let settled = lock(&ENGINE.convs)
        .get(&conv)
        .and_then(|c| c.turn.as_ref())
        .is_some_and(|t| t.settled);
    let speak = req.speak;
    let streamed_reply = speak && !open_cells.is_empty() && !news;
    if !settled && !news {
        for (s, cell) in held {
            let slot_now = *cell.lock().unwrap_or_else(|e| e.into_inner());
            let kind = if slot_now == slot::STEP {
                Kind::Speech
            } else {
                Kind::Reply
            };
            eng::say_line(
                d,
                conv,
                kind,
                slot_now,
                &s.text,
                s.mood,
                Some(cell),
                json!({"style": s.style, "sound": s.sound}),
            );
        }
    }
    if streamed_reply {
        if let Some(t) = lock(&ENGINE.convs)
            .get_mut(&conv)
            .and_then(|c| c.turn.as_mut())
        {
            t.reply_spoken = true;
        }
    }
    eng::finish(d, conv, state, say, screen);
    Some(conv)
}

/// The session is compacted when its context passed `assistant.compact_tokens` and nothing waits (A22.3): she writes
/// the carry-over, and a fresh session starts from it (with the day's topics, the last exchanges verbatim).
fn maybe_compact(d: &Arc<Daemon>) {
    let limit = eng::config(d).assistant.compact_tokens as i64;
    let (over, claude) = lock(&DIR)
        .sess
        .as_ref()
        .map_or((false, String::new()), |s| {
            (s.context > limit && limit > 0, s.claude.clone())
        });
    // Her voice can do more or less than her session's instructions say (another voice was chosen, D63): a resumed
    // session keeps its instructions, so she carries over into a fresh one that has the right ones.
    let stale = !claude.is_empty() && session_caps(d, &claude) != Some(voice_caps(d));
    if !over && !stale {
        return;
    }
    let Ok((mut brain, _, _)) = take_brain(d) else {
        return;
    };
    let ask = "[From the laptop, not the person] This conversation is long, so it continues in a fresh session. Write what \
to carry over, plain text, no topic line: for each open topic (number and title) up to five lines with what was asked, \
what was decided or made (keys, numbers, names), and what waits for the person; then, without dropping any: the standing \
rules the person gave you today (what to follow, what to leave alone, when to act without asking), what each of your \
routines and watches covers (the conversations, people and channels), what you promised and have not done yet, and what \
you learned today about how they like things.";
    let carry = (|| -> Option<String> {
        brain.send(ask).ok()?;
        let end = Instant::now() + Duration::from_secs(120);
        let mut texts = Vec::new();
        while Instant::now() < end {
            match brain.next(Duration::from_millis(200)) {
                Ok(Some(l)) => match model::parse_line(&l, now()) {
                    Some(Line::Message { texts: t, .. }) => texts.extend(t),
                    Some(Line::Result(e)) => {
                        eng::record_usage(d, &eng::config(d).llm.models.assistant, &e, None);
                        let t = if texts.is_empty() {
                            e.text
                        } else {
                            texts.join("\n")
                        };
                        return Some(dm::without_topic(&t));
                    }
                    _ => {}
                },
                Ok(None) => {}
                Err(_) => return None,
            }
        }
        None
    })();
    brain.stop();
    let today = d.clock.day_key(now());
    let row = lock(&DIR).sess.as_ref().map(|s| s.row);
    let Some(row) = row else {
        return;
    };
    let Some(carry) = carry.filter(|c| !c.trim().is_empty()) else {
        // Nothing written: the session goes on as it is (Claude Code compacts it itself if it must).
        if let Some(s) = lock(&DIR).sess.as_mut() {
            s.context = 0;
        }
        return;
    };
    end_session(d, row, "compacted", Some(&carry));
    let recent = day_so_far(d, &today).unwrap_or_default();
    let carry_all = format!("{carry}\n\nThe last exchanges, as said:\n{recent}");
    match new_session(d, &today, Some(carry_all)) {
        Ok(s) => {
            crate::trace::ev(
                "director",
                "compacted",
                json!({"from": row, "to": s.row, "why": if stale { "voice" } else { "long" }}),
            );
            lock(&DIR).sess = Some(s);
            prewarm(d);
        }
        Err(e) => eprintln!("katnissd: compaction: {e}"),
    }
}

// ---- her knowledge, rebuilt at idle (A22.7) ------------------------------------------------------------------------

/// How old the knowledge reference may get before it is rebuilt.
const KNOWLEDGE_AGE: Duration = Duration::from_secs(20 * 3600);

/// Once a day, while the laptop is idle and on AC power, in the daytime (§0.3: never at night), the knowledge reference
/// is written again (`katniss assistant knowledge --live`: one model request, counted in `katniss usage`). The next
/// session reads it.
pub fn spawn_keeper(d: Arc<Daemon>) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("knowledge".into())
            .spawn(move || loop {
                std::thread::sleep(Duration::from_secs(600));
                if let Some(why) = knowledge_due(&d) {
                    crate::trace::ev("director", "knowledge", json!({"why": why}));
                    let out = std::process::Command::new(brain::katniss_bin())
                        .args(["assistant", "knowledge", "--live"])
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::piped())
                        .output();
                    if let Some(o) = out.ok().filter(|o| !o.status.success()) {
                        eprintln!(
                            "katnissd: the knowledge rebuild failed: {}",
                            String::from_utf8_lossy(&o.stderr).trim()
                        );
                    }
                }
            });
    });
}

/// Why the knowledge reference is due now, or `None`.
fn knowledge_due(d: &Arc<Daemon>) -> Option<&'static str> {
    use chrono::{TimeZone, Timelike};
    let cfg = eng::config(d);
    if cfg.assistant.mode != "director" || !cfg.llm.enabled || !crate::trace::on_ac() {
        return None;
    }
    let hour = d.clock.tz.timestamp_opt(now(), 0).single()?.hour();
    if !(9..21).contains(&hour) || busy() || eng::quiet_for() < Duration::from_secs(600) {
        return None;
    }
    let file = d.paths.data_dir.join("knowledge.md");
    match std::fs::metadata(&file).and_then(|m| m.modified()) {
        Err(_) => Some("missing"),
        Ok(t) if t.elapsed().unwrap_or_default() > KNOWLEDGE_AGE => Some("a day old"),
        Ok(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_speaks_after_a_silence_and_not_more_often_than_every_fifteen_seconds() {
        let s = Duration::from_secs;
        // Nothing said yet: three seconds of silence is enough; before that she is left to speak.
        assert!(!silence_line_due(s(2), false, None, false));
        assert!(silence_line_due(s(3), false, None, false));
        // Once she has spoken, a long chain may be quiet for fifteen seconds.
        assert!(!silence_line_due(s(14), true, None, false));
        assert!(silence_line_due(s(15), true, None, false));
        // The host's own line is not repeated at once, whatever the silence.
        assert!(!silence_line_due(s(30), false, Some(s(3)), false));
        assert!(silence_line_due(s(30), false, Some(s(15)), false));
    }

    #[test]
    fn a_tool_call_begun_before_any_word_brings_the_hosts_line_at_once_and_after_a_word_it_does_not(
    ) {
        let s = Duration::from_secs;
        assert!(silence_line_due(Duration::ZERO, false, None, true));
        // She had already said her opening line: the tool call changes nothing (the stream never sets the flag then).
        assert!(!silence_line_due(Duration::ZERO, true, None, true));
        // Still not twice in a row.
        assert!(!silence_line_due(s(1), false, Some(s(2)), true));
    }

    #[test]
    fn the_hosts_silence_lines_never_name_a_result() {
        for n in 0..12 {
            let l = silence_line(n).to_lowercase();
            assert!(!l.is_empty() && l.chars().count() < 40, "{l}");
            for bad in ["found", "done", "sent", "created", "here is", "i have"] {
                assert!(!l.contains(bad), "{l} implies a result");
            }
        }
    }
}
