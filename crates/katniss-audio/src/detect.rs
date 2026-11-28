//! Telling that a call is going on (PLAN A9.3): an app that makes calls holds a running microphone stream in
//! PipeWire. `calling_apps` reads that from `pw-dump`; `Detector` turns the yes/no of each look into "start
//! recording" and "stop recording" with the delays that keep a blip or a pause from splitting a call.

use serde_json::Value;

/// `app` is a whole word of `name` (so "zen" doesn't match "frozen"); `-` stays inside a word (google-chrome).
fn has_word(name: &str, app: &str) -> bool {
    name.split(|c: char| !(c.is_alphanumeric() || c == '-'))
        .any(|w| w == app)
}

/// The matching apps that currently have a running audio-input stream, in the order PipeWire lists them.
pub fn calling_apps(pw_dump: &str, apps: &[String]) -> Result<Vec<String>, String> {
    let v: Value = serde_json::from_str(pw_dump).map_err(|e| format!("pw-dump: {e}"))?;
    let mut out: Vec<String> = Vec::new();
    for o in v.as_array().ok_or("pw-dump: not a list")? {
        if o["type"] != "PipeWire:Interface:Node" {
            continue;
        }
        let info = &o["info"];
        let props = &info["props"];
        if props["media.class"] != "Stream/Input/Audio" || info["state"] != "running" {
            continue;
        }
        let names = [
            props["application.process.binary"].as_str().unwrap_or(""),
            props["application.name"].as_str().unwrap_or(""),
        ]
        .map(str::to_lowercase);
        if let Some(app) = apps.iter().find(|a| names.iter().any(|n| has_word(n, a))) {
            if !out.contains(app) {
                out.push(app.clone());
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// A call must be seen this long before recording starts (a blip is not a call).
    pub start_after_secs: i64,
    /// The microphone must stay released this long before an automatic recording stops (30 s; was 2 minutes, which felt too slow on the first real call).
    pub stop_after_secs: i64,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            start_after_secs: 6,
            stop_after_secs: 30,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    Start,
    Stop,
}

/// One call is one "session": from the first look that sees the app to the moment it has been gone for
/// `stop_after_secs`. Inside a session recording starts at most once, so stopping by hand doesn't start it again.
#[derive(Debug, Default)]
pub struct Detector {
    pub timing: Timing,
    present_since: Option<i64>,
    absent_since: Option<i64>,
    session: bool,
    /// We started the recording, so we may stop it.
    owned: bool,
    cooldown_until: i64,
}

impl Detector {
    pub fn new(timing: Timing) -> Self {
        Self {
            timing,
            ..Self::default()
        }
    }

    pub fn in_call(&self) -> bool {
        self.session
    }

    pub fn owns_recording(&self) -> bool {
        self.owned
    }

    /// The recording is not ours to stop (it was only announced, or someone started it).
    pub fn disown(&mut self) {
        self.owned = false;
    }

    /// The start failed: don't try again for a minute.
    pub fn start_failed(&mut self, now: i64) {
        self.session = false;
        self.owned = false;
        self.cooldown_until = now + 60;
    }

    /// `present`: an app is on a call right now. `recording`: a recording is running.
    pub fn tick(&mut self, now: i64, present: bool, recording: bool) -> Action {
        if present {
            self.absent_since = None;
            let since = *self.present_since.get_or_insert(now);
            if recording && !self.session {
                // Someone started recording during a call: it is theirs.
                self.session = true;
                self.owned = false;
            }
            if !self.session
                && !recording
                && now >= self.cooldown_until
                && now - since >= self.timing.start_after_secs
            {
                self.session = true;
                self.owned = true;
                return Action::Start;
            }
            if self.session && self.owned && !recording {
                // Stopped by hand while the call goes on: leave it alone until the call ends.
                self.owned = false;
            }
            return Action::None;
        }
        self.present_since = None;
        let since = *self.absent_since.get_or_insert(now);
        if self.session && now - since >= self.timing.stop_after_secs {
            let stop = self.owned && recording;
            self.session = false;
            self.owned = false;
            if stop {
                return Action::Stop;
            }
        }
        Action::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(class: &str, state: &str, binary: &str, name: &str) -> Value {
        json!({"type": "PipeWire:Interface:Node", "info": {"state": state,
            "props": {"media.class": class, "application.process.binary": binary, "application.name": name}}})
    }

    fn apps() -> Vec<String> {
        ["chrome", "firefox", "slack", "zoom"]
            .map(String::from)
            .to_vec()
    }

    #[test]
    fn only_a_running_microphone_stream_of_a_calling_app_counts() {
        let dump = json!([
            node(
                "Stream/Input/Audio",
                "running",
                "chrome",
                "Google Chrome input"
            ),
            node("Stream/Input/Audio", "idle", "firefox", "Firefox"),
            node("Stream/Output/Audio", "running", "slack", "Slack"),
            node("Stream/Input/Audio", "running", "pw-record", "pw-record"),
            node("Stream/Input/Audio", "running", "", "ZOOM VoiceEngine"),
            node("Stream/Input/Audio", "running", "", "Frozen Peak Detect"),
            node(
                "Stream/Input/Audio",
                "running",
                "",
                "Quickshell Peak Detect"
            ),
            node("Audio/Sink", "running", "", "speakers"),
            json!({"type": "PipeWire:Interface:Port"}),
        ])
        .to_string();
        assert_eq!(calling_apps(&dump, &apps()).unwrap(), ["chrome", "zoom"]);
        assert!(calling_apps("[]", &apps()).unwrap().is_empty());
        assert!(calling_apps("nope", &apps()).is_err());
    }

    #[test]
    fn a_call_starts_the_recording_after_the_delay_and_only_once() {
        let mut d = Detector::default();
        assert_eq!(d.tick(0, true, false), Action::None);
        assert_eq!(d.tick(5, true, false), Action::None, "not long enough yet");
        assert_eq!(d.tick(6, true, false), Action::Start);
        assert!(d.owns_recording() && d.in_call());
        assert_eq!(d.tick(10, true, true), Action::None);
        assert_eq!(d.tick(500, true, true), Action::None);
    }

    #[test]
    fn a_blip_is_not_a_call() {
        let mut d = Detector::default();
        d.tick(0, true, false);
        d.tick(3, false, false);
        assert_eq!(
            d.tick(8, true, false),
            Action::None,
            "the clock restarted with the blip"
        );
        assert_eq!(d.tick(14, true, false), Action::Start);
    }

    #[test]
    fn the_recording_stops_thirty_seconds_after_the_microphone_is_released() {
        let mut d = Detector::default();
        d.tick(0, true, false);
        assert_eq!(d.tick(6, true, false), Action::Start);
        assert_eq!(d.tick(100, false, true), Action::None);
        assert_eq!(
            d.tick(150, true, true),
            Action::None,
            "a pause (muted, reconnecting) doesn't end the call"
        );
        assert_eq!(d.tick(200, false, true), Action::None);
        assert_eq!(d.tick(229, false, true), Action::None);
        assert_eq!(d.tick(230, false, true), Action::Stop);
        assert!(!d.in_call());
        // The next call is a new session.
        d.tick(400, true, false);
        assert_eq!(d.tick(406, true, false), Action::Start);
    }

    #[test]
    fn stopping_by_hand_is_not_undone_while_the_call_goes_on() {
        let mut d = Detector::default();
        d.tick(0, true, false);
        d.tick(6, true, false);
        assert_eq!(
            d.tick(60, true, false),
            Action::None,
            "the person stopped it"
        );
        assert_eq!(
            d.tick(120, true, false),
            Action::None,
            "and it stays stopped"
        );
        assert!(!d.owns_recording());
        assert_eq!(d.tick(200, false, false), Action::None);
        assert_eq!(d.tick(400, false, false), Action::None, "nothing to stop");
        d.tick(500, true, false);
        assert_eq!(
            d.tick(506, true, false),
            Action::Start,
            "a new call records again"
        );
    }

    #[test]
    fn a_recording_started_by_hand_is_never_stopped_for_the_person() {
        let mut d = Detector::default();
        assert_eq!(d.tick(0, true, true), Action::None);
        assert!(!d.owns_recording() && d.in_call());
        assert_eq!(d.tick(50, false, true), Action::None);
        assert_eq!(d.tick(400, false, true), Action::None, "theirs to stop");
        assert!(!d.in_call());
    }

    #[test]
    fn a_failed_start_waits_a_minute() {
        let mut d = Detector::default();
        d.tick(0, true, false);
        assert_eq!(d.tick(6, true, false), Action::Start);
        d.start_failed(6);
        assert_eq!(d.tick(20, true, false), Action::None);
        assert_eq!(d.tick(66, true, false), Action::Start);
    }
}
