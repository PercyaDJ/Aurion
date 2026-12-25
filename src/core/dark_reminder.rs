//! "Faites vos darks" reminder.
//!
//! Darks must be taken with the same ISO, the same exposure time and, as far
//! as possible, the same sensor temperature as the night. During the
//! capture, [`NightStats`] accumulates the settings of every saved frame; at
//! the end of the night its usual settings are written as a [`DarkReminder`] in
//! `dark_reminder.json`, next to the config (SD card). At the next power-on
//! the home screen shows it with a button that starts the darks at these
//! settings. The file is removed once a dark series at these settings
//! succeeds, or when the user dismisses the reminder.
//!
//! Aurora frames have a shorter exposure than the quiet sky: a dark at the
//! average of both would match neither. They get their own series, asked for
//! once the one of the quiet sky is done.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Settings accumulated over the saved frames of a night.
#[derive(Debug, Clone, Default)]
pub struct NightStats {
    frames: u32,
    sky: SettingsCount,
    aurora: SettingsCount,
    iso_min: u32,
    iso_max: u32,
    shutter_min: u64,
    shutter_max: u64,
    temp_sum: f64,
    temp_count: u32,
    sensor_sum: f64,
    sensor_count: u32,
}

/// Frames per (ISO, exposure time in µs).
#[derive(Debug, Clone, Default)]
struct SettingsCount(BTreeMap<(u32, u64), u32>);

impl SettingsCount {
    fn add(&mut self, iso: u32, shutter_us: u64) {
        *self.0.entry((iso, shutter_us)).or_default() += 1;
    }

    fn all(&self, other: &Self) -> Self {
        let mut sum = self.clone();
        for (k, n) in &other.0 {
            *sum.0.entry(*k).or_default() += n;
        }
        sum
    }

    /// The darks to take: the settings used most often when they stand out
    /// (a dark is only exact at the settings of the photo), else the average.
    /// The exposure is rounded to the millisecond.
    fn usual(&self) -> Option<DarkSettings> {
        let frames: u32 = self.0.values().sum();
        let (&(iso, shutter), &most) = self.0.iter().max_by_key(|(_, n)| **n)?;
        let n = frames as u64;
        let (iso, shutter) = if most > 1 && most * USUAL_SHARE >= frames {
            (iso, shutter)
        } else {
            let sum = |f: fn(&(u32, u64)) -> u64| self.0.iter().map(|(k, c)| f(k) * *c as u64).sum::<u64>();
            (((sum(|k| k.0 as u64) + n / 2) / n) as u32, sum(|k| k.1) / n)
        };
        Some(DarkSettings { iso, shutter_us: ((shutter + 500) / 1000).max(1) * 1000, frames })
    }
}

/// Settings stand out when at least one frame in this many uses them.
const USUAL_SHARE: u32 = 4;

/// ISO and exposure time of a dark series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DarkSettings {
    pub iso: u32,
    pub shutter_us: u64,
    /// Number of saved frames they come from.
    pub frames: u32,
}

/// Origin of the temperature of a reminder.
pub const TEMP_SENSOR: &str = "capteur";
pub const TEMP_CPU: &str = "processeur";

impl NightStats {
    pub fn new() -> Self {
        Self::default()
    }

    /// One saved frame, with the processor temperature when known.
    pub fn add(&mut self, iso: u32, shutter_us: u64, temp_c: Option<f64>) {
        self.add_frame(iso, shutter_us, false, None, temp_c);
    }

    /// One saved frame with the sensor temperature reported by the camera
    /// (`SensorTemperature`) and the processor one. The sensor value is
    /// used whenever the camera reported it; the processor temperature is
    /// the fallback.
    pub fn add_frame(&mut self, iso: u32, shutter_us: u64, aurora: bool, sensor_c: Option<f64>, cpu_c: Option<f64>) {
        if let Some(t) = sensor_c.filter(|t| t.is_finite()) {
            self.sensor_sum += t;
            self.sensor_count += 1;
        }
        let temp_c = cpu_c;
        if self.frames == 0 {
            self.iso_min = iso;
            self.iso_max = iso;
            self.shutter_min = shutter_us;
            self.shutter_max = shutter_us;
        }
        self.frames += 1;
        if aurora { &mut self.aurora } else { &mut self.sky }.add(iso, shutter_us);
        self.iso_min = self.iso_min.min(iso);
        self.iso_max = self.iso_max.max(iso);
        self.shutter_min = self.shutter_min.min(shutter_us);
        self.shutter_max = self.shutter_max.max(shutter_us);
        if let Some(t) = temp_c.filter(|t| t.is_finite()) {
            self.temp_sum += t;
            self.temp_count += 1;
        }
    }

    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// Usual settings of the night, None when no frame was saved (nothing to
    /// calibrate).
    pub fn reminder(&self, night: Option<String>, ended_epoch_ms: i64) -> Option<DarkReminder> {
        let (main, aurora) = match (self.sky.usual(), self.aurora.usual()) {
            (Some(sky), Some(a)) if (sky.iso, sky.shutter_us) != (a.iso, a.shutter_us) => (sky, Some(a)),
            _ => (self.sky.all(&self.aurora).usual()?, None),
        };
        let (temp_c, source) = if self.sensor_count > 0 {
            (Some(round1(self.sensor_sum / self.sensor_count as f64)), TEMP_SENSOR)
        } else {
            ((self.temp_count > 0).then(|| round1(self.temp_sum / self.temp_count as f64)), TEMP_CPU)
        };
        Some(DarkReminder {
            night,
            ended_epoch_ms,
            frames: main.frames,
            iso: main.iso,
            shutter_us: main.shutter_us,
            aurora,
            for_aurora: false,
            iso_min: self.iso_min,
            iso_max: self.iso_max,
            shutter_min_us: self.shutter_min,
            shutter_max_us: self.shutter_max,
            temp_c,
            temp_source: temp_c.map(|_| source.to_string()),
        })
    }
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// Darks to take after a night, shown on the home screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DarkReminder {
    /// Night folder on the key (`sessions/<night>`).
    pub night: Option<String>,
    /// End of the night (Unix milliseconds).
    pub ended_epoch_ms: i64,
    /// Number of saved frames the settings come from.
    pub frames: u32,
    /// Usual ISO: the darks are taken at this value.
    pub iso: u32,
    /// Usual exposure time (µs, rounded to the millisecond).
    pub shutter_us: u64,
    /// Second series, at the settings of the aurora frames (None: same
    /// settings, or no aurora).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aurora: Option<DarkSettings>,
    /// This reminder is that second series: the first one is done.
    #[serde(default)]
    pub for_aurora: bool,
    pub iso_min: u32,
    pub iso_max: u32,
    pub shutter_min_us: u64,
    pub shutter_max_us: u64,
    /// Average temperature (°C): of the sensor when the camera reports it
    /// (`SensorTemperature`), else of the processor, which sits next to the
    /// camera. None when not available (PC, no thermal sensor).
    pub temp_c: Option<f64>,
    /// `"capteur"` or `"processeur"` (absent in reminders of version 1.15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temp_source: Option<String>,
}

impl DarkReminder {
    /// Merge with the reminder of the same night written before a resume
    /// (power cut then restart): averages weighted by the number of frames.
    /// The aurora series keeps the settings with the most frames.
    pub fn merge(self, previous: Option<DarkReminder>) -> Self {
        let Some(p) = previous.filter(|p| p.night.is_some() && p.night == self.night) else {
            return self;
        };
        let most = |a: Option<DarkSettings>, b: Option<DarkSettings>| a.into_iter().chain(b).max_by_key(|s| s.frames);
        if p.for_aurora {
            // The quiet sky of the first part already has its darks
            return Self { aurora: most(self.aurora, Some(p.settings())), ..self };
        }
        let aurora = most(p.aurora, self.aurora);
        let total = (p.frames + self.frames).max(1) as f64;
        let weighted = |a: f64, b: f64| (a * p.frames as f64 + b * self.frames as f64) / total;
        let shutter_ms = (weighted(p.shutter_us as f64, self.shutter_us as f64) / 1000.0).round().max(1.0) as u64;
        // Average only temperatures of the same origin; the sensor one wins
        let sensor = |r: &DarkReminder| r.temp_source.as_deref() == Some(TEMP_SENSOR);
        let (temp_c, temp_source) = match (p.temp_c, self.temp_c) {
            (Some(a), Some(b)) if p.temp_source == self.temp_source => (Some(round1(weighted(a, b))), self.temp_source.clone()),
            (Some(_), Some(_)) if sensor(&p) && !sensor(&self) => (p.temp_c, p.temp_source.clone()),
            (Some(_), Some(_)) => (self.temp_c, self.temp_source.clone()),
            (Some(_), None) => (p.temp_c, p.temp_source.clone()),
            _ => (self.temp_c, self.temp_source.clone()),
        };
        Self {
            night: self.night.clone(),
            ended_epoch_ms: self.ended_epoch_ms,
            frames: p.frames + self.frames,
            iso: weighted(p.iso as f64, self.iso as f64).round() as u32,
            shutter_us: shutter_ms * 1000,
            aurora,
            for_aurora: false,
            iso_min: p.iso_min.min(self.iso_min),
            iso_max: p.iso_max.max(self.iso_max),
            shutter_min_us: p.shutter_min_us.min(self.shutter_min_us),
            shutter_max_us: p.shutter_max_us.max(self.shutter_max_us),
            temp_c,
            temp_source,
        }
    }

    fn settings(&self) -> DarkSettings {
        DarkSettings { iso: self.iso, shutter_us: self.shutter_us, frames: self.frames }
    }

    /// A dark series at these settings answers the reminder.
    pub fn matches(&self, iso: u32, shutter_us: u64) -> bool {
        self.iso == iso && self.shutter_us == shutter_us
    }

    /// One line for `session.log` and the web log.
    pub fn summary(&self) -> String {
        let mut s = format!("Darks à faire : ISO {} / {:.1} s", self.iso, self.shutter_us as f64 / 1e6);
        if let Some(t) = self.temp_c {
            s.push_str(&format!(" / {:.0} °C", t));
            if let Some(src) = &self.temp_source {
                s.push_str(&format!(" ({})", src));
            }
        }
        s.push_str(&format!(" (d'après {} images)", self.frames));
        if let Some(a) = &self.aurora {
            s.push_str(&format!(", puis pour les aurores : ISO {} / {:.1} s (d'après {} images)", a.iso, a.shutter_us as f64 / 1e6, a.frames));
        }
        s
    }

    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        crate::core::config::write_atomic(path, &json, 0o600)
    }

    pub fn remove(path: &Path) {
        let _ = std::fs::remove_file(path);
    }

    /// A dark series succeeded: the reminder goes away if it asked for
    /// these settings, or moves on to the aurora series. Returns true when it
    /// asked for them.
    pub fn clear_if_matching(path: &Path, iso: u32, shutter_us: u64) -> bool {
        match Self::load(path) {
            Some(r) if r.matches(iso, shutter_us) => {
                let next = r.aurora.map(|a| Self {
                    iso: a.iso,
                    shutter_us: a.shutter_us,
                    frames: a.frames,
                    aurora: None,
                    for_aurora: true,
                    ..r
                });
                if next.is_none_or(|n| n.save(path).is_err()) {
                    Self::remove(path);
                }
                true
            }
            // The aurora series done first (framing page)
            Some(r) if r.aurora.is_some_and(|a| a.iso == iso && a.shutter_us == shutter_us) => Self { aurora: None, ..r }.save(path).is_ok(),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_frame_no_reminder() {
        assert!(NightStats::new().reminder(None, 0).is_none());
    }

    #[test]
    fn averages_of_the_night() {
        let mut s = NightStats::new();
        s.add(800, 4_000_000, Some(40.0));
        s.add(1600, 8_000_000, Some(45.0));
        s.add(1600, 6_000_400, None);
        let r = s.reminder(Some("2026-01-15_21-00".into()), 42).unwrap();
        assert_eq!(r.frames, 3);
        assert_eq!(r.iso, 1333);
        assert_eq!(r.shutter_us, 6_000_000, "rounded to the millisecond");
        assert_eq!((r.iso_min, r.iso_max), (800, 1600));
        assert_eq!((r.shutter_min_us, r.shutter_max_us), (4_000_000, 8_000_000));
        assert_eq!(r.temp_c, Some(42.5), "frames without temperature are ignored");
        assert_eq!(r.night.as_deref(), Some("2026-01-15_21-00"));
        assert_eq!(r.ended_epoch_ms, 42);
    }

    #[test]
    fn locked_exposure_gives_exact_settings_and_no_temperature_on_pc() {
        let mut s = NightStats::new();
        for _ in 0..100 {
            s.add(1600, 5_000_000, None);
        }
        let r = s.reminder(None, 0).unwrap();
        assert!(r.matches(1600, 5_000_000));
        assert_eq!(r.temp_c, None);
        assert_eq!(r.summary(), "Darks à faire : ISO 1600 / 5.0 s (d'après 100 images)");
    }

    #[test]
    fn sensor_temperature_wins_over_the_processor() {
        let mut s = NightStats::new();
        s.add_frame(800, 4_000_000, false, Some(30.0), Some(55.0));
        s.add_frame(800, 4_000_000, false, None, Some(57.0));
        s.add_frame(800, 4_000_000, false, Some(32.0), Some(56.0));
        let r = s.reminder(None, 0).unwrap();
        assert_eq!(r.temp_c, Some(31.0), "mean of the sensor values only");
        assert_eq!(r.temp_source.as_deref(), Some(TEMP_SENSOR));
        assert_eq!(r.summary(), "Darks à faire : ISO 800 / 4.0 s / 31 °C (capteur) (d'après 3 images)");
        // No sensor value at all: the processor is the fallback
        let mut s = NightStats::new();
        s.add_frame(800, 4_000_000, false, None, Some(50.0));
        let cpu = s.reminder(None, 0).unwrap();
        assert_eq!((cpu.temp_c, cpu.temp_source.as_deref()), (Some(50.0), Some(TEMP_CPU)));
        // Merge of a resumed night: sensor beats processor
        let night = Some("n".to_string());
        let mut a = NightStats::new();
        a.add_frame(800, 4_000_000, false, Some(20.0), Some(45.0));
        let mut b = NightStats::new();
        b.add_frame(800, 4_000_000, false, None, Some(47.0));
        let first = a.reminder(night.clone(), 1).unwrap();
        let merged = b.reminder(night, 2).unwrap().merge(Some(first));
        assert_eq!((merged.temp_c, merged.temp_source.as_deref()), (Some(20.0), Some(TEMP_SENSOR)));
        // A reminder written by 1.15.0 (no source) still loads
        let old: DarkReminder = serde_json::from_str(r#"{"night":null,"ended_epoch_ms":0,"frames":1,"iso":800,"shutter_us":1000,"iso_min":800,"iso_max":800,"shutter_min_us":1000,"shutter_max_us":1000,"temp_c":40.0}"#).unwrap();
        assert_eq!(old.temp_source, None);
    }

    /// Quiet sky at 9 s, aurora at 4 s: never 7 s, which matches no photo.
    fn sky_and_aurora() -> DarkReminder {
        let mut s = NightStats::new();
        for i in 0..100 {
            s.add_frame(2200, 9_000_000, false, None, None);
            if i % 2 == 0 {
                s.add_frame(2200, 4_000_000, true, None, None);
            }
        }
        for iso in 900..930 {
            s.add_frame(iso, 8_000_000, true, None, None); // the aurora fades in
        }
        s.reminder(Some("n".into()), 1).unwrap()
    }

    #[test]
    fn aurora_frames_get_their_own_darks() {
        let r = sky_and_aurora();
        assert_eq!((r.iso, r.shutter_us, r.frames), (2200, 9_000_000, 100));
        assert_eq!(r.aurora, Some(DarkSettings { iso: 2200, shutter_us: 4_000_000, frames: 80 }));
        assert_eq!(r.summary(), "Darks à faire : ISO 2200 / 9.0 s (d'après 100 images), puis pour les aurores : ISO 2200 / 4.0 s (d'après 80 images)");
        // Same settings (locked exposure), or auroras only: one series
        let mut s = NightStats::new();
        s.add_frame(800, 5_000_000, false, None, None);
        s.add_frame(800, 5_000_000, true, None, None);
        let r = s.reminder(None, 0).unwrap();
        assert_eq!((r.aurora, r.frames), (None, 2));
        let mut s = NightStats::new();
        s.add_frame(800, 4_000_000, true, None, None);
        let r = s.reminder(None, 0).unwrap();
        assert_eq!((r.aurora, r.shutter_us), (None, 4_000_000));
    }

    #[test]
    fn the_aurora_series_follows_the_first_one() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("dark_reminder.json");
        sky_and_aurora().save(&p).unwrap();
        assert!(DarkReminder::clear_if_matching(&p, 2200, 9_000_000));
        let next = DarkReminder::load(&p).unwrap();
        assert!(next.for_aurora && next.aurora.is_none());
        assert_eq!((next.iso, next.shutter_us, next.frames), (2200, 4_000_000, 80));
        // The night resumes meanwhile: the aurora series is not averaged away
        let mut s = NightStats::new();
        s.add_frame(2200, 9_000_000, false, None, None);
        let merged = s.reminder(Some("n".into()), 2).unwrap().merge(Some(next));
        assert_eq!((merged.shutter_us, merged.aurora.map(|a| a.shutter_us)), (9_000_000, Some(4_000_000)));
        assert!(DarkReminder::clear_if_matching(&p, 2200, 4_000_000));
        assert!(!p.exists());
        // The other order (framing page)
        sky_and_aurora().save(&p).unwrap();
        assert!(DarkReminder::clear_if_matching(&p, 2200, 4_000_000));
        assert_eq!(DarkReminder::load(&p).map(|r| (r.shutter_us, r.aurora)), Some((9_000_000, None)));
    }

    #[test]
    fn very_short_exposures_stay_valid() {
        let mut s = NightStats::new();
        s.add(100, 200, None);
        assert_eq!(s.reminder(None, 0).unwrap().shutter_us, 1000);
    }

    #[test]
    fn resumed_night_merges_with_the_first_part() {
        let mut a = NightStats::new();
        for _ in 0..3 {
            a.add(800, 4_000_000, Some(40.0));
        }
        let mut b = NightStats::new();
        b.add(1600, 8_000_000, Some(50.0));
        let night = Some("n".to_string());
        let first = a.reminder(night.clone(), 1).unwrap();
        let merged = b.reminder(night, 2).unwrap().merge(Some(first));
        assert_eq!(merged.frames, 4);
        assert_eq!(merged.iso, 1000);
        assert_eq!(merged.shutter_us, 5_000_000);
        assert_eq!(merged.temp_c, Some(42.5));
        assert_eq!((merged.iso_min, merged.iso_max), (800, 1600));
        assert_eq!(merged.ended_epoch_ms, 2);
    }

    #[test]
    fn another_night_replaces_the_old_reminder() {
        let mut s = NightStats::new();
        s.add(800, 4_000_000, None);
        let old = s.reminder(Some("old".into()), 1).unwrap();
        let new = s.reminder(Some("new".into()), 2).unwrap();
        assert_eq!(new.clone().merge(Some(old)), new);
    }

    #[test]
    fn persistence_and_clearing() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("dark_reminder.json");
        assert!(DarkReminder::load(&p).is_none());
        let mut s = NightStats::new();
        s.add(1600, 5_000_000, Some(38.2));
        let r = s.reminder(Some("n".into()), 7).unwrap();
        r.save(&p).unwrap();
        assert_eq!(DarkReminder::load(&p), Some(r));
        // Darks at other settings: the reminder stays
        assert!(!DarkReminder::clear_if_matching(&p, 800, 5_000_000));
        assert!(p.exists());
        // Darks at the night settings: it goes away
        assert!(DarkReminder::clear_if_matching(&p, 1600, 5_000_000));
        assert!(!p.exists());
        // A corrupt file is ignored
        std::fs::write(&p, b"{broken").unwrap();
        assert!(DarkReminder::load(&p).is_none());
    }
}
