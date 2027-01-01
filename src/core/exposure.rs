use crate::core::models::{ExposureSettings, Phase};

/// Shortest exposure once the Sun is about to rise (µs).
const DAYLIGHT_MIN_US: u64 = 100;

/// Exposure control engine — pure logic, no hardware access.
///
/// Uses log-space EMA control with per-phase rate limiting:
/// - **Detect/Calibration**: faster adaptation (alpha=0.08, ±15%/20%)
/// - **Capture/Run**: very stable for timelapse (alpha=0.03, ±3%/5%)
///
/// Metering: percentile P80 on ROI histogram, rejecting saturated pixels.
pub struct ExposureController {
    // User bounds
    iso_min: u32,
    iso_max: u32,
    shutter_min_us: u64,
    /// Shortest exposure of the settings (`shutter_min_us` goes lower by day).
    night_min_us: u64,
    shutter_max_us: u64,

    // Current settings
    current: ExposureSettings,

    // Per-phase control params
    detect_alpha: f64,
    detect_rate_up: f64,
    detect_rate_down: f64,
    capture_alpha: f64,
    capture_rate_up: f64,
    capture_rate_down: f64,

    // Metering params
    target_percentile: f64,
    target_brightness: f64,
    saturation_reject: f64,

    /// Consecutive RUN/WATCH frames metered close to the target.
    on_target_frames: u32,
    /// Exposure has reached the target (calibration converged, or a few
    /// frames metered on target): the RUN lock may freeze it from then on.
    settled: bool,

    // Aurora priority (audit IQ-4), see [`ExposureController::with_aurora_priority`]
    priority: bool,
    /// Longest exposure outside an aurora: the user maximum, capped by the
    /// NPF rule of the lens when the aurora priority is on.
    long_ceiling_us: u64,
    /// Exposure ceiling in force, between the aurora ceiling and
    /// `long_ceiling_us` (equal to the user maximum without the priority).
    ceiling_us: u64,
    /// The priority has traded exposure for gain: trade it back as the
    /// ceiling rises again.
    shortened: bool,
    /// Exposure time since the last detected aurora, see [`AURORA_HOLD_US`].
    quiet_us: u64,
    /// Light (shutter × ISO) of the long exposure the aurora priority cut,
    /// see [`ExposureController::detection_gain`].
    long_light: f64,
    /// Light (shutter × ISO) at the start of the frame and lowest share of
    /// it allowed at its end: the swaps of the aurora priority never make
    /// the frame darker than the metering limit of the phase.
    frame_light: f64,
    frame_rate_down: f64,
    /// Exposure at the start of the frame: metering and swap together
    /// never move it by more than [`CEILING_STEP`] in one frame.
    frame_shutter_us: u64,
}

/// Aurora priority: exposure ceiling while a weak aurora is detected (at
/// the hold threshold of the detection) and for a strong one (confidence 1,
/// twice the trigger threshold), geometric in between. 8 s and 4 s are the
/// ends of the 4 to 8 s range of the audit (IQ-4), inside the 2 to 8 s that
/// docs/GUIDE_PHOTO.md advises for fast auroras. To validate on real auroras.
pub const AURORA_CEILING_WEAK_US: u64 = 8_000_000;
pub const AURORA_CEILING_STRONG_US: u64 = 4_000_000;

/// Largest move of the exposure ceiling, and of the exposure traded for
/// gain, per frame: a third of a stop (2^(1/3) = ×1.26), the step of the
/// usual exposure scales of cameras. Trading exposure for gain at equal
/// light keeps the brightness of the frame (linear sensor); what changes
/// the brightness stays within the metering limit of the phase
/// (`capture_rate_down` in RUN, 5 % by default).
pub const CEILING_STEP: f64 = 1.259_921_049_894_873;

/// Exposure time without any detected aurora before the ceiling rises again.
/// A pulsating aurora goes out and comes back: without this wait every gap
/// would lengthen the exposure just before the next pulse.
pub const AURORA_HOLD_US: u64 = 60_000_000;

/// Exposure ceiling the aurora priority aims at: `None` (no aurora) gives
/// the long ceiling, `Some(confidence)` 8 s down to 4 s, never above the
/// long ceiling nor below the shortest exposure.
pub fn aurora_ceiling_target(strength: Option<f64>, long_ceiling_us: u64, shutter_min_us: u64) -> u64 {
    match strength {
        None => long_ceiling_us,
        Some(c) => {
            let ratio = AURORA_CEILING_STRONG_US as f64 / AURORA_CEILING_WEAK_US as f64;
            let t = AURORA_CEILING_WEAK_US as f64 * ratio.powf(c.clamp(0.0, 1.0));
            (t.round() as u64).min(long_ceiling_us).max(shutter_min_us)
        }
    }
}

/// Highest ISO the HQ Camera (Sony IMX477) reaches with analogue gain only.
/// libcamera's IMX477 helper tops out at about ×22.3; beyond, rpicam-still
/// adds digital gain, which brightens the JPEG used for metering but not
/// the DNG. Capping here keeps the metering honest for the RAW.
/// To confirm on hardware with `--metadata` (AnalogueGain / DigitalGain).
pub const MAX_ANALOGUE_ISO: u32 = 2200;

/// Two stops, see [`ExposureController::detection_gain`].
const DETECTION_HEADROOM: f64 = 4.0;

/// Calibration stops after this many frames even if not converged.
pub const CALIBRATION_MAX_FRAMES: u32 = 6;

/// Change of exposure (ratio) below which the calibration has converged.
const CONVERGED: std::ops::RangeInclusive<f64> = 0.85..=1.18;

/// Metering error (log) under which a frame counts as on target.
const ON_TARGET_LOG_ERR: f64 = 0.15;
/// From this share of saturated pixels on, the sky itself is blown out: it is
/// metered as pure white. Below, the saturated pixels are a light source (the
/// Moon, a lamp) and are left out of the metering.
const BLOWN_SHARE: f64 = 0.5;

/// sRGB 8-bit value to linear light (0..1).
pub(crate) fn srgb_to_linear(v: f64) -> f64 {
    let c = (v / 255.0).clamp(0.0, 1.0);
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

impl ExposureController {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        iso_min: u32,
        iso_max: u32,
        shutter_min_us: u64,
        shutter_max_us: u64,
        detect_alpha: f64,
        detect_rate_up: f64,
        detect_rate_down: f64,
        capture_alpha: f64,
        capture_rate_up: f64,
        capture_rate_down: f64,
        target_percentile: f64,
        target_brightness: f64,
        saturation_reject: f64,
    ) -> Self {
        // Start at minimum exposure (conservative); the night calibration
        // starts from `calibration_start()` instead.
        let initial = ExposureSettings::new(iso_min, shutter_min_us);
        // Digital gain adds no information to the RAW (see MAX_ANALOGUE_ISO)
        let iso_max = iso_max.min(MAX_ANALOGUE_ISO).max(iso_min);

        Self {
            iso_min,
            iso_max,
            shutter_min_us,
            night_min_us: shutter_min_us,
            shutter_max_us,
            current: initial,
            detect_alpha,
            detect_rate_up,
            detect_rate_down,
            capture_alpha,
            capture_rate_up,
            capture_rate_down,
            target_percentile,
            target_brightness,
            saturation_reject,
            on_target_frames: 0,
            settled: false,
            priority: false,
            long_ceiling_us: shutter_max_us,
            ceiling_us: shutter_max_us,
            shortened: false,
            quiet_us: 0,
            long_light: 0.0,
            frame_light: 0.0,
            frame_rate_down: capture_rate_down,
            frame_shutter_us: 0,
        }
    }

    /// After dawn the shortest exposure of the night (1 s) is far too long:
    /// allow [`DAYLIGHT_MIN_US`] by day, back to the setting otherwise (at
    /// night a shorter exposure would only add gain).
    pub fn set_daylight(&mut self, on: bool) {
        self.shutter_min_us = if on { self.night_min_us.min(DAYLIGHT_MIN_US) } else { self.night_min_us };
    }

    /// Turn the aurora priority on (audit IQ-4). The longest exposure is
    /// capped by `npf_max_us` (NPF rule of the lens), then each frame
    /// [`Self::aurora_step`] brings the ceiling to 8 to 4 s as soon as an
    /// aurora is detected and slowly back to the long ceiling after it.
    pub fn with_aurora_priority(mut self, npf_max_us: Option<u64>) -> Self {
        self.priority = true;
        self.long_ceiling_us = npf_max_us
            .map_or(self.shutter_max_us, |n| n.min(self.shutter_max_us))
            .max(self.shutter_min_us);
        self.ceiling_us = self.long_ceiling_us;
        let current = self.current;
        self.set(current);
        self
    }

    /// Exposure ceiling in force (µs).
    pub fn ceiling_us(&self) -> u64 {
        self.ceiling_us
    }

    /// Longest exposure outside an aurora (µs).
    pub fn long_ceiling_us(&self) -> u64 {
        self.long_ceiling_us
    }

    /// The aurora priority holds the exposure below the long ceiling.
    pub fn priority_active(&self) -> bool {
        self.priority && self.ceiling_us < self.long_ceiling_us
    }

    /// One frame of the aurora priority, after the detection: `strength`
    /// is the confidence of a detected aurora, `None` without one. Fast
    /// attack, slow release:
    /// - an aurora appears during a long exposure: the next frame is at the
    ///   aurora ceiling, even if the gain cannot make up for all the light
    ///   (a dark RAW can be brightened, motion blur cannot be undone);
    /// - then, and once no aurora was seen for [`AURORA_HOLD_US`], the
    ///   ceiling moves by at most [`CEILING_STEP`] per frame.
    ///
    /// Exposure is traded for gain (or back) at equal light. Returns the
    /// target. No effect when the priority is off.
    pub fn aurora_step(&mut self, strength: Option<f64>) -> u64 {
        if !self.priority {
            return self.ceiling_us;
        }
        if strength.is_some() {
            self.quiet_us = 0;
        } else if self.ceiling_us < self.long_ceiling_us {
            self.quiet_us = self.quiet_us.saturating_add(self.current.shutter_us);
            if self.quiet_us < AURORA_HOLD_US {
                self.rebalance();
                return self.ceiling_us;
            }
        }
        let target = aurora_ceiling_target(strength, self.long_ceiling_us, self.shutter_min_us);
        if strength.is_some() && !self.priority_active() {
            // Light of the frame the aurora was seen on (before its metering)
            self.long_light = if self.frame_light > 0.0 { self.frame_light } else { self.current.shutter_us as f64 * self.current.iso as f64 };
        }
        if strength.is_some() && self.ceiling_us > AURORA_CEILING_WEAK_US.max(target) {
            self.ceiling_us = target;
            self.cut_to_ceiling();
            return target;
        }
        let c = self.ceiling_us as f64;
        let next = if (target as f64) < c {
            (c / CEILING_STEP).max(target as f64)
        } else {
            (c * CEILING_STEP).min(target as f64)
        };
        self.ceiling_us = (next.round() as u64).clamp(self.shutter_min_us, self.long_ceiling_us);
        self.rebalance();
        target
    }

    /// Light gain the detection must apply to the frame taken at the current
    /// exposure (to call before [`Self::update_with`]). A short exposure at
    /// the gain maximum gives a dark frame, and the detector works on
    /// brightness levels: it would lose the very aurora that shortened the
    /// exposure. The gain brings the frame back to the light of
    /// the long exposure the aurora was found with, at most [`DETECTION_HEADROOM`] above
    /// the brightness target so that a strong aurora does not saturate.
    /// 1.0 outside the priority. The photos themselves are not changed.
    pub fn detection_gain(&self, histogram: &[u32; 256]) -> f64 {
        if !self.priority_active() {
            return 1.0;
        }
        let lost = self.long_light / (self.current.shutter_us as f64 * self.current.iso as f64).max(1.0);
        let measured = srgb_to_linear(self.compute_percentile(histogram)).max(1e-6);
        (srgb_to_linear(self.target_brightness) * DETECTION_HEADROOM / measured).min(lost).max(1.0)
    }

    /// Bring the exposure under the ceiling in one frame, the gain making up
    /// for the light as far as it can.
    fn cut_to_ceiling(&mut self) {
        let e = self.current;
        if e.shutter_us <= self.ceiling_us {
            return;
        }
        let light = e.shutter_us as f64 * e.iso as f64;
        let iso = (light / self.ceiling_us as f64).round().clamp(self.iso_min as f64, self.iso_max as f64);
        self.current = ExposureSettings::new(iso as u32, self.ceiling_us);
        self.shortened = true;
    }

    /// Fit the exposure under the ceiling (more gain, same light), or give
    /// the exposure back as the ceiling rises (less gain, same light).
    fn rebalance(&mut self) {
        let e = self.current;
        let (shutter, iso) = (e.shutter_us as f64, e.iso as f64);
        let light = shutter * iso;
        let base_shutter = if self.frame_shutter_us > 0 { self.frame_shutter_us as f64 } else { shutter };
        if e.shutter_us > self.ceiling_us {
            // Shorter exposure: the gain makes up for it. Once the gain is at
            // its maximum the frame gets darker, never beyond the metering
            // limit of the frame (the light it started with × (1 - rate)).
            let base = if self.frame_light > 0.0 { self.frame_light } else { light };
            let floor = base * (1.0 - self.frame_rate_down) / self.iso_max as f64;
            let new_shutter = (self.ceiling_us as f64).max(floor).max(base_shutter / CEILING_STEP).min(shutter);
            let new_iso = (light / new_shutter).round().clamp(self.iso_min as f64, self.iso_max as f64);
            self.current = ExposureSettings::new(new_iso as u32, new_shutter.round() as u64);
            self.shortened = true;
        } else if self.shortened && e.shutter_us < self.ceiling_us && e.iso > self.iso_min {
            // Longer exposure again, less gain
            let new_shutter = (light / self.iso_min as f64).min(self.ceiling_us as f64).min(base_shutter * CEILING_STEP).max(shutter);
            let new_iso = (light / new_shutter).round().clamp(self.iso_min as f64, self.iso_max as f64);
            self.current = ExposureSettings::new(new_iso as u32, new_shutter.round() as u64);
        }
        let e = self.current;
        if self.ceiling_us >= self.long_ceiling_us && (e.shutter_us >= self.ceiling_us || e.iso <= self.iso_min) {
            self.shortened = false;
        }
    }

    /// Create from config (convenience).
    pub fn from_config(cfg: &crate::core::config::ExposureConfig) -> Self {
        Self::new(
            cfg.iso_min,
            cfg.iso_max,
            cfg.shutter_min_us,
            cfg.shutter_max_us,
            cfg.detect_alpha,
            cfg.detect_rate_up,
            cfg.detect_rate_down,
            cfg.capture_alpha,
            cfg.capture_rate_up,
            cfg.capture_rate_down,
            cfg.target_percentile,
            cfg.target_brightness,
            cfg.saturation_reject,
        )
    }

    pub fn current(&self) -> ExposureSettings {
        self.current
    }

    /// Effective ISO ceiling (user maximum capped at MAX_ANALOGUE_ISO).
    pub fn iso_max(&self) -> u32 {
        self.iso_max
    }

    /// True once the exposure has reached the target: calibration
    /// converged, or 3 frames in a row metered on target.
    pub fn settled(&self) -> bool {
        self.settled
    }

    /// Starting point of a calibration: geometric middle of the user range
    /// (same as the preview). Starting from the minimum (before 1.15.0)
    /// left the first hours of the night underexposed.
    pub fn calibration_start(&mut self) -> ExposureSettings {
        let iso = ((self.iso_min as f64) * (self.iso_max as f64)).sqrt() as u32;
        let shutter = ((self.shutter_min_us as f64) * (self.long_ceiling_us as f64)).sqrt() as u64;
        self.set(ExposureSettings::new(iso, shutter));
        self.on_target_frames = 0;
        self.settled = false;
        self.current
    }

    /// One calibration frame: jump towards the target. Returns true when
    /// converged (the exposure barely moved); the controller is then settled.
    pub fn calibration_step(&mut self, histogram: &[u32; 256]) -> bool {
        let before = self.current;
        let next = self.jump(histogram);
        let change = (next.shutter_us as f64 * next.iso as f64) / (before.shutter_us as f64 * before.iso as f64);
        // Blown out at the shortest exposure: nothing more to do, not a success
        let converged = CONVERGED.contains(&change) && !self.is_blown(histogram);
        if converged {
            self.settled = true;
        }
        converged
    }

    /// Main entry point: update exposure based on histogram and current phase.
    /// Returns the new exposure settings.
    pub fn update(&mut self, histogram: &[u32; 256], phase: Phase) -> ExposureSettings {
        self.update_with(histogram, phase, false)
    }

    /// [`Self::update`], with the twilight ramp (audit IQ-5): while the Sun
    /// is still above [`crate::core::sky::LOCK_SUN_DEG`] the light falls
    /// steadily, so the exposure follows it without smoothing, at the watch
    /// limits (`detect_rate_*`, +15 % / -20 % per frame by default) in every
    /// phase, instead of the timelapse ones.
    pub fn update_with(&mut self, histogram: &[u32; 256], phase: Phase, twilight_ramp: bool) -> ExposureSettings {
        // Pick alpha and rate limits based on phase
        let (alpha, rate_up, rate_down) = match phase {
            Phase::Run if !twilight_ramp => (self.capture_alpha, self.capture_rate_up, self.capture_rate_down),
            _ => (self.detect_alpha, self.detect_rate_up, self.detect_rate_down),
        };
        // A blown-out frame is lost anyway: come back down at the fastest limit
        let blown = self.is_blown(histogram);
        let rate_down = if blown { rate_down.max(self.detect_rate_down) } else { rate_down };
        self.frame_light = self.current.shutter_us as f64 * self.current.iso as f64;
        self.frame_shutter_us = self.current.shutter_us;
        self.frame_rate_down = rate_down;

        // Measure: robust percentile on histogram (rejecting saturated)
        let measured = self.compute_percentile(histogram);
        if measured < 0.01 {
            // Image is essentially black — increase exposure significantly
            let mult = 1.0 + rate_up;
            self.apply_multiplier(mult);
            return self.current;
        }

        // Error in log-space: positive = too dark, negative = too bright
        let err = (self.target_brightness / measured).ln();
        if err.abs() < ON_TARGET_LOG_ERR {
            self.on_target_frames += 1;
            if self.on_target_frames >= 3 {
                self.settled = true;
            }
        } else {
            self.on_target_frames = 0;
        }

        // Move a fraction `alpha` of the way to the target, in log space
        // (exponential smoothing: no overshoot, no oscillation). The step
        // only depends on this frame: carrying the previous step over (as
        // before 1.11.1) made the exposure swing endlessly around the target.
        //
        // Twilight ramp: the sky darkens steadily, smoothing would only lag
        // behind it (with alpha 0.08 the exposure trails a sky halving every
        // 7 frames by about 3×). The whole error, in linear light as in
        // `jump()`, within the per-frame limits: the light is followed at a
        // limited rate.
        let delta = if blown {
            f64::NEG_INFINITY // the real brightness is unknown: the whole limit
        } else if twilight_ramp {
            (srgb_to_linear(self.target_brightness) / srgb_to_linear(measured).max(1e-6)).ln()
        } else {
            alpha * err
        };

        // Limit the change per frame (rate limiter)
        let clamped_delta = if delta > 0.0 {
            delta.min(rate_up.ln_1p()) // ln(1 + rate_up) ≈ rate_up for small values
        } else {
            delta.max(-(rate_down.ln_1p()))
        };

        self.apply_multiplier(clamped_delta.exp());
        self.current
    }

    /// One-shot metering used by the preview and the calibration: correct
    /// the exposure directly towards the target (no EMA, no rate limit),
    /// bounded to ×8 / ÷8 per call so a single bad frame cannot send it to
    /// an extreme. The ratio is computed in linear light: the JPEG is
    /// gamma-encoded, so a sky at 30 instead of 60 needs about ×4.6 of
    /// light, not ×2 (before 1.15.0, hence 3 to 4 preview shots).
    pub fn jump(&mut self, histogram: &[u32; 256]) -> ExposureSettings {
        let measured = self.compute_percentile(histogram);
        let mult = if measured < 1.0 {
            8.0
        } else {
            (srgb_to_linear(self.target_brightness) / srgb_to_linear(measured)).clamp(0.125, 8.0)
        };
        self.apply_multiplier(mult);
        self.current
    }

    /// Most of the sky is saturated ([`BLOWN_SHARE`]).
    fn is_blown(&self, histogram: &[u32; 256]) -> bool {
        let sat_limit = (self.saturation_reject as usize).min(255);
        let all: u64 = histogram.iter().map(|&n| n as u64).sum();
        let saturated: u64 = histogram[sat_limit + 1..].iter().map(|&n| n as u64).sum();
        all > 0 && saturated as f64 >= all as f64 * BLOWN_SHARE
    }

    /// Compute the percentile brightness from histogram, rejecting saturated
    /// pixels. A sky mostly saturated is white (255), not black: before
    /// 1.21.0 it read 0 and the exposure went up instead of down.
    fn compute_percentile(&self, histogram: &[u32; 256]) -> f64 {
        if self.is_blown(histogram) {
            return 255.0;
        }
        let sat_limit = self.saturation_reject as usize;
        let sat_limit = sat_limit.min(255);

        // Count non-saturated pixels
        let total: u32 = histogram[..=sat_limit].iter().sum();
        if total == 0 {
            return 0.0;
        }

        let target_count = (total as f64 * self.target_percentile) as u32;
        let mut cumulative = 0u32;

        for (brightness, &count) in histogram[..=sat_limit].iter().enumerate() {
            cumulative += count;
            if cumulative >= target_count {
                return brightness as f64;
            }
        }

        sat_limit as f64
    }

    /// Apply a multiplicative change to exposure (shutter first, then ISO).
    fn apply_multiplier(&mut self, multiplier: f64) {
        // Adjust shutter first
        let new_shutter = (self.current.shutter_us as f64 * multiplier) as u64;
        // Above a ceiling the aurora priority just lowered, the exposure may
        // only go down: the priority brings it under the ceiling step by
        // step (a clamp here would cut it in one frame).
        let upper = self.ceiling_us.max(self.current.shutter_us.min(self.shutter_max_us));
        let clamped_shutter = new_shutter.clamp(self.shutter_min_us, upper);

        // If shutter hit a limit, compensate with ISO
        let actual_shutter_mult = clamped_shutter as f64 / self.current.shutter_us.max(1) as f64;
        let remaining_mult = multiplier / actual_shutter_mult;

        let new_iso = (self.current.iso as f64 * remaining_mult) as u32;
        let clamped_iso = new_iso.clamp(self.iso_min, self.iso_max);

        self.current = ExposureSettings::new(clamped_iso, clamped_shutter);
    }

    /// Reset exposure to minimum (start of session).
    pub fn reset(&mut self) {
        self.current = ExposureSettings::new(self.iso_min, self.shutter_min_us);
        self.ceiling_us = self.long_ceiling_us;
        self.shortened = false;
        self.quiet_us = 0;
        self.long_light = 0.0;
        self.on_target_frames = 0;
        self.settled = false;
    }

    /// Set exposure directly (e.g., from config or preset).
    pub fn set(&mut self, settings: ExposureSettings) {
        self.current = ExposureSettings::new(
            settings.iso.clamp(self.iso_min, self.iso_max),
            settings.shutter_us.clamp(self.shutter_min_us, self.ceiling_us),
        );
    }
}

/// `--gain` argument of rpicam-still for an ISO (ISO 100 = gain 1.0). One
/// formatting for the night, the preview and the darks: darks must match
/// the night frames exactly.
pub fn rpicam_gain(iso: u32) -> String {
    format!("{:.1}", iso as f64 / 100.0)
}

/// Copy of an 8-bit sRGB image with its light multiplied by `gain`.
pub fn brighten(rgb: &[u8], gain: f64) -> Vec<u8> {
    let mut lut = [0u8; 256];
    for (v, out) in lut.iter_mut().enumerate() {
        let l = (srgb_to_linear(v as f64) * gain).min(1.0);
        let c = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
        *out = (c * 255.0).round() as u8;
    }
    rgb.iter().map(|&v| lut[v as usize]).collect()
}

/// Compute a 256-bin histogram from RGB image data (using luminance).
/// This takes **ROI-cropped** data — the caller must crop to roi_top_percent first.
pub fn compute_histogram(rgb_data: &[u8]) -> [u32; 256] {
    let mut hist = [0u32; 256];
    let pixel_count = rgb_data.len() / 3;
    for i in 0..pixel_count {
        let r = rgb_data[i * 3] as f64;
        let g = rgb_data[i * 3 + 1] as f64;
        let b = rgb_data[i * 3 + 2] as f64;
        // Standard luminance formula
        let lum = (0.299 * r + 0.587 * g + 0.114 * b) as u8;
        hist[lum as usize] += 1;
    }
    hist
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_histogram_for_brightness(brightness: u8) -> [u32; 256] {
        let mut hist = [0u32; 256];
        hist[brightness as usize] = 1000;
        hist
    }

    /// `share` of the pixels saturated, the others at `rest`.
    fn blown_histogram(share: f64, rest: u8) -> [u32; 256] {
        let mut hist = [0u32; 256];
        hist[255] = (10_000.0 * share) as u32;
        hist[rest as usize] += 10_000 - hist[255];
        hist
    }

    #[test]
    fn after_dawn_the_exposure_goes_below_the_night_minimum() {
        let mut ctrl = default_controller();
        ctrl.set(ExposureSettings::new(100, 1_000_000));
        let white = blown_histogram(1.0, 0);
        ctrl.update(&white, Phase::Run);
        assert_eq!(ctrl.current().shutter_us, 1_000_000, "night: never shorter");
        ctrl.set_daylight(true);
        for _ in 0..30 {
            ctrl.update(&white, Phase::Run);
        }
        assert!(ctrl.current().shutter_us < 10_000 && ctrl.current().iso == 100, "{:?}", ctrl.current());
        ctrl.set_daylight(false);
        ctrl.update(&make_histogram_for_brightness(60), Phase::Run);
        assert_eq!(ctrl.current().shutter_us, 1_000_000);
    }

    #[test]
    fn a_blown_out_sky_lowers_the_exposure() {
        for hist in [blown_histogram(1.0, 0), blown_histogram(0.9, 60)] {
            let light = |c: &ExposureController| c.current().shutter_us as f64 * c.current().iso as f64;
            let mut ctrl = default_controller();
            ctrl.set(ExposureSettings::new(800, 16_000_000));
            let before = light(&ctrl);
            ctrl.jump(&hist);
            assert!((light(&ctrl) / before - 0.125).abs() < 0.01, "calibration: divided by 8");

            for phase in [Phase::Watch, Phase::Run] {
                let mut ctrl = default_controller();
                ctrl.set(ExposureSettings::new(800, 16_000_000));
                for _ in 0..5 {
                    let before = light(&ctrl);
                    ctrl.update(&hist, phase);
                    assert!((light(&ctrl) / before - 1.0 / 1.2).abs() < 0.01, "{phase:?}: down at the full limit");
                }
                assert!(!ctrl.settled(), "never locked on a white sky");
            }

            // Already at the shortest exposure: not a successful calibration
            let mut ctrl = default_controller();
            ctrl.set(ExposureSettings::new(100, 1_000_000));
            assert!(!ctrl.calibration_step(&hist));
            assert!(!ctrl.settled());
        }
    }

    #[test]
    fn the_moon_alone_does_not_change_the_metering() {
        let mut with_moon = default_controller();
        let mut without = default_controller();
        with_moon.set(ExposureSettings::new(800, 8_000_000));
        without.set(ExposureSettings::new(800, 8_000_000));
        with_moon.update(&blown_histogram(0.03, 40), Phase::Run);
        without.update(&blown_histogram(0.0, 40), Phase::Run);
        assert_eq!(with_moon.current(), without.current());
    }

    fn make_spread_histogram(center: u8, spread: u8) -> [u32; 256] {
        let mut hist = [0u32; 256];
        let lo = center.saturating_sub(spread);
        let hi = center.saturating_add(spread);
        for b in lo..=hi {
            hist[b as usize] = 100;
        }
        hist
    }

    fn default_controller() -> ExposureController {
        ExposureController::new(
            100, 3200,       // ISO range
            1_000_000, 30_000_000, // shutter range
            0.08, 0.15, 0.20,     // detect alpha, rate up/down
            0.03, 0.03, 0.05,     // capture alpha, rate up/down
            0.80, 60.0, 250.0,    // percentile, target, sat reject
        )
    }

    /// Sky whose brightness follows the exposure (linear sensor): the
    /// target (60) is reached at ISO 800, 8 s.
    fn sky_brightness(e: ExposureSettings) -> u8 {
        let ev = e.shutter_us as f64 * e.iso as f64;
        (60.0 * ev / (8_000_000.0 * 800.0)).round().clamp(0.0, 255.0) as u8
    }

    fn run_night(ctrl: &mut ExposureController, phase: Phase, frames: usize) -> Vec<f64> {
        (0..frames)
            .map(|_| {
                let e = ctrl.update(&make_histogram_for_brightness(sky_brightness(ctrl.current())), phase);
                e.shutter_us as f64 * e.iso as f64
            })
            .collect()
    }

    #[test]
    fn exposure_settles_without_oscillating() {
        for phase in [Phase::Run, Phase::Watch] {
            let mut ctrl = default_controller();
            ctrl.set(ExposureSettings::new(800, 3_000_000)); // under-exposed start
            let evs = run_night(&mut ctrl, phase, 400);
            // Once settled, the exposure stays put (a timelapse must not flicker)
            let tail = &evs[300..];
            let (lo, hi) = tail.iter().fold((f64::MAX, 0.0f64), |(lo, hi), &v| (lo.min(v), hi.max(v)));
            assert!(hi / lo < 1.03, "{:?}: exposure swings by {:.1} % once settled", phase, (hi / lo - 1.0) * 100.0);
            // ... and close to the target (8 s at ISO 800)
            let target = 8_000_000.0 * 800.0;
            assert!((tail[tail.len() - 1] / target - 1.0).abs() < 0.05, "{:?}: settled {:.2}x off target", phase, tail[tail.len() - 1] / target);
        }
    }

    #[test]
    fn well_exposed_sky_does_not_move_the_exposure() {
        let mut ctrl = default_controller();
        ctrl.set(ExposureSettings::new(800, 8_000_000));
        let before = ctrl.current();
        ctrl.update(&make_histogram_for_brightness(60), Phase::Run);
        assert_eq!(ctrl.current(), before, "first update on a correct frame must not jump");

        // Straight from the config too (the first step used to be a +15 % jump)
        let mut fresh = default_controller();
        let start = fresh.current();
        fresh.update(&make_histogram_for_brightness(60), Phase::Watch);
        assert_eq!(fresh.current(), start);
    }

    #[test]
    fn test_dark_image_increases_exposure() {
        let mut ctrl = default_controller();
        let hist = make_histogram_for_brightness(10); // Very dark
        let before = ctrl.current();
        let after = ctrl.update(&hist, Phase::Calibration);
        // Should increase exposure
        assert!(after.shutter_us > before.shutter_us || after.iso > before.iso,
            "Exposure should increase for dark image: before={:?}, after={:?}", before, after);
    }

    #[test]
    fn test_bright_image_decreases_exposure() {
        let mut ctrl = default_controller();
        // Set to high exposure first
        ctrl.set(ExposureSettings::new(1600, 15_000_000));
        let hist = make_histogram_for_brightness(200); // Very bright
        let before = ctrl.current();
        let after = ctrl.update(&hist, Phase::Calibration);
        assert!(after.shutter_us < before.shutter_us || after.iso < before.iso,
            "Exposure should decrease for bright image: before={:?}, after={:?}", before, after);
    }

    #[test]
    fn test_correct_exposure_stays_stable() {
        let mut ctrl = default_controller();
        let hist = make_histogram_for_brightness(60); // At target
        let before = ctrl.current();
        let after = ctrl.update(&hist, Phase::Run);
        // Should stay very close
        let delta = (after.shutter_us as f64 - before.shutter_us as f64).abs()
            / before.shutter_us as f64;
        assert!(delta < 0.1, "Exposure should be stable at target: delta={:.3}", delta);
    }

    #[test]
    fn test_capture_phase_limits_change() {
        let mut ctrl = default_controller();
        ctrl.set(ExposureSettings::new(800, 10_000_000));
        let hist = make_histogram_for_brightness(10); // Very dark
        let before = ctrl.current();
        let after = ctrl.update(&hist, Phase::Run);
        // In capture mode, rate_up=3% — change should be small
        let change = after.shutter_us as f64 / before.shutter_us as f64;
        assert!(change < 1.20, "Capture mode should limit change: ratio={:.3}", change);
    }

    #[test]
    fn test_stays_within_bounds() {
        let mut ctrl = default_controller();
        // Push very dark: should not exceed bounds
        let hist = make_histogram_for_brightness(0);
        for _ in 0..100 {
            ctrl.update(&hist, Phase::Calibration);
        }
        assert!(ctrl.current().shutter_us <= 30_000_000);
        assert!(ctrl.current().iso <= 3200);

        // Push very bright: should not go below bounds
        let hist = make_histogram_for_brightness(255);
        for _ in 0..100 {
            ctrl.update(&hist, Phase::Calibration);
        }
        assert!(ctrl.current().shutter_us >= 1_000_000);
        assert!(ctrl.current().iso >= 100);
    }

    #[test]
    fn test_percentile_computation() {
        let ctrl = default_controller();
        let hist = make_spread_histogram(80, 20);
        let p = ctrl.compute_percentile(&hist);
        // P80 of uniform [60..100] should be around 92
        assert!(p > 85.0 && p < 100.0, "Percentile={}", p);
    }

    #[test]
    fn test_reset() {
        let mut ctrl = default_controller();
        ctrl.set(ExposureSettings::new(1600, 15_000_000));
        ctrl.reset();
        assert_eq!(ctrl.current().iso, 100);
        assert_eq!(ctrl.current().shutter_us, 1_000_000);
    }

    #[test]
    fn test_jump_converges_fast() {
        let mut ctrl = default_controller();
        ctrl.set(ExposureSettings::new(400, 4_000_000));
        // Frame at half the target value: the JPEG is gamma-encoded, so the
        // light needed is the linear ratio (about ×3.5), not ×2.
        let before = ctrl.current();
        let after = ctrl.jump(&make_histogram_for_brightness(30));
        let ratio = (after.shutter_us as f64 * after.iso as f64)
            / (before.shutter_us as f64 * before.iso as f64);
        let expected = srgb_to_linear(60.0) / srgb_to_linear(30.0);
        assert!((ratio - expected).abs() < 0.05 && ratio > 3.0, "ratio={} expected={}", ratio, expected);
        // Black frame → bounded ×8, never beyond the limits (ISO capped at
        // the analogue maximum, even if the user range goes to 3200).
        for _ in 0..10 { ctrl.jump(&make_histogram_for_brightness(0)); }
        assert_eq!(ctrl.current().shutter_us, 30_000_000);
        assert_eq!(ctrl.current().iso, MAX_ANALOGUE_ISO);
    }

    /// Simulated sky: the P80 brightness of the JPEG grows with the light
    /// collected (ISO × shutter), through the sRGB curve.
    fn sky_histogram(settings: ExposureSettings, sky: f64) -> [u32; 256] {
        let light = sky * settings.iso as f64 * settings.shutter_us as f64 / 1e9;
        let c = light.clamp(0.0, 1.0);
        let srgb = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
        make_histogram_for_brightness((srgb * 255.0).round() as u8)
    }

    #[test]
    fn calibration_reaches_a_dark_sky_target_in_a_few_frames() {
        let mut ctrl = default_controller();
        // A sky that needs about ISO 1600 / 20 s to reach the target (60)
        let target_light = srgb_to_linear(60.0);
        let sky = target_light / (1600.0 * 20_000_000.0 / 1e9);
        let start = ctrl.calibration_start();
        assert!(start.iso > 100 && start.shutter_us > 1_000_000, "starts mid-range: {:?}", start);
        let mut frames = 0;
        let mut converged = false;
        while frames < CALIBRATION_MAX_FRAMES && !converged {
            converged = ctrl.calibration_step(&sky_histogram(ctrl.current(), sky));
            frames += 1;
        }
        assert!(converged && ctrl.settled(), "converged in {} frames", frames);
        assert!(frames <= 4, "{} frames", frames);
        let light = ctrl.current().iso as f64 * ctrl.current().shutter_us as f64;
        let wanted = 1600.0 * 20_000_000.0;
        assert!((light / wanted - 1.0).abs() < 0.2, "exposure {:?}", ctrl.current());
    }

    #[test]
    fn settles_after_three_frames_on_target_in_run() {
        let mut ctrl = default_controller();
        let on_target = make_histogram_for_brightness(60);
        ctrl.update(&on_target, Phase::Run);
        ctrl.update(&on_target, Phase::Run);
        assert!(!ctrl.settled());
        ctrl.update(&on_target, Phase::Run);
        assert!(ctrl.settled());
    }

    #[test]
    fn iso_is_capped_at_the_analogue_maximum() {
        let ctrl = default_controller(); // user maximum 3200
        assert_eq!(ctrl.iso_max(), MAX_ANALOGUE_ISO);
    }

    #[test]
    fn gain_is_the_same_for_night_preview_and_darks() {
        assert_eq!(rpicam_gain(800), "8.0");
        assert_eq!(rpicam_gain(1234), "12.3");
    }

    fn light(e: ExposureSettings) -> f64 {
        e.shutter_us as f64 * e.iso as f64
    }

    #[test]
    fn aurora_priority_off_changes_nothing() {
        let mut ctrl = default_controller();
        ctrl.set(ExposureSettings::new(400, 30_000_000));
        for _ in 0..10 {
            ctrl.aurora_step(Some(1.0));
        }
        assert_eq!(ctrl.current(), ExposureSettings::new(400, 30_000_000));
        assert!(!ctrl.priority_active());
    }

    #[test]
    fn aurora_priority_trades_exposure_for_gain_then_gives_it_back() {
        let mut ctrl = default_controller().with_aurora_priority(None);
        ctrl.set(ExposureSettings::new(400, 30_000_000));
        let start = light(ctrl.current());
        // Weak aurora: 8 s from the next frame on, at the same light
        // (ISO 1500, under the maximum)
        for _ in 0..3 {
            assert_eq!(ctrl.aurora_step(Some(0.0)), AURORA_CEILING_WEAK_US);
            assert_eq!(ctrl.current(), ExposureSettings::new(1500, AURORA_CEILING_WEAK_US));
        }
        assert!(ctrl.priority_active());
        // No aurora for less than a minute (7 × 8 s): nothing moves
        for _ in 0..7 {
            ctrl.aurora_step(None);
            assert_eq!(ctrl.current(), ExposureSettings::new(1500, AURORA_CEILING_WEAK_US));
        }
        let mut prev = ctrl.current();
        // Then back to 30 s and ISO 400, a third of a stop per frame
        for _ in 0..12 {
            assert_eq!(ctrl.aurora_step(None), 30_000_000);
            let e = ctrl.current();
            assert!(e.shutter_us as f64 <= prev.shutter_us as f64 * CEILING_STEP + 1.0, "{:?} -> {:?}", prev, e);
            assert!((light(e) / start - 1.0).abs() < 0.01, "same light: {:?}", e);
            prev = e;
        }
        assert_eq!(ctrl.current(), ExposureSettings::new(400, 30_000_000));
        assert!(!ctrl.priority_active());
    }

    #[test]
    fn aurora_priority_at_the_gain_maximum_cuts_the_exposure_at_once() {
        let mut ctrl = default_controller().with_aurora_priority(None);
        ctrl.set(ExposureSettings::new(MAX_ANALOGUE_ISO, 30_000_000));
        ctrl.aurora_step(Some(1.0));
        assert_eq!(ctrl.current(), ExposureSettings::new(MAX_ANALOGUE_ISO, AURORA_CEILING_STRONG_US));
    }

    #[test]
    fn an_aurora_that_grows_darkens_the_frames_within_the_run_limit() {
        let mut ctrl = default_controller().with_aurora_priority(None);
        ctrl.set(ExposureSettings::new(MAX_ANALOGUE_ISO, 30_000_000));
        ctrl.aurora_step(Some(0.0));
        let mut prev = light(ctrl.current());
        for _ in 0..40 {
            ctrl.aurora_step(Some(1.0));
            let l = light(ctrl.current());
            assert!(l / prev >= 0.95 - 1e-3, "{} % in one frame", (1.0 - l / prev) * 100.0);
            prev = l;
        }
        assert_eq!(ctrl.current(), ExposureSettings::new(MAX_ANALOGUE_ISO, AURORA_CEILING_STRONG_US));
    }

    #[test]
    fn a_pulsating_aurora_keeps_the_short_exposure() {
        let mut ctrl = default_controller().with_aurora_priority(None);
        ctrl.set(ExposureSettings::new(800, 30_000_000));
        ctrl.aurora_step(Some(0.0));
        for _ in 0..20 {
            for _ in 0..5 {
                ctrl.aurora_step(None);
                assert!(ctrl.current().shutter_us <= AURORA_CEILING_WEAK_US);
                assert!(ctrl.priority_active());
            }
            ctrl.aurora_step(Some(0.0));
        }
    }

    #[test]
    fn aurora_ceiling_follows_the_strength() {
        assert_eq!(aurora_ceiling_target(None, 30_000_000, 1_000_000), 30_000_000);
        assert_eq!(aurora_ceiling_target(Some(0.0), 30_000_000, 1_000_000), 8_000_000);
        assert_eq!(aurora_ceiling_target(Some(1.0), 30_000_000, 1_000_000), 4_000_000);
        let mid = aurora_ceiling_target(Some(0.5), 30_000_000, 1_000_000);
        assert!((mid as f64 - 8e6 / 2f64.sqrt()).abs() < 2.0, "{}", mid);
        // Never above the long ceiling (user maximum of 5 s)
        assert_eq!(aurora_ceiling_target(Some(0.0), 5_000_000, 1_000_000), 5_000_000);
    }

    #[test]
    fn npf_rule_caps_the_long_exposure() {
        // 6 mm f/1.2: 14.75 s
        let mut ctrl = default_controller().with_aurora_priority(Some(14_750_000));
        assert_eq!(ctrl.long_ceiling_us(), 14_750_000);
        for _ in 0..10 {
            ctrl.jump(&make_histogram_for_brightness(0));
        }
        assert_eq!(ctrl.current(), ExposureSettings::new(MAX_ANALOGUE_ISO, 14_750_000));
        // A rule above the user maximum changes nothing
        let ctrl = default_controller().with_aurora_priority(Some(49_600_000));
        assert_eq!(ctrl.long_ceiling_us(), 30_000_000);
    }

    #[test]
    fn twilight_ramp_meters_with_the_watch_limits_in_run() {
        let mut ramp = default_controller();
        ramp.set(ExposureSettings::new(800, 10_000_000));
        let mut normal = default_controller();
        normal.set(ExposureSettings::new(800, 10_000_000));
        let dark = make_histogram_for_brightness(10);
        let r = ramp.update_with(&dark, Phase::Run, true);
        let n = normal.update(&dark, Phase::Run);
        assert!((light(r) / 8e9 - 1.15).abs() < 0.01, "{:?}", r);
        assert!((light(n) / 8e9 - 1.03).abs() < 0.01, "{:?}", n);
    }

    #[test]
    fn test_compute_histogram() {
        // Create a simple 2x2 white image
        let pixels = vec![255u8; 12]; // 4 white pixels
        let hist = compute_histogram(&pixels);
        assert_eq!(hist[255], 4);
        assert_eq!(hist[0], 0);
    }
}
