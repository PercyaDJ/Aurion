//! Morning report ("Bilan de la nuit").
//!
//! Aurion works alone all night, without a screen: in the morning one line
//! must say whether everything went well, and if not, what happened. The
//! report is kept next to the config (SD card) and not on the key, so it can
//! still tell that the key was lost. It is also written every
//! [`SAVE_EVERY_SECS`] during the night: after a power cut the last one says
//! how far the night went, and a resumed night continues it.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Written this often during the night (a few writes, the SD card is spared).
pub const SAVE_EVERY_SECS: u64 = 1800;

/// Why the capture stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// Still running when this report was written: power cut.
    #[default]
    Running,
    /// Planned end.
    TimeUp,
    /// Stopped from outside (power watch, service stop): it can be resumed.
    Interrupted,
    KeyFull,
    /// Nothing could be written on the key any more.
    KeyLost,
    /// The board restarts because the camera no longer answers; the night
    /// then resumes.
    Restart,
    /// The sensor, and the lens with it, was getting too hot.
    TooHot,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NightReport {
    /// Night folder on the key (`sessions/<night>`).
    pub night: Option<String>,
    pub started_epoch_ms: i64,
    pub ended_epoch_ms: i64,
    pub stop: StopReason,
    /// Photos written on the key, and those with an aurora.
    pub photos: u64,
    pub auroras: u64,
    /// Watch frames (*Aurores seulement*), not saved.
    pub watched: u64,
    /// Photos taken but not written on the key.
    pub save_failures: u64,
    pub camera_failures: u64,
    /// The key was lost, then found again.
    pub remounts: u32,
    /// Restarts after a power cut.
    pub resumes: u32,
    /// Sums over the photos of the capture phase: whole capture (camera
    /// start, exposure, read-out) and exposure alone. The difference is the
    /// time lost at each photo, the figure that decides whether a permanent
    /// camera process is worth it (docs/PROTOCOLE_ENERGIE.md).
    pub timed_photos: u64,
    /// The key filled up: RAW for the auroras only from then on.
    pub raw_for_auroras_epoch_ms: Option<i64>,
    /// Then even the auroras in JPEG, to last until the morning.
    pub jpeg_only_epoch_ms: Option<i64>,
    pub capture_ms_sum: u64,
    pub exposure_ms_sum: u64,
    /// Hottest the sensor has been (cameras that tell it).
    pub sensor_max_c: Option<f64>,
    /// Exposures lost on the USB link of the camera, then taken again.
    pub retaken: u64,
    /// The photos were spaced out for a while, against the heat.
    pub heat_slowed: bool,
}

/// Above this the person is told in the morning: the noise of the sensor
/// climbs with its heat, and the ASI294MC has no cooler.
pub const SENSOR_HOT_C: f64 = 40.0;

/// Room taken per hour by the last night. Kept on the SD card: with two keys
/// used in turn, the one plugged in tonight has not seen it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NightPace {
    pub bytes_per_hour: f64,
    /// Another format takes another room.
    pub format: crate::core::models::OutputFormat,
}

impl NightPace {
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::core::config::write_atomic(path, &serde_json::to_vec(self).map_err(std::io::Error::other)?, 0o600)
    }

    /// Pace of the last night in this format.
    pub fn load(path: &Path, format: crate::core::models::OutputFormat) -> Option<f64> {
        let p: Self = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        (p.format == format && p.bytes_per_hour > 0.0).then_some(p.bytes_per_hour)
    }
}

/// What the home screen shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReportView {
    pub night: Option<String>,
    /// `"ok"` or `"warn"`.
    pub level: &'static str,
    pub title: String,
    pub summary: String,
    /// What went wrong, in plain words (empty: nothing).
    pub problems: Vec<String>,
    pub timing: Option<String>,
}

fn plural(n: u64) -> &'static str {
    if n > 1 { "s" } else { "" }
}

impl NightReport {
    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        crate::core::config::write_atomic(path, &json, 0o600)
    }

    /// One photo for the key.
    pub fn count_photo(&mut self, saved: bool, aurora: bool) {
        if saved {
            self.photos += 1;
            self.auroras += aurora as u64;
        } else {
            self.save_failures += 1;
        }
    }

    /// One capture of the RUN phase.
    pub fn add_timing(&mut self, capture_ms: u64, exposure_us: u64) {
        self.timed_photos += 1;
        self.capture_ms_sum += capture_ms;
        self.exposure_ms_sum += exposure_us / 1000;
    }

    /// Average (capture, exposure) in ms.
    pub fn average_ms(&self) -> Option<(u64, u64)> {
        (self.timed_photos > 0).then(|| (self.capture_ms_sum / self.timed_photos, self.exposure_ms_sum / self.timed_photos))
    }

    pub fn problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        match self.stop {
            StopReason::Running => p.push("Coupure de courant : Aurion s'est arrêté avant la fin de la nuit (batterie vide ou câble débranché).".into()),
            StopReason::Interrupted => p.push("La nuit a été arrêtée avant la fin (alimentation trop faible ou arrêt demandé).".into()),
            StopReason::KeyFull => p.push("La clé USB est pleine : la nuit s'est arrêtée plus tôt. Videz-la avant la prochaine.".into()),
            StopReason::KeyLost => p.push("Plus aucune photo ne pouvait être écrite sur la clé USB : Aurion s'est arrêté pour économiser la batterie. Vérifiez la clé et son branchement.".into()),
            StopReason::Restart => p.push("La caméra ne répondait plus : Aurion a redémarré, et la nuit n'a pas repris.".into()),
            StopReason::TooHot => p.push("La caméra chauffait trop : Aurion s'est arrêté pour protéger l'objectif. Laissez-la refroidir et aérez le boîtier avant de la rallumer.".into()),
            StopReason::TimeUp => {}
        }
        if let Some(at) = self.raw_for_auroras_epoch_ms.and_then(|ms| crate::core::time::Timestamp::from_millisecond(ms).ok()) {
            let at = at.to_zoned_datetime(crate::core::time::local_tz()).strftime("%H:%M");
            p.push(format!("Clé bientôt pleine : à partir de {}, seules les aurores ont été gardées en RAW, le reste en JPEG. Videz-la avant la prochaine nuit.", at));
        }
        if let Some(at) = self.jpeg_only_epoch_ms.and_then(|ms| crate::core::time::Timestamp::from_millisecond(ms).ok()) {
            let at = at.to_zoned_datetime(crate::core::time::local_tz()).strftime("%H:%M");
            p.push(format!("Clé presque pleine : à partir de {}, toutes les photos ont été gardées en JPEG, aurores comprises.", at));
        }
        if let Some(t) = self.sensor_max_c.filter(|t| *t > SENSOR_HOT_C) {
            p.push(format!("Capteur monté à {:.0} °C : photos plus bruitées. Laissez le boîtier respirer.", t));
        }
        if self.heat_slowed {
            p.push("La caméra chauffait : les photos ont été espacées d'une minute le temps qu'elle refroidisse.".into());
        }
        if self.resumes > 0 {
            p.push(format!("{} coupure{} de courant, la nuit a repris seule.", self.resumes, plural(self.resumes as u64)));
        }
        if self.remounts > 0 {
            p.push(format!("Clé USB perdue puis retrouvée {} fois : vérifiez son branchement.", self.remounts));
        }
        if self.save_failures > 0 {
            p.push(format!("{} photo{} prise{} mais non enregistrée{}.", self.save_failures,
                plural(self.save_failures), plural(self.save_failures), plural(self.save_failures)));
        }
        // A few per night are normal: about one in 200 measured on an ASI294MC
        if self.retaken >= 5 && self.retaken * 50 > self.photos + self.watched {
            p.push(format!("{} poses perdues puis refaites : le câble USB de la caméra fait un mauvais contact.", self.retaken));
        }
        if self.camera_failures > 0 {
            p.push(format!("{} prise{} de vue ratée{} : vérifiez la nappe de la caméra si cela se répète.", self.camera_failures,
                plural(self.camera_failures), plural(self.camera_failures)));
        }
        p
    }

    pub fn view(&self) -> ReportView {
        let problems = self.problems();
        let title = match self.stop {
            StopReason::Running | StopReason::Interrupted | StopReason::Restart => "Nuit interrompue",
            StopReason::KeyFull | StopReason::KeyLost | StopReason::TooHot => "Nuit écourtée",
            StopReason::TimeUp if problems.is_empty() => "La nuit s'est bien passée",
            StopReason::TimeUp => "Nuit terminée",
        };
        let summary = if self.photos == 0 && self.watched > 0 {
            format!("Aucune aurore confirmée : {} photo{} de surveillance, rien à enregistrer.", self.watched, plural(self.watched))
        } else {
            format!("{} photo{} enregistrée{}, dont {} avec aurore.", self.photos, plural(self.photos), plural(self.photos), self.auroras)
        };
        let timing = self.average_ms().map(|(capture, exposure)| {
            let secs = |ms: u64| crate::core::orchestrator::secs_fr(ms * 1000);
            format!("Temps moyen par photo : {} s, dont {} s de pose.", secs(capture), secs(exposure))
        });
        ReportView {
            night: self.night.clone(),
            level: if problems.is_empty() { "ok" } else { "warn" },
            title: title.into(),
            summary,
            problems,
            timing,
        }
    }

    /// Plain text (session.log, diagnostics report).
    pub fn text(&self) -> String {
        let v = self.view();
        let mut lines = vec![format!("{}. {}", v.title, v.summary)];
        lines.extend(v.problems);
        lines.extend(v.timing);
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quiet_night_is_one_sentence() {
        let mut r = NightReport { stop: StopReason::TimeUp, photos: 412, auroras: 37, ..Default::default() };
        r.add_timing(14_200, 10_000_000);
        r.add_timing(14_000, 10_000_000);
        let v = r.view();
        assert_eq!((v.level, v.title.as_str()), ("ok", "La nuit s'est bien passée"));
        assert_eq!(v.summary, "412 photos enregistrées, dont 37 avec aurore.");
        assert!(v.problems.is_empty());
        assert_eq!(v.timing.unwrap(), "Temps moyen par photo : 14,1 s, dont 10 s de pose.");
    }

    #[test]
    fn every_problem_is_told() {
        let r = NightReport {
            stop: StopReason::KeyLost, photos: 1, save_failures: 3, camera_failures: 1, remounts: 2, resumes: 1,
            ..Default::default()
        };
        let v = r.view();
        assert_eq!(v.level, "warn");
        assert_eq!(v.problems.len(), 5, "{:?}", v.problems);
        assert!(v.summary.starts_with("1 photo enregistrée,"));
        // Written while running, never closed: power cut
        assert_eq!(NightReport::default().view().title, "Nuit interrompue");
    }

    #[test]
    fn a_night_stopped_by_the_heat_says_so() {
        let v = NightReport { stop: StopReason::TooHot, photos: 40, sensor_max_c: Some(61.0), heat_slowed: true, ..Default::default() }.view();
        assert_eq!((v.level, v.title.as_str(), v.problems.len()), ("warn", "Nuit écourtée", 3));
        assert!(v.problems[0].contains("protéger l'objectif"));
    }

    #[test]
    fn a_bad_usb_cable_is_told_but_not_a_lost_photo_now_and_then() {
        let night = |retaken| NightReport { stop: StopReason::TimeUp, photos: 1000, retaken, ..Default::default() }.view();
        assert_eq!(night(8).level, "ok");
        assert!(night(40).problems[0].contains("câble USB"));
    }

    #[test]
    fn a_watch_without_aurora_is_not_a_failure() {
        let r = NightReport { stop: StopReason::TimeUp, watched: 480, ..Default::default() };
        assert_eq!(r.view().level, "ok");
        assert!(r.view().summary.starts_with("Aucune aurore confirmée"));
    }

    #[test]
    fn file_round_trip_and_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("night_report.json");
        let r = NightReport { night: Some("2026-01-15_21-00".into()), stop: StopReason::KeyFull, photos: 9, ..Default::default() };
        r.save(&p).unwrap();
        assert_eq!(NightReport::load(&p), Some(r));
        std::fs::write(&p, br#"{"photos":3,"futur":1}"#).unwrap();
        assert_eq!(NightReport::load(&p).unwrap().photos, 3);
    }
}
