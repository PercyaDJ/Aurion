//! Lens of the camera and longest exposure before the stars trail.
//!
//! The longest exposure follows the **NPF rule** of Frédéric Michaud
//! (Société Astronomique du Havre), in its simplified form as quoted by
//! photographylife.com (« 500 Rule vs NPF Rule ») and astropics.com:
//!
//! t = (35 × N + 30 × p) / f
//!
//! with N the f-number, p the pixel pitch in µm and f the real focal length
//! in mm (no crop factor), for stars on the celestial equator (the fastest;
//! closer to the pole they trail less). It replaces the « rule of 500 »
//! (500 / (f × crop factor)), which ignores the pixel size. Michaud's
//! original paper was not read: only this simplified form is used.
//!
//! With the 1.55 µm pixels of the IMX477, the NPF rule allows a longer
//! exposure than the rule of 500 for short lenses (2.7 mm f/2.5: 49.6 s
//! instead of 33 s): both accept a trail of a few pixels. Real trails with
//! the 2.7 mm fisheye to be checked on a real night.

/// Pixel pitch of the Sony IMX477 (Raspberry Pi HQ Camera), in µm.
pub const HQ_CAMERA_PIXEL_UM: f64 = 1.55;

/// f-number assumed when the lens is not given: the M12 2.7 mm f/2.5 of the
/// tested set-up (docs/GUIDE_PHOTO.md).
pub const DEFAULT_APERTURE: f64 = 2.5;

/// Focal lengths offered in the settings, in mm.
pub const LENS_FOCALS_MM: [f64; 9] = [2.1, 2.5, 2.7, 3.2, 4.0, 6.0, 7.5, 8.0, 12.0];

/// f-numbers offered in the settings.
pub const LENS_APERTURES: [f64; 9] = [1.0, 1.2, 1.4, 1.6, 1.8, 2.0, 2.5, 2.8, 4.0];

/// Longest exposure (seconds) before the stars trail, NPF rule.
pub fn npf_max_exposure_s(focal_mm: f64, aperture: f64, pixel_um: f64) -> f64 {
    if focal_mm <= 0.0 {
        return f64::INFINITY;
    }
    (35.0 * aperture + 30.0 * pixel_um) / focal_mm
}

/// The exposure is longer than the NPF limit of the lens on the camera in use.
pub fn stars_trail(focal_mm: f64, aperture: Option<f64>, shutter_us: u64) -> bool {
    shutter_us as f64 / 1e6 > npf_max_exposure_s(focal_mm, aperture.unwrap_or(DEFAULT_APERTURE), crate::camera::pixel_um())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn npf_values_for_the_hq_camera() {
        // (35 × 2.5 + 30 × 1.55) / 2.7 = 134 / 2.7
        assert!((npf_max_exposure_s(2.7, 2.5, HQ_CAMERA_PIXEL_UM) - 49.63).abs() < 0.01);
        // Official 6 mm f/1.2: (42 + 46.5) / 6
        assert!((npf_max_exposure_s(6.0, 1.2, HQ_CAMERA_PIXEL_UM) - 14.75).abs() < 0.01);
        assert!(npf_max_exposure_s(0.0, 2.0, 1.55).is_infinite());
    }

    #[test]
    fn trail_warning() {
        assert!(!stars_trail(2.7, None, 30_000_000), "30 s with the 2.7 mm f/2.5");
        assert!(stars_trail(2.7, None, 60_000_000));
        assert!(stars_trail(6.0, Some(1.2), 20_000_000), "20 s with the 6 mm f/1.2");
        assert!(!stars_trail(6.0, Some(1.2), 10_000_000));
    }
}
