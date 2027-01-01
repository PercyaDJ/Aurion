//! Night marker: lets a night interrupted by a power cut resume on its own.
//!
//! When a night starts, a small `night.json` is written next to the config
//! (on the SD card). It is removed only when the night ends normally. If the
//! Pi boots and finds it, the previous night was interrupted (battery empty
//! or swapped, cable pulled): the orchestrator keeps the hotspot up for
//! [`RESUME_DELAY_SECS`] so the user can cancel from the phone, then resumes
//! the capture without anyone touching the camera.
//!
//! The Raspberry Pi 4 has no battery-backed clock: after a power cut the
//! time can be wrong until a phone connects. The plan is therefore
//! re-evaluated at the end of the waiting window (a phone that connected
//! meanwhile has corrected the clock), the remaining time is capped by the
//! planned duration, and a night that keeps falling resumes at most
//! [`MAX_RESUMES`] times in a row. The marker also notes the time every few
//! minutes: the clock never restarts before it.

use std::path::Path;

use crate::core::time::{local_earliest, plus_secs, secs_between, Time, Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};

use crate::core::models::TimeRange;

/// Seconds the hotspot stays up before an interrupted night resumes.
pub const RESUME_DELAY_SECS: u64 = 300;
/// A failing battery must not cause an endless reboot / resume loop: restarts
/// in a row, counted again from zero once a resumed night photographs well.
pub const MAX_RESUMES: u32 = 3;
/// Expedition mode: nobody used the interface for this long → the night
/// starts on its own.
pub const AUTO_START_IDLE_SECS: u64 = 300;
/// Pi 5: sleep (powered off) while the night starts in more than this.
pub const SLEEP_IF_START_IN_SECS: i64 = 2 * 3600;
/// Wake-up programmed this long before the start of the night (boot, then
/// the automatic start window).
pub const WAKE_LEAD_SECS: i64 = 10 * 60;

/// End of the night around sunrise: this long before, or after.
const SUNRISE_MARGIN_SECS: i64 = 30 * 60;
/// Share of the battery that may be planned: the rest covers what is not
/// measured (colder night, tired battery).
const BATTERY_SHARE: f64 = 0.9;

/// End of the night chosen by [`morning_end`].
#[derive(Debug, Clone, PartialEq)]
pub struct MorningEnd {
    pub end: ZonedDateTime,
    /// 30 min after sunrise (true) or 30 min before (false).
    pub after_sunrise: bool,
    /// Energy needed from now to 30 min after sunrise (Wh).
    pub needed_wh: f64,
}

/// "Finir au lever du soleil": 30 min before sunrise, or 30 min after when
/// the expected energy fits in the battery. The Pi cannot read the level of a
/// power bank: the choice rests on the settings, from the launch (`now`,
/// battery full) and not from dusk. `None`: option off, no place, or no
/// sunrise late enough (keep the end already planned).
pub fn morning_end(now: &ZonedDateTime, dusk: &ZonedDateTime, config: &crate::core::config::AppConfig) -> Option<MorningEnd> {
    let place = config.location.as_ref()?.place();
    if !config.time_range.sunrise_end {
        return None;
    }
    let (_, sunrise) = crate::core::sky::night_between(dusk, place, crate::core::sky::SUNRISE_DEG)?;
    let (before, after) = (plus_secs(&sunrise, -SUNRISE_MARGIN_SECS), plus_secs(&sunrise, SUNRISE_MARGIN_SECS));
    if before <= *dusk {
        return None;
    }
    let needed_wh = secs_between(now, &after) as f64 / 3600.0 * config.power.night_watts;
    let after_sunrise = needed_wh <= config.power.battery_wh * BATTERY_SHARE;
    Some(MorningEnd { end: if after_sunrise { after } else { before }, after_sunrise, needed_wh })
}

/// Start and end of the coming night computed from the Sun, as launched `now`.
/// `None`: timer, fixed range, no place, or a Sun that does not go low enough.
pub fn sun_night(now: &ZonedDateTime, config: &crate::core::config::AppConfig) -> Option<(ZonedDateTime, ZonedDateTime)> {
    use crate::core::sky::{night_between, NAUTICAL_START_DEG, TWILIGHT_GATE_DEG};
    let range = &config.time_range;
    if !range.auto_twilight || range.duration_hours.is_some() {
        return None;
    }
    let place = config.location.as_ref()?.place();
    let dark = night_between(now, place, TWILIGHT_GATE_DEG);
    let nautical = range.nautical_start.then(|| night_between(now, place, NAUTICAL_START_DEG)).flatten();
    let (start, end) = match (nautical, dark) {
        (Some((dusk, _)), Some((_, dawn))) => (dusk, dawn),
        (one, other) => one.or(other)?,
    };
    let end = morning_end(now, &start, config).map(|m| m.end).unwrap_or(end);
    Some((start, end))
}

/// Next time `t` occurs strictly after `after` (local time).
/// A time skipped by a daylight saving change is skipped that day; a repeated
/// one gives its first occurrence.
pub fn next_occurrence(after: ZonedDateTime, t: Time) -> ZonedDateTime {
    let tz = after.time_zone().clone();
    let mut day = after.date();
    loop {
        if let Some(dt) = local_earliest(day.to_datetime(t), &tz) {
            if dt > after {
                return dt;
            }
        }
        day = day.tomorrow().expect("date in range");
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NightMarker {
    /// When the night was launched (Unix milliseconds).
    pub started_epoch_ms: i64,
    /// Planned end (Unix milliseconds): timer mode, or range computed from the
    /// Sun. None = fixed time range.
    pub end_epoch_ms: Option<i64>,
    /// Timer mode: planned duration, upper bound of any resumed capture.
    pub duration_hours: Option<f64>,
    /// Number of times this night already resumed.
    #[serde(default)]
    pub resumes: u32,
    /// Night folder on the key: a resumed night continues in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// Last time the night was known to run: a board without a hardware clock
    /// restarts in the past, never before this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_epoch_ms: Option<i64>,
    /// The board was already restarted because of a silent camera.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rebooted: bool,
}

/// What an interrupted night should do now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ResumePlan {
    /// Time range mode: resume, the range decides when to stop.
    Range,
    /// Timer mode: capture for this many more hours.
    Timer(f64),
}

impl NightMarker {
    pub fn new(now: ZonedDateTime, duration_hours: Option<f64>) -> Self {
        let started = now.timestamp().as_millisecond();
        Self {
            started_epoch_ms: started,
            end_epoch_ms: duration_hours.map(|h| started + (h * 3_600_000.0) as i64),
            duration_hours,
            resumes: 0,
            session: None,
            seen_epoch_ms: None,
            rebooted: false,
        }
    }

    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        crate::core::config::write_atomic(path, &json, 0o600)
    }

    /// Clock to set after a power cut, when the current one is behind the last
    /// known moment of the night. The length of the cut stays unknown.
    pub fn clock_floor(&self, now: Timestamp) -> Option<Timestamp> {
        let seen = Timestamp::from_millisecond(self.seen_epoch_ms?).ok()?;
        (now < seen).then_some(seen)
    }

    pub fn remove(path: &Path) {
        let _ = std::fs::remove_file(path);
    }

    /// Whether the night should resume at `now`, and how.
    pub fn resume_plan(&self, now: ZonedDateTime, range: &TimeRange) -> Option<ResumePlan> {
        if self.resumes >= MAX_RESUMES {
            return None;
        }
        let now_ms = now.timestamp().as_millisecond();
        match (self.end_epoch_ms, self.duration_hours) {
            (Some(end), Some(total)) => {
                let remaining = (end - now_ms) as f64 / 3_600_000.0;
                // Less than a minute left: the night is over.
                (remaining > 1.0 / 60.0).then(|| ResumePlan::Timer(remaining.min(total)))
            }
            // Range computed from the Sun: over once its own end is past
            (Some(end), None) => (now_ms < end).then_some(ResumePlan::Range),
            _ => {
                // The night launched at `started` ends at the first range end
                // after it (launched at 14:00 for 21:00 → 06:00 tomorrow).
                let started = Timestamp::from_millisecond(self.started_epoch_ms).ok()?.to_zoned_datetime(now.time_zone().clone());
                let cycle_end = next_occurrence(started, range.end);
                (now < cycle_end).then_some(ResumePlan::Range)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::time::{hm, local_tz, plus_secs};

    const DAY: i64 = 24 * 3600;

    fn at(h: i8, m: i8) -> ZonedDateTime {
        local_earliest(jiff::civil::date(2026, 1, 15).at(h, m, 0, 0), &local_tz()).unwrap()
    }

    fn range() -> TimeRange {
        TimeRange { start: hm(21, 0), end: hm(6, 0) }
    }

    #[test]
    fn timer_night_resumes_for_the_remaining_time_only() {
        let m = NightMarker::new(at(21, 0), Some(6.0));
        assert_eq!(m.resume_plan(at(23, 0), &range()), Some(ResumePlan::Timer(4.0)));
        assert_eq!(m.resume_plan(plus_secs(&at(3, 0), DAY), &range()), None, "night over");
    }

    /// Tromsø on 31 March 2027, launched when the Sun reaches -12°.
    fn tromso_night() -> (ZonedDateTime, crate::core::config::AppConfig) {
        let location = Some(crate::core::config::LocationConfig { name: "Tromsø".into(), latitude: 69.65, longitude: 18.96 });
        let mut c = crate::core::config::AppConfig { location, ..Default::default() };
        c.time_range.sunrise_end = true;
        let noon = crate::core::time::utc(jiff::civil::date(2027, 3, 31).at(12, 0, 0, 0)).to_zoned_datetime(jiff::tz::TimeZone::UTC);
        let place = c.location.as_ref().unwrap().place();
        (crate::core::sky::night_between(&noon, place, -12.0).unwrap().0, c)
    }

    #[test]
    fn the_battery_decides_the_end_around_sunrise() {
        let (dusk, mut c) = tromso_night();
        // Sunrise on 1 April at 03:50 UTC (05:50 in Norway)
        let long = morning_end(&dusk, &dusk, &c).unwrap();
        assert!(long.after_sunrise && (55.0..58.0).contains(&long.needed_wh), "{:?}", long);
        assert!((long.end.hour(), long.end.minute()) >= (4, 15) && (long.end.hour(), long.end.minute()) <= (4, 25), "{:?}", long);
        // Launched three hours earlier: the wait counts, the battery is too short
        let early = morning_end(&plus_secs(&dusk, -3 * 3600), &dusk, &c).unwrap();
        assert!(!early.after_sunrise, "{:?}", early);
        assert_eq!(secs_between(&early.end, &long.end), 3600);
        // Weaker battery
        c.power.battery_wh = 60.0;
        assert!(!morning_end(&dusk, &dusk, &c).unwrap().after_sunrise);
        c.time_range.sunrise_end = false;
        assert_eq!(morning_end(&dusk, &dusk, &c), None);
    }

    #[test]
    fn length_of_the_night_from_the_sun() {
        let (dusk, mut c) = tromso_night();
        assert_eq!(sun_night(&dusk, &c), None, "fixed range");
        c.time_range.auto_twilight = true;
        let hours = |c: &crate::core::config::AppConfig| {
            let (a, b) = sun_night(&plus_secs(&dusk, -4 * 3600), c).unwrap();
            secs_between(&a, &b) as f64 / 3600.0
        };
        c.time_range.sunrise_end = false;
        assert!((4.6..5.1).contains(&hours(&c)), "-12° to -12°: {}", hours(&c));
        c.time_range.nautical_start = true;
        c.time_range.sunrise_end = true;
        assert!((8.3..8.8).contains(&hours(&c)), "-6° to 30 min before sunrise: {}", hours(&c));
    }

    #[test]
    fn a_night_planned_from_the_sun_does_not_resume_after_its_end() {
        let mut m = NightMarker::new(at(21, 0), None);
        m.end_epoch_ms = Some(plus_secs(&at(5, 20), DAY).timestamp().as_millisecond());
        assert_eq!(m.resume_plan(plus_secs(&at(5, 0), DAY), &range()), Some(ResumePlan::Range));
        assert_eq!(m.resume_plan(plus_secs(&at(5, 30), DAY), &range()), None, "even inside the fixed range");
    }

    #[test]
    fn clock_behind_never_extends_the_night() {
        // After a power cut the Pi 4 clock can be far in the past
        let m = NightMarker::new(at(21, 0), Some(6.0));
        let past = local_earliest(jiff::civil::date(2020, 1, 1).at(0, 0, 0, 0), &local_tz()).unwrap();
        assert_eq!(m.resume_plan(past, &range()), Some(ResumePlan::Timer(6.0)));
    }

    #[test]
    fn range_night_resumes_inside_the_range_or_shortly_after_launch() {
        let m = NightMarker::new(at(18, 0), None);
        assert_eq!(m.resume_plan(at(19, 0), &range()), Some(ResumePlan::Range), "launched early, still waiting");
        assert_eq!(m.resume_plan(at(23, 30), &range()), Some(ResumePlan::Range));
        let next_morning = plus_secs(&at(10, 0), DAY);
        assert_eq!(m.resume_plan(next_morning, &range()), None, "past night");
    }

    #[test]
    fn range_night_launched_in_the_morning_still_resumes_in_the_evening() {
        // Pi 5 powered off until the night, or battery swapped in the afternoon
        let m = NightMarker::new(at(7, 0), None);
        assert_eq!(m.resume_plan(at(20, 50), &range()), Some(ResumePlan::Range));
        assert_eq!(m.resume_plan(plus_secs(&at(5, 59), DAY), &range()), Some(ResumePlan::Range));
        assert_eq!(m.resume_plan(plus_secs(&at(6, 1), DAY), &range()), None, "that night is over");
    }

    #[test]
    fn next_occurrences() {
        let t = hm(21, 0);
        assert_eq!(next_occurrence(at(14, 0), t), at(21, 0));
        assert_eq!(next_occurrence(at(21, 0), t), plus_secs(&at(21, 0), DAY), "strictly after");
        assert_eq!(next_occurrence(at(23, 0), t), plus_secs(&at(21, 0), DAY));
    }

    #[test]
    fn a_clock_that_went_back_is_put_forward() {
        let mut m = NightMarker::new(at(21, 0), None);
        assert_eq!(m.clock_floor(at(18, 0).timestamp()), None, "never seen running");
        let two = plus_secs(&at(2, 0), DAY).timestamp();
        m.seen_epoch_ms = Some(two.as_millisecond());
        assert_eq!(m.clock_floor(at(21, 5).timestamp()), Some(two));
        assert_eq!(m.clock_floor(plus_secs(&at(2, 10), DAY).timestamp()), None, "hardware clock: right");
    }

    #[test]
    fn resumes_are_limited() {
        let mut m = NightMarker::new(at(21, 0), Some(6.0));
        m.resumes = MAX_RESUMES;
        assert_eq!(m.resume_plan(at(22, 0), &range()), None);
    }

    #[test]
    fn marker_roundtrip_and_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("night.json");
        assert!(NightMarker::load(&p).is_none());
        let m = NightMarker::new(at(21, 0), Some(2.5));
        m.save(&p).unwrap();
        assert_eq!(NightMarker::load(&p), Some(m));
        std::fs::write(&p, b"{broken").unwrap();
        assert!(NightMarker::load(&p).is_none(), "a corrupt marker is ignored");
        NightMarker::remove(&p);
        assert!(!p.exists());
    }
}
