//! Heat of the closed enclosure during the night.
//!
//! The Raspberry Pi warms the box, and the lens with it. The lens has no
//! thermometer: the sensor sits just behind it and is read at every photo, a
//! few degrees above the lens (calculated, see docs/CAMERA_ZWO.md). Too hot:
//! the photos are spaced out, then the night ends cleanly. A missing or absurd
//! reading never counts: a thermometer out of order must not cost a night.

use std::time::Duration;

use tokio::time::Instant;

use crate::core::config::HeatConfig;

/// Time above `slow_c` before the photos are spaced out.
pub const SLOW_AFTER: Duration = Duration::from_secs(5 * 60);
/// Time above `stop_c` before the night ends, or this many readings in a row.
pub const STOP_AFTER: Duration = Duration::from_secs(2 * 60);
pub const STOP_READINGS: u32 = 3;
/// Between two photos, start to start, while spaced out.
pub const SLOW_INTERVAL_SECS: u32 = 60;
/// Back to the normal pace this far below `slow_c`.
const RELEASE_C: f64 = 3.0;
/// Without a reading for this long, the last ones no longer mean anything.
const STALE: Duration = Duration::from_secs(15 * 60);
/// Beyond this no camera answers any more: a wrong reading.
const PLAUSIBLE_C: std::ops::RangeInclusive<f64> = -50.0..=95.0;
/// The processor heats the box: a sensor hotter than it by this much is a
/// wrong reading.
const ABOVE_PROCESSOR_C: f64 = 10.0;

/// A reading that can be believed.
pub fn plausible(sensor_c: Option<f64>, processor_c: Option<f64>) -> Option<f64> {
    sensor_c
        .filter(|t| PLAUSIBLE_C.contains(t))
        .filter(|t| processor_c.is_none_or(|p| *t <= p + ABOVE_PROCESSOR_C))
}

/// What has just changed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HeatChange {
    Warm(f64),
    Slowed(f64),
    Released(f64),
    Stop(f64),
}

/// Heat of this night, fed with every photo.
#[derive(Debug, Default)]
pub struct HeatWatch {
    read_at: Option<Instant>,
    warned: bool,
    hot_since: Option<Instant>,
    slowed: bool,
    /// First reading above `stop_c`, and how many in a row.
    burning: Option<(Instant, u32)>,
    stop: bool,
}

impl HeatWatch {
    pub fn observe(&mut self, now: Instant, sensor_c: Option<f64>, processor_c: Option<f64>, limits: &HeatConfig) -> Option<HeatChange> {
        if self.read_at.is_some_and(|t| now - t > STALE) {
            *self = Self { warned: self.warned, ..Self::default() };
        }
        let t = plausible(sensor_c, processor_c)?;
        self.read_at = Some(now);

        if t >= limits.stop_c {
            let (since, readings) = self.burning.map_or((now, 1), |(s, n)| (s, n + 1));
            self.burning = Some((since, readings));
            if !self.stop && (readings >= STOP_READINGS || now - since >= STOP_AFTER) {
                self.stop = true;
                return Some(HeatChange::Stop(t));
            }
        } else {
            self.burning = None;
        }

        if t >= limits.slow_c {
            let since = *self.hot_since.get_or_insert(now);
            if !self.slowed && now - since >= SLOW_AFTER {
                self.slowed = true;
                return Some(HeatChange::Slowed(t));
            }
        } else {
            self.hot_since = None;
            if self.slowed && t < limits.slow_c - RELEASE_C {
                self.slowed = false;
                return Some(HeatChange::Released(t));
            }
        }

        if t >= limits.warn_c && !self.warned {
            self.warned = true;
            return Some(HeatChange::Warm(t));
        }
        None
    }

    /// The night must end.
    pub fn stop(&self) -> bool {
        self.stop
    }

    /// Least time between two photos (0: no limit).
    pub fn interval_secs(&self) -> u32 {
        if self.slowed { SLOW_INTERVAL_SECS } else { 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds one reading every `step` seconds; returns the changes with their time.
    fn feed(w: &mut HeatWatch, start: Instant, step: u64, temps: &[Option<f64>]) -> Vec<(u64, HeatChange)> {
        temps.iter().enumerate().filter_map(|(i, t)| {
            let s = i as u64 * step;
            w.observe(start + Duration::from_secs(s), *t, Some(75.0), &HeatConfig::default()).map(|c| (s, c))
        }).collect()
    }

    #[test]
    fn a_cold_night_changes_nothing() {
        let mut w = HeatWatch::default();
        assert!(feed(&mut w, Instant::now(), 20, &[Some(12.0); 100]).is_empty());
        assert_eq!((w.stop(), w.interval_secs()), (false, 0));
    }

    #[test]
    fn five_minutes_at_55_space_the_photos_out_until_it_cools() {
        let mut w = HeatWatch::default();
        let t0 = Instant::now();
        let c = feed(&mut w, t0, 20, &[Some(56.0); 16]);
        assert_eq!(c, vec![(0, HeatChange::Warm(56.0)), (300, HeatChange::Slowed(56.0))]);
        assert_eq!(w.interval_secs(), SLOW_INTERVAL_SECS);
        // Just below the limit: still spaced out, the pace does not flicker
        let t1 = t0 + Duration::from_secs(320);
        assert!(feed(&mut w, t1, 60, &[Some(54.0), Some(52.5)]).is_empty());
        assert_eq!(feed(&mut w, t1 + Duration::from_secs(120), 60, &[Some(51.0)]), vec![(0, HeatChange::Released(51.0))]);
        assert_eq!((w.interval_secs(), w.stop()), (0, false));
    }

    #[test]
    fn sixty_degrees_stop_after_three_readings_or_two_minutes() {
        let mut w = HeatWatch::default();
        let c = feed(&mut w, Instant::now(), 10, &[Some(61.0); 3]);
        assert_eq!(c.last(), Some(&(20, HeatChange::Stop(61.0))));
        assert!(w.stop());
        let mut w = HeatWatch::default();
        assert_eq!(feed(&mut w, Instant::now(), 120, &[Some(61.0); 2]).last(), Some(&(120, HeatChange::Stop(61.0))));
        // Two peaks apart are not three readings in a row
        let mut w = HeatWatch::default();
        feed(&mut w, Instant::now(), 10, &[Some(61.0), Some(61.0), Some(58.0), Some(61.0), Some(61.0)]);
        assert!(!w.stop());
    }

    #[test]
    fn missing_and_absurd_readings_never_stop_a_night() {
        for bad in [None, Some(f64::NAN), Some(150.0), Some(-60.0), Some(93.0)] {
            let mut w = HeatWatch::default();
            assert!(feed(&mut w, Instant::now(), 20, &[bad; 200]).is_empty(), "{:?}", bad);
            assert_eq!((w.stop(), w.interval_secs()), (false, 0));
        }
        // Hotter than the processor that heats the box: impossible
        assert_eq!(plausible(Some(62.0), Some(40.0)), None);
        assert_eq!(plausible(Some(62.0), None), Some(62.0));
    }

    #[test]
    fn a_thermometer_that_goes_silent_lets_the_pace_go() {
        let mut w = HeatWatch::default();
        let t0 = Instant::now();
        feed(&mut w, t0, 20, &[Some(56.0); 16]);
        w.observe(t0 + Duration::from_secs(600), None, None, &HeatConfig::default());
        assert_eq!(w.interval_secs(), SLOW_INTERVAL_SECS);
        w.observe(t0 + Duration::from_secs(1300), None, None, &HeatConfig::default());
        assert_eq!(w.interval_secs(), 0);
    }
}
