//! Aurora priority and detection together, on a sky whose brightness follows
//! the exposure (the simulated camera of the night tests ignores it). A
//! short exposure at the gain maximum darkens the frame: the detection must
//! not lose the aurora that asked for it.

use aurion::core::config::AppConfig;
use aurion::core::detection::AuroraDetector;
use aurion::core::exposure::{brighten, compute_histogram, ExposureController, AURORA_CEILING_WEAK_US, MAX_ANALOGUE_ISO};
use aurion::core::models::{ExposureSettings, Phase};

const W: u32 = 160;
const H: u32 = 120;

fn to_linear(v: f64) -> f64 {
    let c = v / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(l: f64) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let c = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
    (c * 255.0).round() as u8
}

/// Noise of a frame, in linear light: grain of a reduced image (about 100
/// sensor pixels averaged), and four times worse. Assumed values: no real
/// frame of the camera is available yet.
const FINE: f64 = 0.0005;
const COARSE: f64 = 0.002;

/// Deterministic noise, about -1..1.
struct Noise(u64);
impl Noise {
    fn next(&mut self) -> f64 {
        let mut sum = 0.0;
        for _ in 0..3 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            sum += (self.0 >> 33) as f64 / (1u64 << 31) as f64 * 2.0 - 1.0;
        }
        sum / 3.0
    }
}

/// Sky at brightness `sky` (0..255) for 30 s at the start gain, with a green
/// band `aurora` times brighter than the sky.
fn sky_frame(sky: f64, aurora: f64, light: f64, grain: f64, noise: &mut Noise) -> Vec<u8> {
    let base = to_linear(sky) * light;
    let mut px = Vec::with_capacity((W * H * 3) as usize);
    for y in 0..H {
        for x in 0..W {
            let k = if (15..45).contains(&y) && (10..150).contains(&x) { aurora } else { 0.0 };
            for c in [0.0, 1.0, 0.3] {
                px.push(to_srgb(base * (1.0 + k * c) + noise.next() * grain));
            }
        }
    }
    px
}

/// One line per frame: detected, exposure (µs). Aurora on frames 5 to 44.
fn night(iso: u32, sky: f64, aurora: f64, grain: f64) -> Vec<(bool, u64)> {
    let cfg = AppConfig::default();
    let mut detector = AuroraDetector::from_config(&cfg.detection);
    let mut ctrl = ExposureController::from_config(&cfg.exposure).with_aurora_priority(None);
    ctrl.set(ExposureSettings::new(iso, 30_000_000));
    let start = iso as f64 * 30e6;
    let mut noise = Noise(42);
    let roi = (W * (H * cfg.detection.roi_top_percent / 100) * 3) as usize;
    (0..120)
        .map(|n| {
            let e = ctrl.current();
            let light = e.iso as f64 * e.shutter_us as f64 / start;
            let k = if (5..45).contains(&n) { aurora } else { 0.0 };
            let img = sky_frame(sky, k, light, grain, &mut noise);
            let hist = compute_histogram(&img[..roi]);
            let gain = ctrl.detection_gain(&hist);
            let det = detector.analyze(&brighten(&img, gain), W, H);
            ctrl.update(&hist, Phase::Run);
            ctrl.aurora_step(det.detected.then_some(det.confidence));
            (det.detected, e.shutter_us)
        })
        .collect()
}

#[test]
fn the_aurora_stays_detected_and_sharp_then_the_long_exposure_comes_back() {
    for (iso, sky, aurora) in [
        (800, 35.0, 2.0),
        (800, 55.0, 1.2),
        (MAX_ANALOGUE_ISO, 35.0, 2.5),
        (MAX_ANALOGUE_ISO, 35.0, 4.0),
        (MAX_ANALOGUE_ISO, 55.0, 1.2),
        (MAX_ANALOGUE_ISO, 55.0, 4.0),
    ] {
        let case = format!("ISO {iso}, sky {sky}, aurora {aurora}");
        let n = night(iso, sky, aurora, FINE);
        assert!(n[..5].iter().all(|f| !f.0), "{case}: nothing before the aurora");
        assert!(n[5].0, "{case}: detected on its first frame");
        let lost = n[6..45].iter().filter(|f| !f.0).count();
        assert_eq!(lost, 0, "{case}: frames without detection {:?}", &n[5..45]);
        assert!(n[6..45].iter().all(|f| f.1 <= AURORA_CEILING_WEAK_US), "{case}: {:?}", &n[5..45]);
        assert!(n[50..].iter().all(|f| !f.0), "{case}: still detected after its end {:?}", &n[45..]);
        assert_eq!(n[119].1, 30_000_000, "{case}: long exposure back");
    }
}

#[test]
fn a_sky_without_aurora_keeps_the_long_exposure() {
    for (iso, sky) in [(800, 35.0), (MAX_ANALOGUE_ISO, 25.0), (MAX_ANALOGUE_ISO, 55.0)] {
        assert!(night(iso, sky, 0.0, COARSE).iter().all(|f| *f == (false, 30_000_000)), "ISO {iso}, sky {sky}");
    }
}

#[test]
fn a_noisy_aurora_lost_on_some_frames_keeps_the_short_exposure() {
    let n = night(MAX_ANALOGUE_ISO, 35.0, 2.5, COARSE);
    assert!(n[6..45].iter().all(|f| f.1 <= AURORA_CEILING_WEAK_US), "{:?}", &n[5..45]);
    assert!(n[50..].iter().all(|f| !f.0), "{:?}", &n[45..]);
    assert_eq!(n[119].1, 30_000_000);
}
