//! One long exposure of the landscape per night.
//!
//! The camera does not move: a single photo with a bright, clean foreground
//! is enough to be assembled later with the skies of the whole night. It is
//! taken once, without aurora, in the dark; if the aurora never stops, before
//! the end of the night anyway.

use crate::core::models::ExposureSettings;

/// The sky has settled, and the person has gone away with their lamp.
pub const FROM_START_SECS: u64 = 20 * 60;
/// No aurora for this long: a good moment to look away for a minute.
pub const QUIET_SECS: i64 = 600;
/// Whatever the sky does, taken when only this is left of the night.
pub const LAST_CALL_HOURS: f64 = 0.75;
pub const RETRY_SECS: u64 = 600;
pub const MAX_TRIES: u32 = 4;

/// The landscape becomes this bright (linear, 1 = white)…
const TARGET_MEDIAN: f64 = 0.12;
/// …unless its brightest part (snow under the Moon) would burn.
const TARGET_BRIGHT: f64 = 0.6;
/// At most four stops above the photos of the sky: beyond, only noise.
const MAX_BOOST: f64 = 16.0;

/// What decides of the moment.
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    pub since_start_secs: u64,
    /// `None`: no aurora yet.
    pub since_aurora_secs: Option<i64>,
    pub hours_left: f64,
    /// The Sun has not set for long, the dark is coming (place set).
    pub dusk: bool,
    /// The night is over, the light comes back (place set).
    pub dawn: bool,
    pub daylight: bool,
}

pub fn is_the_moment(m: &Moment) -> bool {
    if m.daylight {
        return false;
    }
    let last_call = m.hours_left <= LAST_CALL_HOURS || m.dawn;
    let quiet = m.since_aurora_secs.is_none_or(|s| s >= QUIET_SECS);
    m.since_start_secs >= FROM_START_SECS && (last_call || (quiet && !m.dusk))
}

fn linear(v: u8) -> f64 {
    crate::core::exposure::srgb_to_linear(v as f64)
}

/// Median and brightest part (99 %) of the landscape: what is below the sky
/// zone of the detection, a quarter of the picture at least. Linear.
pub fn landscape_light(rgb: &[u8], w: u32, h: u32, sky_percent: u32) -> Option<(f64, f64)> {
    let top = (h * sky_percent.min(75) / 100) as usize * w as usize * 3;
    let ground = rgb.get(top..).filter(|g| g.len() >= 3)?;
    let hist = crate::core::exposure::compute_histogram(ground);
    let total: u32 = hist.iter().sum();
    let at = |q: f64| {
        let mut n = 0;
        hist.iter().position(|&c| { n += c; n as f64 >= total as f64 * q }).unwrap_or(255) as u8
    };
    Some((linear(at(0.5)), linear(at(0.99))))
}

/// Exposure of the landscape, from the last photo of the sky: as long as
/// asked, at the lowest gain that gives enough light.
pub fn exposure(last: &ExposureSettings, light: (f64, f64), secs: u32, iso_min: u32, iso_max: u32) -> ExposureSettings {
    let (median, bright) = (light.0.max(1e-4), light.1.max(1e-4));
    let boost = (TARGET_MEDIAN / median).min(TARGET_BRIGHT / bright).clamp(0.25, MAX_BOOST);
    let wanted = last.iso as f64 * last.shutter_us as f64 * boost;
    let longest = secs as f64 * 1e6;
    let iso = (wanted / longest).clamp(iso_min as f64, iso_max.max(iso_min) as f64);
    // Bright night: a shorter exposure rather than a burnt one
    ExposureSettings::new(iso.round() as u32, (wanted / iso).clamp(1e5, longest) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CALM: Moment = Moment { since_start_secs: 3600, since_aurora_secs: None, hours_left: 6.0, dusk: false, dawn: false, daylight: false };

    #[test]
    fn waits_for_a_quiet_dark_moment_but_not_for_ever() {
        assert!(is_the_moment(&CALM));
        assert!(!is_the_moment(&Moment { since_start_secs: 60, ..CALM }));
        assert!(!is_the_moment(&Moment { since_aurora_secs: Some(120), ..CALM }));
        assert!(is_the_moment(&Moment { since_aurora_secs: Some(900), ..CALM }));
        assert!(!is_the_moment(&Moment { dusk: true, ..CALM }), "dusk: wait for the dark");
        let all_night = Moment { since_aurora_secs: Some(5), ..CALM };
        assert!(is_the_moment(&Moment { hours_left: 0.7, ..all_night }), "before the end");
        assert!(is_the_moment(&Moment { dawn: true, ..all_night }), "at dawn");
        assert!(!is_the_moment(&Moment { daylight: true, hours_left: 0.5, ..CALM }));
    }

    #[test]
    fn dark_forest_gets_more_light_and_moonlit_snow_does_not_burn() {
        let sky = ExposureSettings::new(1600, 8_000_000);
        let dark = exposure(&sky, (0.005, 0.02), 60, 100, 2200);
        assert_eq!(dark.shutter_us, 60_000_000);
        assert!((2200..=3413).contains(&dark.iso), "{:?}", dark);
        let snow = exposure(&sky, (0.25, 0.5), 60, 100, 2200);
        let boost = snow.iso as f64 * snow.shutter_us as f64 / (1600.0 * 8e6);
        assert!(0.5 * boost <= 0.61 && snow.iso < 200, "{:?}", snow);
        // Lowest gain already too bright: shorter
        let bright = exposure(&ExposureSettings::new(100, 8_000_000), (0.12, 0.5), 60, 100, 2200);
        assert!(bright.iso == 100 && bright.shutter_us < 10_000_000, "{:?}", bright);
    }

    #[test]
    fn only_the_landscape_is_measured() {
        // Bright sky above a dark ground
        let rgb: Vec<u8> = (0..100 * 100).flat_map(|i| if i / 100 < 65 { [200u8; 3] } else { [20; 3] }).collect();
        let (median, bright) = landscape_light(&rgb, 100, 100, 65).unwrap();
        assert!(median < 0.01 && bright < 0.01);
        assert!(landscape_light(&rgb, 100, 100, 100).is_some(), "sky zone on the whole picture");
    }
}
