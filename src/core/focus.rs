//! Focus aid (pure functions, no I/O): sharpness of the stars on a small
//! crop of the centre of the sensor, taken again and again while the user
//! turns the focus ring (page *Cadrage*, mode « Mise au point »).
//!
//! The measure is the **half-flux radius** (HFR) of each star: the radius
//! of the circle, centred on the star, that holds half of its light above
//! the background. It falls as the focus improves and does not depend on
//! the brightness of the star; the median over the stars of the crop is
//! shown. For a gaussian star, HFR = FWHM / 2 exactly (the half-light
//! radius of a 2D gaussian is σ·√(2 ln 2)).
//!
//! Stars are found with `core::stars` (same thresholds), with a larger
//! largest group ([`FOCUS_MAX_AREA`]) so that blurred stars are still
//! measured. The HFR itself is measured at full resolution on the crop,
//! after removal of the local background (median of a ring around the star).
//!
//! What a good focus gives with the 2.7 mm lens (HFR in pixels) is not known
//! yet: to be measured on the hardware. The page therefore compares each
//! shot with the best one so far instead of using a fixed target.

use crate::core::denoise::to_linear_lut;
use crate::core::stars::detect_stars_up_to;

/// Region of the sensor captured in focus mode (`rpicam-still --roi x,y,w,h`,
/// fractions of the sensor): the central 20 % × 20 %.
pub const FOCUS_ROI: &str = "0.4,0.4,0.2,0.2";
/// Output size of the focus shot of the HQ Camera: 0.2 × 4056 by 0.2 × 3040 sensor pixels,
/// so about one output pixel per sensor pixel (no ISP rescale).
pub const FOCUS_WIDTH: u32 = 812;
pub const FOCUS_HEIGHT: u32 = 608;
/// Exposure of a focus shot: short, at high gain (stars visible, a shot
/// every few seconds).
pub const FOCUS_SHUTTER_US: u64 = 2_000_000;
pub const FOCUS_GAIN: f64 = 16.0;
/// Largest star kept, in binned pixels (a 20×20 spot): blurred stars count.
pub const FOCUS_MAX_AREA: usize = 400;
/// Radius of the HFR window and outer radius of the background ring, in
/// full-resolution pixels.
const WINDOW: i64 = 24;
const RING_OUT: i64 = 30;
/// Faintest star measured, as a fraction of the light of the brightest.
pub const MIN_FLUX_RATIO: f32 = 0.1;

/// Result of one focus shot.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct FocusMeasure {
    /// Stars whose HFR could be measured.
    pub stars: usize,
    /// Median HFR, in pixels of the crop (`None`: no star).
    pub hfr: Option<f64>,
}

/// Half-flux radius of the star at `(cx, cy)` on a linear luminance image,
/// or `None` when the window leaves the image or holds no light.
pub fn half_flux_radius(lum: &[f32], width: usize, height: usize, cx: f64, cy: f64) -> Option<f64> {
    let (x0, y0) = (cx.round() as i64, cy.round() as i64);
    if x0 - RING_OUT < 0 || y0 - RING_OUT < 0 || x0 + RING_OUT >= width as i64 || y0 + RING_OUT >= height as i64 {
        return None;
    }
    // Background: median of the ring WINDOW..RING_OUT
    let mut ring = Vec::new();
    let mut inside = Vec::new();
    for y in y0 - RING_OUT..=y0 + RING_OUT {
        for x in x0 - RING_OUT..=x0 + RING_OUT {
            // Pixel centres at integer + 0.5 (same convention as core::stars)
            let d = ((x as f64 + 0.5 - cx).powi(2) + (y as f64 + 0.5 - cy).powi(2)).sqrt();
            let v = lum[y as usize * width + x as usize];
            if d >= WINDOW as f64 && d <= RING_OUT as f64 {
                ring.push(v);
            } else if d < WINDOW as f64 {
                inside.push((d, v));
            }
        }
    }
    let mid = ring.len() / 2;
    let bg = *ring.select_nth_unstable_by(mid, |a, b| a.total_cmp(b)).1;
    // Signed values: the noise of the window cancels out instead of
    // pushing the radius outwards
    let total: f64 = inside.iter().map(|(_, v)| (*v - bg) as f64).sum();
    if total <= 0.0 {
        return None;
    }
    inside.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut acc = 0.0;
    let mut prev_d = 0.0;
    for (d, v) in inside {
        let f = (v - bg) as f64;
        if acc + f >= total / 2.0 && f > 0.0 {
            // Linear interpolation between the previous radius and this one
            let t = (total / 2.0 - acc) / f;
            return Some(prev_d + (d - prev_d) * t);
        }
        acc += f;
        prev_d = d;
    }
    None
}

/// Linear luminance (mean of R, G, B after the sRGB transfer function).
fn linear_luminance(rgb: &[u8], width: usize, height: usize) -> Vec<f32> {
    let lut = to_linear_lut();
    rgb.as_chunks::<3>()
        .0
        .iter()
        .take(width * height)
        .map(|p| (lut[p[0] as usize] + lut[p[1] as usize] + lut[p[2] as usize]) / 3.0)
        .collect()
}

/// Sharpness of the stars of a focus shot (the whole frame is sky).
pub fn measure(rgb: &[u8], width: u32, height: u32) -> FocusMeasure {
    let (w, h) = (width as usize, height as usize);
    if rgb.len() < w * h * 3 {
        return FocusMeasure { stars: 0, hfr: None };
    }
    let field = detect_stars_up_to(rgb, width, height, 100, FOCUS_MAX_AREA);
    let lum = linear_luminance(rgb, w, h);
    // JPEG blocks of a dark, noisy sky pass the detection threshold as faint
    // "stars" with a wide HFR: only stars of at least MIN_FLUX_RATIO of the
    // brightest one are measured (stars are sorted brightest first)
    let brightest = field.stars.first().map(|s| s.flux).unwrap_or(0.0);
    let mut hfrs: Vec<f64> = field
        .stars
        .iter()
        .filter(|s| s.flux >= MIN_FLUX_RATIO * brightest)
        .filter_map(|s| half_flux_radius(&lum, w, h, s.x, s.y))
        .collect();
    if hfrs.is_empty() {
        return FocusMeasure { stars: 0, hfr: None };
    }
    hfrs.sort_by(f64::total_cmp);
    let n = hfrs.len();
    let median = if n % 2 == 1 { hfrs[n / 2] } else { (hfrs[n / 2 - 1] + hfrs[n / 2]) / 2.0 };
    FocusMeasure { stars: n, hfr: Some((median * 100.0).round() / 100.0) }
}

/// Arguments of `rpicam-still` for one focus shot. Options checked in the
/// source of rpicam-apps 1.15.0 (`core/options.cpp`: `--roi` "Set region of
/// interest (digital zoom)", fractions `x,y,w,h` applied to the sensor area
/// as the `ScalerCrop` control in `core/rpicam_app.cpp`; `--width`,
/// `--height`; `--mode W:H:bit-depth:packing`). Behaviour of the crop on
/// the HQ Camera to be validated on the hardware.
///
/// The sensor mode is forced: without it, rpicam-still chooses it from the
/// output size (`RPiCamApp::ConfigureStill`, `Mode::update`) and a small
/// output would select a binned mode, i.e. half the resolution.
pub fn rpicam_args(sensor: &crate::camera::Sensor, output: &str, awb: &str, shutter_us: u64, gain: f64) -> Vec<String> {
    let w = sensor.focus.0.to_string();
    let h = sensor.focus.1.to_string();
    [
        "--nopreview", "-o", output, "-t", "100",
        "--shutter", &shutter_us.to_string(), "--gain", &format!("{:.1}", gain), "--awb", awb,
        "--mode", &sensor.full_mode(), "--roi", FOCUS_ROI, "--width", &w, "--height", &h,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// Synthetic focus shot (PC builds and `aurion bench`): stars of the given
/// FWHM (full-resolution pixels) on the crop size.
pub fn synthetic_shot(fwhm: f64, seed: u64) -> Vec<u8> {
    use crate::core::stars::{random_stars, render_stars};
    let stars = random_stars(FOCUS_WIDTH, FOCUS_HEIGHT, 30, seed);
    render_stars(FOCUS_WIDTH, FOCUS_HEIGHT, &stars, fwhm, 1.5, FOCUS_HEIGHT, seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hfr_of_a_gaussian_star_is_half_its_fwhm() {
        for fwhm in [3.0, 5.0, 8.0] {
            let rgb = crate::core::stars::render_stars(200, 200, &[(100.3, 99.6, 150.0)], fwhm, 0.0, 200, 1);
            let lum = linear_luminance(&rgb, 200, 200);
            let hfr = half_flux_radius(&lum, 200, 200, 100.3, 99.6).unwrap();
            // Quantisation of the 8-bit image only
            assert!((hfr - fwhm / 2.0).abs() < 0.15 * fwhm / 2.0, "fwhm {} → hfr {:.2}", fwhm, hfr);
        }
    }

    #[test]
    fn hfr_needs_room_and_light() {
        let lum = vec![0.01f32; 100 * 100];
        assert_eq!(half_flux_radius(&lum, 100, 100, 50.0, 50.0), None, "no star");
        assert_eq!(half_flux_radius(&lum, 100, 100, 5.0, 50.0), None, "too close to the edge");
    }

    #[test]
    fn sharper_stars_give_a_smaller_median() {
        let sharp = measure(&synthetic_shot(3.0, 4), FOCUS_WIDTH, FOCUS_HEIGHT);
        let blurred = measure(&synthetic_shot(9.0, 4), FOCUS_WIDTH, FOCUS_HEIGHT);
        assert!(sharp.stars >= 5, "{:?}", sharp);
        assert!(blurred.stars >= 5, "blurred stars still measured: {:?}", blurred);
        let (s, b) = (sharp.hfr.unwrap(), blurred.hfr.unwrap());
        assert!((s - 1.5).abs() < 0.2, "sharp {:.2}", s);
        assert!((b - 4.5).abs() < 0.5, "blurred {:.2}", b);
    }

    #[test]
    fn jpeg_blocks_of_the_sky_are_not_measured() {
        // The camera sends a JPEG: its blocks must not count as wide stars
        let rgb = synthetic_shot(4.0, 3);
        let j = crate::core::orchestrator::encode_jpeg(&rgb, FOCUS_WIDTH, FOCUS_HEIGHT).unwrap();
        let img = image::load_from_memory(&j).unwrap().to_rgb8();
        let m = measure(img.as_raw(), FOCUS_WIDTH, FOCUS_HEIGHT);
        assert!((m.hfr.unwrap() - 2.0).abs() < 0.2, "{:?}", m);
    }

    #[test]
    fn empty_or_short_frames() {
        let flat = crate::core::stars::render_stars(FOCUS_WIDTH, FOCUS_HEIGHT, &[], 3.0, 1.5, FOCUS_HEIGHT, 2);
        assert_eq!(measure(&flat, FOCUS_WIDTH, FOCUS_HEIGHT), FocusMeasure { stars: 0, hfr: None });
        assert_eq!(measure(&[0; 10], FOCUS_WIDTH, FOCUS_HEIGHT).hfr, None);
    }

    #[test]
    fn command_line_of_a_focus_shot() {
        let args = |model| rpicam_args(crate::camera::known_sensor(model).unwrap(), "/tmp/f.jpg", "daylight", 2_000_000, 16.0).join(" ");
        assert!(args("imx283").ends_with("--mode 5472:3648:12:P --roi 0.4,0.4,0.2,0.2 --width 1094 --height 730"));
        let a = args("imx477");
        assert_eq!(a, "--nopreview -o /tmp/f.jpg -t 100 --shutter 2000000 --gain 16.0 --awb daylight \
                       --mode 4056:3040:12:P --roi 0.4,0.4,0.2,0.2 --width 812 --height 608");
    }
}
