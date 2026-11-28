//! Local days with a configurable start (PLAN §1.3): with `day_starts_at = 04:00`, work at 01:30
//! belongs to the previous day. All timestamps are Unix seconds.

use chrono::{DateTime, Duration, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use chrono_tz::Tz;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayClock {
    pub tz: Tz,
    pub starts_at: NaiveTime,
}

impl DayClock {
    pub fn new(tz: Tz, starts_at: NaiveTime) -> Self {
        Self { tz, starts_at }
    }

    /// The day `ts` belongs to.
    pub fn day_of(&self, ts: i64) -> NaiveDate {
        // Compare instants, not wall-clock times: in a repeated DST hour the local time goes back
        // below the start while the day has already begun.
        let date = self.local(ts).date_naive();
        if ts < self.start_of(date) {
            date - Duration::days(1)
        } else {
            date
        }
    }

    /// `YYYY-MM-DD`, the form stored in `events.day` and `days.day`.
    pub fn day_key(&self, ts: i64) -> String {
        self.day_of(ts).format("%Y-%m-%d").to_string()
    }

    /// `[start, end)` of `day` in Unix seconds. On DST days this is 23 or 25 hours long.
    pub fn bounds(&self, day: NaiveDate) -> (i64, i64) {
        (self.start_of(day), self.start_of(day + Duration::days(1)))
    }

    fn local(&self, ts: i64) -> DateTime<Tz> {
        self.tz
            .timestamp_opt(ts, 0)
            .single()
            .unwrap_or_else(|| DateTime::<chrono::Utc>::MIN_UTC.with_timezone(&self.tz))
    }

    /// The instant the day starts. If the start time is repeated (clocks go back) the first one is
    /// used; if it doesn't exist (clocks go forward) the first instant after the gap.
    fn start_of(&self, day: NaiveDate) -> i64 {
        let mut at = NaiveDateTime::new(day, self.starts_at);
        // A DST gap is at most a few hours; step in minutes until the local time exists.
        for _ in 0..(24 * 60) {
            match self.tz.from_local_datetime(&at) {
                LocalResult::Single(t) => return t.timestamp(),
                LocalResult::Ambiguous(first, _) => return first.timestamp(),
                LocalResult::None => at += Duration::minutes(1),
            }
        }
        unreachable!("no valid local time within a day of {at}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hm(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn ts(tz: Tz, y: i32, mo: u32, day: u32, h: u32, mi: u32) -> i64 {
        tz.with_ymd_and_hms(y, mo, day, h, mi, 0)
            .earliest()
            .unwrap()
            .timestamp()
    }

    #[test]
    fn ist_late_night_work_belongs_to_the_previous_day() {
        let tz = chrono_tz::Asia::Kolkata;
        let c = DayClock::new(tz, hm(4, 0));
        assert_eq!(c.day_of(ts(tz, 2026, 11, 19, 1, 30)), d(2026, 11, 18));
        assert_eq!(c.day_of(ts(tz, 2026, 11, 19, 3, 59)), d(2026, 11, 18));
        assert_eq!(c.day_of(ts(tz, 2026, 11, 19, 4, 0)), d(2026, 11, 19));
        assert_eq!(c.day_of(ts(tz, 2026, 11, 19, 23, 59)), d(2026, 11, 19));
        assert_eq!(c.day_key(ts(tz, 2026, 1, 1, 2, 0)), "2025-12-31");
    }

    #[test]
    fn ist_days_are_24_hours_and_contiguous() {
        let c = DayClock::new(chrono_tz::Asia::Kolkata, hm(4, 0));
        let (s, e) = c.bounds(d(2026, 11, 18));
        assert_eq!(e - s, 86_400);
        assert_eq!(c.bounds(d(2026, 11, 19)).0, e);
        // 04:00 IST = 22:30 UTC the day before.
        assert_eq!(s, ts(chrono_tz::UTC, 2026, 11, 17, 22, 30));
        assert_eq!(c.day_of(s), d(2026, 11, 18));
        assert_eq!(c.day_of(s - 1), d(2026, 11, 17));
    }

    #[test]
    fn midnight_start_is_the_calendar_day() {
        let tz = chrono_tz::Asia::Kolkata;
        let c = DayClock::new(tz, hm(0, 0));
        assert_eq!(c.day_of(ts(tz, 2026, 11, 19, 0, 0)), d(2026, 11, 19));
        assert_eq!(c.day_of(ts(tz, 2026, 11, 18, 23, 59)), d(2026, 11, 18));
    }

    #[test]
    fn dst_spring_forward_day_is_23_hours_and_a_missing_start_moves_after_the_gap() {
        // New York: 2026-03-08 02:00 → 03:00.
        let tz = chrono_tz::America::New_York;
        let c = DayClock::new(tz, hm(4, 0));
        // The gap falls inside the day that starts at 04:00 on 7 March.
        let (s, e) = c.bounds(d(2026, 3, 7));
        assert_eq!(e - s, 23 * 3600);
        assert_eq!(
            c.bounds(d(2026, 3, 8)).1 - c.bounds(d(2026, 3, 8)).0,
            24 * 3600
        );
        // A start inside the gap (02:30 doesn't exist that day) begins at 03:00 local.
        let gap = DayClock::new(tz, hm(2, 30));
        let (s, _) = gap.bounds(d(2026, 3, 8));
        assert_eq!(s, ts(tz, 2026, 3, 8, 3, 0));
        assert_eq!(gap.day_of(s), d(2026, 3, 8));
        assert_eq!(gap.day_of(s - 1), d(2026, 3, 7));
    }

    #[test]
    fn dst_fall_back_day_is_25_hours_and_every_second_has_one_day() {
        // New York: 2026-11-01 02:00 → 01:00.
        let tz = chrono_tz::America::New_York;
        let c = DayClock::new(tz, hm(1, 30));
        let (s, e) = c.bounds(d(2026, 11, 1));
        assert_eq!(
            e - s,
            25 * 3600,
            "01:30 → next 01:30 spans the repeated hour"
        );
        // The repeated 01:30 belongs to 1 Nov (first one starts it); 01:15 the second time too.
        assert_eq!(c.day_of(s), d(2026, 11, 1));
        assert_eq!(c.day_of(s - 1), d(2026, 10, 31));
        let second_0115 = s + 3600 - 15 * 60;
        assert_eq!(c.day_of(second_0115), d(2026, 11, 1));
        // Walk the whole day in 5-minute steps: never leaves 1 Nov.
        let mut t = s;
        while t < e {
            assert_eq!(c.day_of(t), d(2026, 11, 1), "at {t}");
            t += 300;
        }
        assert_eq!(c.day_of(e), d(2026, 11, 2));
    }
}
