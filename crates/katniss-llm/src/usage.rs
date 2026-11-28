//! The usage guard (PLAN §1.7): how much of the Claude subscription is used, and which provider a
//! call may go to. Two signals, both normalised to a fraction 0..1: the pre-flight `oauth/usage`
//! endpoint (percent) and the `rate_limit_event` of every call (fraction). Neither refreshes the
//! OAuth token: it is shared with the interactive Claude Code (`docs/API-NOTES.md` §2).

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use katniss_core::config::Llm;
use serde_json::Value;

pub const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
/// A reading is reused for this long.
pub const CACHE_SECS: i64 = 60;
/// Bulk work older than this goes to the fallback instead of waiting for the window (§1.7 table).
pub const BULK_PATIENCE_SECS: i64 = 12 * 3600;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Utilization {
    /// Fractions 0..1.
    pub five_hour: Option<f64>,
    pub seven_day: Option<f64>,
    /// Epoch seconds.
    pub five_hour_resets: Option<i64>,
    pub seven_day_resets: Option<i64>,
    pub at: i64,
}

impl Utilization {
    pub fn max(&self) -> Option<f64> {
        match (self.five_hour, self.seven_day) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    /// When the window that is the binding one resets.
    pub fn binding_reset(&self) -> Option<i64> {
        match (self.five_hour, self.seven_day) {
            (Some(a), Some(b)) if b > a => self.seven_day_resets.or(self.five_hour_resets),
            _ => self.five_hour_resets.or(self.seven_day_resets),
        }
    }

    /// The `rate_limit_event` of a `stream-json` run: `utilization` is a fraction there.
    pub fn from_rate_event(v: &Value, now: i64) -> Option<Self> {
        let w = &v["rate_limit_info"]["unifiedWindows"];
        let five = w["five_hour"]["utilization"].as_f64();
        let seven = w["seven_day"]["utilization"].as_f64();
        if five.is_none() && seven.is_none() {
            return None;
        }
        Some(Self {
            five_hour: five,
            seven_day: seven,
            five_hour_resets: w["five_hour"]["resetsAt"].as_i64(),
            seven_day_resets: w["seven_day"]["resetsAt"].as_i64(),
            at: now,
        })
    }

    /// The `oauth/usage` answer: `utilization` is a percent there, `resets_at` an RFC 3339 string.
    pub fn from_usage_endpoint(v: &Value, now: i64) -> Option<Self> {
        let pct = |k: &str| v[k]["utilization"].as_f64().map(|p| p / 100.0);
        let reset = |k: &str| {
            v[k]["resets_at"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.timestamp())
        };
        let (five, seven) = (pct("five_hour"), pct("seven_day"));
        if five.is_none() && seven.is_none() {
            return None;
        }
        Some(Self {
            five_hour: five,
            seven_day: seven,
            five_hour_resets: reset("five_hour"),
            seven_day_resets: reset("seven_day"),
            at: now,
        })
    }
}

/// `GET oauth/usage` with the account's access token, read now and never written back or logged.
pub fn fetch_endpoint(url: &str, config_dir: &Path, now: i64) -> Result<Utilization, String> {
    let creds = std::fs::read_to_string(config_dir.join(".credentials.json"))
        .map_err(|e| format!("no credentials in {}: {e}", config_dir.display()))?;
    let creds: Value = serde_json::from_str(&creds).map_err(|e| format!("credentials: {e}"))?;
    let oauth = &creds["claudeAiOauth"];
    let token = oauth["accessToken"]
        .as_str()
        .ok_or("credentials hold no access token")?;
    if oauth["expiresAt"]
        .as_i64()
        .is_some_and(|ms| ms / 1000 <= now)
    {
        // Any `claude` run refreshes the file; Katniss must not (shared refresh token).
        return Err("the access token has expired; the next `claude -p` refreshes it".into());
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(url)
        .bearer_auth(token)
        .header("anthropic-beta", "oauth-2025-04-20")
        .send()
        .map_err(|e| format!("usage endpoint: {}", e.without_url()))?;
    if !resp.status().is_success() {
        return Err(format!("usage endpoint answered {}", resp.status()));
    }
    let body: Value = resp.json().map_err(|e| format!("usage endpoint: {e}"))?;
    Utilization::from_usage_endpoint(&body, now)
        .ok_or_else(|| "usage endpoint carried no windows".into())
}

/// Latest known utilization, shared by every call in the process.
#[derive(Default)]
pub struct Guard {
    last: Mutex<Option<Utilization>>,
}

impl Guard {
    pub fn latest(&self) -> Option<Utilization> {
        *self.last.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A reading from a call's own `rate_limit_event`: always at least as fresh as a cached one.
    pub fn observe(&self, u: Utilization) {
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Some(u);
    }

    /// The cached reading if it is under a minute old, otherwise `fetch()`; a failed fetch falls back
    /// to whatever is cached (stale is better than blind), and `None` means "unknown".
    pub fn current(
        &self,
        now: i64,
        fetch: impl FnOnce() -> Result<Utilization, String>,
    ) -> Option<Utilization> {
        if let Some(u) = self.latest().filter(|u| now - u.at < CACHE_SECS) {
            return Some(u);
        }
        match fetch() {
            Ok(u) => {
                self.observe(u);
                Some(u)
            }
            Err(_) => self.latest(),
        }
    }
}

/// Who a call is for; decides which row of the §1.7 table applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Summaries, grouping, cleanup, backfill: Haiku, may wait.
    Bulk,
    /// Daybook, feature and meeting notes: Sonnet.
    Synth,
    /// Ask and voice: Sonnet, never made to wait for Claude below the fallback line.
    Interactive,
    /// Change with AI: routed like Ask (the person is waiting), with its own model (`llm.models.act`).
    Act,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Claude,
    Fallback,
    /// Try again at this time (epoch seconds).
    Wait(i64),
}

/// The §1.7 policy table. `age_secs` is how long the work has been waiting; `rate_limited` means the
/// last Claude call was refused, which counts as a full window.
pub fn route(
    class: Class,
    u: Option<&Utilization>,
    cfg: &Llm,
    fallback_ok: bool,
    age_secs: i64,
    rate_limited: bool,
    now: i64,
) -> Route {
    let level = if rate_limited {
        1.0
    } else {
        u.and_then(Utilization::max).unwrap_or(0.0)
    };
    // Unknown utilization is treated as low (§1.7): rate-limit errors are the backstop.
    let reset = u
        .and_then(Utilization::binding_reset)
        .filter(|&t| t > now)
        .unwrap_or(now + 30 * 60);
    let out_of_claude = if fallback_ok {
        Route::Fallback
    } else {
        Route::Wait(reset)
    };
    if level >= cfg.fallback_at_utilization {
        return out_of_claude;
    }
    if class == Class::Bulk && level >= cfg.bulk_max_utilization {
        return if age_secs > BULK_PATIENCE_SECS {
            out_of_claude
        } else {
            Route::Wait(reset)
        };
    }
    Route::Claude
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn u(five: f64, seven: f64) -> Utilization {
        Utilization {
            five_hour: Some(five),
            seven_day: Some(seven),
            five_hour_resets: Some(1_000),
            seven_day_resets: Some(9_000),
            at: 0,
        }
    }

    #[test]
    fn the_two_signals_use_different_units_but_normalise_the_same() {
        let endpoint = json!({"five_hour":{"utilization":17.0,"resets_at":"2026-11-19T09:09:59.975965+00:00"},
          "seven_day":{"utilization":17.0,"resets_at":"2026-11-24T23:59:59.976025+00:00"}});
        let a = Utilization::from_usage_endpoint(&endpoint, 7).unwrap();
        let event = json!({"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":{
          "five_hour":{"utilization":0.17,"resetsAt":1_795_079_400},
          "seven_day":{"utilization":0.17,"resetsAt":1_795_564_800}}}});
        let b = Utilization::from_rate_event(&event, 7).unwrap();
        assert!((a.five_hour.unwrap() - b.five_hour.unwrap()).abs() < 1e-9);
        assert_eq!(a.five_hour_resets, Some(1_795_079_399));
        assert_eq!(b.five_hour_resets, Some(1_795_079_400));
        // Anything without windows is no reading.
        assert!(Utilization::from_usage_endpoint(&json!({"five_hour":null}), 0).is_none());
        assert!(Utilization::from_rate_event(&json!({"type":"rate_limit_event"}), 0).is_none());
    }

    #[test]
    fn the_binding_window_decides_the_reset() {
        assert_eq!(u(0.5, 0.2).binding_reset(), Some(1_000));
        assert_eq!(u(0.2, 0.5).binding_reset(), Some(9_000));
        assert_eq!(u(0.2, 0.5).max(), Some(0.5));
    }

    /// The §1.7 table, one assertion per cell.
    #[test]
    fn the_policy_table() {
        let cfg = Llm::default(); // 0.60 / 0.90
        let now = 100;
        let r = |class, level: f64, fb, age, rl| {
            route(class, Some(&u(level, 0.0)), &cfg, fb, age, rl, now)
        };
        use Class::*;
        // < 60 %: Claude for everything.
        for c in [Bulk, Synth, Interactive] {
            assert_eq!(r(c, 0.30, true, 0, false), Route::Claude);
        }
        // 60-90 %: bulk waits for the reset (unless it is older than 12 h), the rest is Claude.
        assert_eq!(r(Bulk, 0.75, true, 60, false), Route::Wait(1_000));
        assert_eq!(r(Bulk, 0.75, true, 13 * 3600, false), Route::Fallback);
        assert_eq!(r(Bulk, 0.75, false, 13 * 3600, false), Route::Wait(1_000));
        assert_eq!(r(Synth, 0.75, true, 0, false), Route::Claude);
        assert_eq!(r(Interactive, 0.75, true, 0, false), Route::Claude);
        // >= 90 %, or refused: the fallback, or a wait when it is off.
        for c in [Bulk, Synth, Interactive] {
            assert_eq!(r(c, 0.95, true, 0, false), Route::Fallback);
            assert_eq!(r(c, 0.95, false, 0, false), Route::Wait(1_000));
            assert_eq!(r(c, 0.10, true, 0, true), Route::Fallback);
        }
    }

    #[test]
    fn unknown_utilization_means_claude_and_a_stale_reset_is_not_awaited() {
        let cfg = Llm::default();
        assert_eq!(
            route(Class::Bulk, None, &cfg, true, 0, false, 5),
            Route::Claude
        );
        // A reset in the past would spin: wait half an hour instead.
        let stale = Utilization {
            five_hour: Some(0.8),
            five_hour_resets: Some(3),
            ..Utilization::default()
        };
        assert_eq!(
            route(Class::Bulk, Some(&stale), &cfg, true, 0, false, 5),
            Route::Wait(5 + 1800)
        );
    }

    #[test]
    fn the_guard_caches_for_a_minute_and_falls_back_to_stale() {
        let g = Guard::default();
        let calls = std::cell::Cell::new(0);
        let fetch = |level| {
            let calls = &calls;
            move || {
                calls.set(calls.get() + 1);
                Ok(Utilization {
                    five_hour: Some(level),
                    at: 10,
                    ..Utilization::default()
                })
            }
        };
        assert_eq!(g.current(10, fetch(0.2)).unwrap().five_hour, Some(0.2));
        assert_eq!(g.current(40, fetch(0.9)).unwrap().five_hour, Some(0.2));
        assert_eq!(calls.get(), 1);
        // Older than a minute: fetched again; when that fails the stale reading is kept.
        assert_eq!(g.current(100, fetch(0.5)).unwrap().five_hour, Some(0.5));
        let failing = || Err::<Utilization, _>("down".to_string());
        assert_eq!(g.current(1_000, failing).unwrap().five_hour, Some(0.5));
        assert!(Guard::default().current(0, failing).is_none());
        // A call's own rate_limit_event is newer than the cache.
        g.observe(Utilization {
            five_hour: Some(0.99),
            at: 1_000,
            ..Utilization::default()
        });
        assert_eq!(g.current(1_010, failing).unwrap().five_hour, Some(0.99));
    }

    #[test]
    fn an_expired_token_is_never_used_or_refreshed() {
        let dir = std::env::temp_dir().join(format!("katniss-usage-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(".credentials.json"),
            r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat-TEST","expiresAt":1000}}"#,
        )
        .unwrap();
        let e = fetch_endpoint("http://127.0.0.1:9/usage", &dir, 5_000).unwrap_err();
        assert!(e.contains("expired"), "{e}");
        assert!(
            !e.contains("TEST"),
            "the token must never appear in an error"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
