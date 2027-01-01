use serde::{Deserialize, Serialize};
use crate::core::orientation::Orientation;
use crate::core::time::{hm, Time};
use std::path::{Path, PathBuf};
use crate::core::models::OutputFormat;
use crate::core::validate;

/// Factory Wi-Fi password. The installer replaces it by a random one; the UI
/// warns while it is still in use.
pub const DEFAULT_WIFI_PASSWORD: &str = "aurora2024";

/// Placeholder returned by the API instead of the real Wi-Fi password.
pub const PASSWORD_MASK: &str = "********";

/// Minimum Wi-Fi password length enforced by Aurion (WPA2 allows 8).
pub const MIN_WIFI_PASSWORD_LEN: usize = 10;

/// Write `data` to `path` atomically with the given Unix permissions
/// (ignored on Windows, where only the photo tool runs).
#[cfg_attr(not(unix), allow(unused_variables))]
pub fn write_atomic(path: &Path, data: &[u8], mode: u32) -> std::io::Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;

    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = parent.join(format!(".{}.tmp.{}", file_name, std::process::id()));
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        options.mode(mode);
        let mut f = options.open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    // Best effort: persist the rename itself.
    if let Ok(dir) = std::fs::File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

// ─── Main Config ───────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub exposure: ExposureConfig,
    pub detection: DetectionConfig,
    pub capture: CaptureConfig,
    pub time_range: TimeRangeConfig,
    pub storage: StorageConfig,
    pub network: NetworkConfig,
    pub web: WebConfig,
    pub preset_name: String,
    /// Several nights in a row without anyone touching the camera.
    #[serde(default)]
    pub expedition: ExpeditionConfig,
    /// Wi-Fi used for updates from GitHub (phone hotspot or home Wi-Fi).
    #[serde(default)]
    pub online_update: OnlineUpdateConfig,
    /// Place of the camera (Sun and Moon gates, automatic night). `None`:
    /// not chosen yet, no gate.
    #[serde(default)]
    pub location: Option<LocationConfig>,
    /// Battery savings outside the night. Written only when changed.
    #[serde(default, skip_serializing_if = "PowerConfig::is_default")]
    pub power: PowerConfig,
    /// Heat of the closed enclosure. Written only when changed.
    #[serde(default, skip_serializing_if = "HeatConfig::is_default")]
    pub heat: HeatConfig,
}

/// Sensor temperatures (°C) from which Aurion warns, spaces the photos out,
/// then ends the night (see [`crate::core::heat`]). They come from a
/// calculation of the enclosure, to correct after the first real nights.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HeatConfig {
    pub warn_c: f64,
    pub slow_c: f64,
    pub stop_c: f64,
}

impl Default for HeatConfig {
    fn default() -> Self {
        Self { warn_c: 50.0, slow_c: 55.0, stop_c: 60.0 }
    }
}

impl HeatConfig {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Battery savings outside the night.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PowerConfig {
    /// Power off after this many minutes without anyone using the interface
    /// and without a night in progress (0 = never).
    #[serde(default = "default_idle_off")]
    pub idle_off_minutes: u32,
    /// Energy the battery really gives in the cold (Wh), measured or
    /// estimated: the Pi cannot read the level of a power bank.
    #[serde(default = "default_battery_wh")]
    pub battery_wh: f64,
    /// Average draw of a night (W).
    #[serde(default = "default_night_watts")]
    pub night_watts: f64,
}

fn default_idle_off() -> u32 { 60 }
/// 90 Wh power bank: estimate at -10 °C, to replace after a real night.
fn default_battery_wh() -> f64 { 69.0 }
/// Upper bound with a ZWO ASI294MC on a Pi 4, to replace by the measure.
fn default_night_watts() -> f64 { 7.0 }

impl Default for PowerConfig {
    fn default() -> Self {
        Self {
            idle_off_minutes: default_idle_off(),
            battery_wh: default_battery_wh(),
            night_watts: default_night_watts(),
        }
    }
}

impl PowerConfig {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Place chosen once in *Réglages* (list of sites, or latitude/longitude).
/// The browser geolocation needs HTTPS, absent on `http://192.168.4.1`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LocationConfig {
    /// Site name shown to the user ("Tromsø", or "Autre lieu").
    #[serde(default)]
    pub name: String,
    /// Degrees, north positive.
    pub latitude: f64,
    /// Degrees, east positive.
    pub longitude: f64,
}

impl LocationConfig {
    pub fn place(&self) -> crate::core::sky::Place {
        crate::core::sky::Place { latitude: self.latitude, longitude: self.longitude }
    }
}

/// Network the Pi joins for a few minutes to download an update.
/// Empty SSID: use the current connection (Pi already on the home Wi-Fi).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct OnlineUpdateConfig {
    pub ssid: String,
    pub password: String,
}

/// Expedition mode: at power-on the night starts on its own once nobody has
/// used the interface for a few minutes (the clock must be reliable), and at
/// the end of the night a Raspberry Pi 5 programs its own wake-up for the
/// next evening.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ExpeditionConfig {
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExposureConfig {
    pub iso_min: u32,
    pub iso_max: u32,
    pub shutter_min_us: u64,
    pub shutter_max_us: u64,
    pub ev_step_max: f64,
    /// EMA alpha for Detect/Calibration phase (default 0.08)
    #[serde(default = "default_detect_alpha")]
    pub detect_alpha: f64,
    /// Max +% change per frame in Detect (default 0.15)
    #[serde(default = "default_detect_rate_up")]
    pub detect_rate_up: f64,
    /// Max -% change per frame in Detect (default 0.20)
    #[serde(default = "default_detect_rate_down")]
    pub detect_rate_down: f64,
    /// EMA alpha for Capture/Run phase (default 0.03)
    #[serde(default = "default_capture_alpha")]
    pub capture_alpha: f64,
    /// Max +% change per frame in Capture (default 0.03)
    #[serde(default = "default_capture_rate_up")]
    pub capture_rate_up: f64,
    /// Max -% change per frame in Capture (default 0.05)
    #[serde(default = "default_capture_rate_down")]
    pub capture_rate_down: f64,
    /// Histogram percentile for metering (default 0.80 = P80)
    #[serde(default = "default_target_percentile")]
    pub target_percentile: f64,
    /// Target brightness value at that percentile (default 60.0)
    #[serde(default = "default_target_brightness")]
    pub target_brightness: f64,
    /// Reject pixels above this value (0-255) from metering (default 250.0)
    #[serde(default = "default_saturation_reject")]
    pub saturation_reject: f64,
    /// Freeze the exposure once the capture (RUN) has started: no flicker
    /// in timelapses. Default false (slow adaptation, 3-5 % per frame).
    #[serde(default)]
    pub lock_in_run: bool,
    /// "Priorité aurore" (audit IQ-4): while an aurora is detected, the
    /// exposure is shortened to 8 s, down to 4 s for a strong aurora, the
    /// gain making up for it up to the analogue maximum; the longest
    /// exposure is also capped by the NPF rule of the lens. Without an
    /// aurora nothing changes. No effect with `lock_in_run`. On by default;
    /// written only when off, so the format of the files already on
    /// cameras stays the same (tests/time_contract.rs).
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub aurora_priority: bool,
}

fn is_true(b: &bool) -> bool {
    *b
}

fn default_detect_alpha() -> f64 { 0.08 }
fn default_detect_rate_up() -> f64 { 0.15 }
fn default_detect_rate_down() -> f64 { 0.20 }
fn default_capture_alpha() -> f64 { 0.03 }
fn default_capture_rate_up() -> f64 { 0.03 }
fn default_capture_rate_down() -> f64 { 0.05 }
fn default_target_percentile() -> f64 { 0.80 }
fn default_target_brightness() -> f64 { 60.0 }
fn default_saturation_reject() -> f64 { 250.0 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectionConfig {
    pub roi_top_percent: u32,
    pub green_threshold: f64,
    pub luminosity_threshold: f64,
    pub variation_threshold: f64,
    pub consecutive_required: u32,
    /// FILTER=true (detect triggers capture), SAFE=false (capture all, detect tags only)
    #[serde(default)]
    pub detection_capture_enabled: bool,
    /// Min % of ROI pixels above color threshold to consider aurora (default 1.0)
    #[serde(default = "default_area_min")]
    pub area_min_percent: f64,
    /// Aurora score threshold to trigger detection ON (default 1.0)
    #[serde(default = "default_hysteresis_on")]
    pub hysteresis_on: f64,
    /// Aurora score threshold to release detection OFF (default 0.7)
    #[serde(default = "default_hysteresis_off")]
    pub hysteresis_off: f64,
    /// Red channel dominance threshold (default 10.0)
    #[serde(default = "default_red_threshold")]
    pub red_threshold: f64,
    /// Blue/violet channel threshold (default 8.0)
    #[serde(default = "default_blue_threshold")]
    pub blue_threshold: f64,
    /// Enable automatic moon masking (default true)
    #[serde(default = "default_moon_mask_enabled")]
    pub moon_mask_enabled: bool,
    /// Pixel luminance above which it is considered "moon" (default 240.0)
    #[serde(default = "default_moon_lum")]
    pub moon_luminance_threshold: f64,
    /// *Aurores seulement*: last watch frames kept in memory and written to
    /// the key when the aurora is confirmed (start of the aurora kept).
    /// 0 = off. Default 3.
    #[serde(default = "default_pretrigger_frames")]
    pub pretrigger_frames: u32,
    /// Save the analysis thumbnail of the watch frames (about one per
    /// minute) in `sessions/<night>/watch/`: material for a data set.
    #[serde(default = "default_true")]
    pub watch_thumbnails: bool,
    /// *Aurores seulement*: back to watching (one frame per minute, nothing
    /// saved) after this many minutes without an aurora. 0 = photograph until
    /// the end of the night, as before 1.21.0. Written only when changed.
    #[serde(default = "default_watch_again", skip_serializing_if = "is_default_watch_again")]
    pub watch_again_minutes: u32,
}

fn default_watch_again() -> u32 { 45 }
fn is_default_watch_again(m: &u32) -> bool { *m == default_watch_again() }
fn default_pretrigger_frames() -> u32 { 3 }
fn default_true() -> bool { true }
/// Most watch frames kept before the confirmation (memory: one full JPEG each).
pub const MAX_PRETRIGGER_FRAMES: u32 = 10;

fn default_area_min() -> f64 { 1.0 }
fn default_hysteresis_on() -> f64 { 1.0 }
fn default_hysteresis_off() -> f64 { 0.7 }
fn default_red_threshold() -> f64 { 10.0 }
fn default_blue_threshold() -> f64 { 8.0 }
fn default_moon_mask_enabled() -> bool { true }
fn default_moon_lum() -> f64 { 240.0 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureConfig {
    pub watch_interval_secs: u64,
    pub preview_interval_secs: u64,
    pub output_format: OutputFormat,
    pub focal_length_mm: f64,
    /// f-number of the lens (chosen in *Réglages photo*), used by the NPF
    /// rule (`core::lens`). `None`: not given, f/2.5 assumed. Not written
    /// while unset, so older files keep their exact format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aperture: Option<f64>,
    #[serde(default = "default_capture_interval")]
    pub capture_interval_secs: u32,
    /// Regular timelapse: one photo every this many seconds, from start to
    /// start, all night. The exposure is kept short enough to fit (see
    /// [`AppConfig::longest_shutter_us`]) and `capture_interval_secs` is not
    /// used. `None`: the exposure sets the pace. Written only when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regular_secs: Option<u32>,
    /// Without aurora, one photo every this many seconds, from start to
    /// start: a still sky needs no more, and the key and the battery last
    /// longer. From the first detection the photos follow each other (see
    /// [`crate::core::orchestrator::AURORA_PACE_HOLD_SECS`]). 0 = always back
    /// to back. Not used with `regular_secs`. Written only when changed.
    #[serde(default = "default_calm_secs", skip_serializing_if = "is_default_calm")]
    pub calm_secs: u32,
    /// Camera lying or standing on one side, chosen in the evening.
    #[serde(default, skip_serializing_if = "Orientation::is_default")]
    pub orientation: Orientation,
    /// One long exposure per night for the landscape: seconds, 0 = none
    /// (see `core::foreground`).
    #[serde(default = "default_foreground_secs", skip_serializing_if = "is_default_foreground")]
    pub foreground_secs: u32,
    /// Noise reduction applied to the saved JPEG images.
    #[serde(default)]
    pub denoise: DenoiseConfig,
    /// White balance of the camera. A fixed mode ("daylight") keeps the
    /// same colours on every frame: no colour flicker in timelapses, and
    /// the DNG "as shot" white balance is identical across the sequence.
    #[serde(default = "default_awb")]
    pub awb: String,
    /// Experimental: `rpicam-still --immediate` (no preview phase before the
    /// capture). Compare `capture_ms` in event.jsonl with and without it.
    #[serde(default)]
    pub immediate: bool,
    /// Experimental: watch frames at half the width and height (same field
    /// of view, less to encode). The frames kept from before the aurora are
    /// then smaller too. Written only when on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub small_watch: bool,
}

/// Lens of the first Aurion, value of new settings.
pub const DEFAULT_FOCAL_MM: f64 = 2.7;

/// Time kept free in each period of the regular timelapse for the camera
/// start, the read-out and the writing. Assumed (about 2 s for the camera,
/// never measured on the HQ Camera): to adjust with the real `capture_ms`.
pub const REGULAR_MARGIN_SECS: u32 = 3;

/// Close enough to notice an aurora at once and to keep a smooth timelapse
/// (one hour of calm sky = 6 s of video at 30 images per second).
fn default_calm_secs() -> u32 { 20 }
fn default_foreground_secs() -> u32 { 60 }
fn is_default_foreground(n: &u32) -> bool { *n == default_foreground_secs() }
fn is_default_calm(n: &u32) -> bool { *n == default_calm_secs() }

impl CaptureConfig {
    /// Focal length really chosen (µm): the M12 lens of the first camera is
    /// only the value of new settings, no ZWO camera has it.
    pub fn chosen_focal_um(&self) -> Option<u32> {
        (self.focal_length_mm != DEFAULT_FOCAL_MM).then(|| (self.focal_length_mm * 1000.0).round() as u32)
    }

    /// Same as [`CaptureConfig::period_secs`] while nothing happens in the sky.
    pub fn calm_period_secs(&self, photo_secs: f64) -> f64 {
        let busy = self.period_secs(photo_secs);
        if self.regular_secs.is_some() { busy } else { busy.max(self.calm_secs as f64) }
    }

    /// Seconds between the starts of two photos that take `photo_secs` each.
    pub fn period_secs(&self, photo_secs: f64) -> f64 {
        match self.regular_secs {
            Some(n) => (photo_secs / n as f64).ceil().max(1.0) * n as f64,
            None => photo_secs + self.capture_interval_secs as f64,
        }
    }
}

fn default_awb() -> String { "daylight".into() }

/// Accepted values for `rpicam-still --awb`.
pub const AWB_MODES: [&str; 7] = ["daylight", "cloudy", "auto", "incandescent", "tungsten", "fluorescent", "indoor"];

/// Pause between two photos during the capture: 0 = back to back (the
/// exposure itself sets the pace, as in a classic timelapse).
fn default_capture_interval() -> u32 { 0 }

/// Noise reduction settings (see `core::denoise`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DenoiseConfig {
    /// Remove isolated hot pixels from the saved JPEG (default false: it
    /// costs a full decode + re-encode per frame, i.e. battery and sensor
    /// heat; the DNG is never modified).
    #[serde(default)]
    pub hot_pixels: bool,
    /// Brightness excess over the neighbours that marks a hot pixel (default 40).
    #[serde(default = "default_hot_pixel_threshold")]
    pub hot_pixel_threshold: u8,
    /// Also save an average of N consecutive frames (`_STACKn.jpg`), 0 = off.
    /// 4 to 8 frames divide the noise by 2 to 3 (fast-moving aurora gets blurred).
    #[serde(default)]
    pub stack_frames: u32,
    /// Denoise of the camera ISP: "cdn_hq" (best), "cdn_fast", "cdn_off", "off", "auto".
    #[serde(default = "default_isp_denoise")]
    pub isp_denoise: String,
}

fn default_hot_pixel_threshold() -> u8 { 40 }
fn default_isp_denoise() -> String { "cdn_hq".into() }

/// Accepted values for `rpicam-still --denoise`.
pub const ISP_DENOISE_MODES: [&str; 5] = ["auto", "off", "cdn_off", "cdn_fast", "cdn_hq"];

impl Default for DenoiseConfig {
    fn default() -> Self {
        Self {
            hot_pixels: false,
            hot_pixel_threshold: default_hot_pixel_threshold(),
            stack_frames: 0,
            isp_denoise: default_isp_denoise(),
        }
    }
}

impl DenoiseConfig {
    /// Does any treatment require decoding the full-resolution image?
    pub fn needs_full_decode(&self) -> bool {
        self.hot_pixels || self.stack_frames >= 2
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimeRangeConfig {
    pub start: Time,
    pub end: Time,
    /// If set, use timer mode: detect for N hours then shutdown. Overrides start/end.
    #[serde(default)]
    pub duration_hours: Option<f64>,
    /// "Du crépuscule à l'aube": the range is computed each night from the
    /// place (Sun below -12°); start/end are the fallback when no place is
    /// chosen or the Sun never goes that low. Ignored by the timer mode.
    /// Written only when on: the format of the files already on cameras
    /// stays the same (tests/time_contract.rs).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_twilight: bool,
    /// With `auto_twilight` and a place: the night starts at the beginning
    /// of the nautical twilight (Sun at -6°) instead of -12°, and the
    /// exposure follows the falling light (twilight ramp, audit IQ-5).
    /// Written only when on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nautical_start: bool,
    /// With `auto_twilight` and a place: the night ends 30 min before
    /// sunrise, or 30 min after when the battery is expected to last
    /// (`night::morning_end`), instead of -12°. Written only when on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sunrise_end: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageConfig {
    pub mount_point: String,
    pub warning_percent: u32,
    pub critical_percent: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkConfig {
    pub ssid: String,
    pub password: String,
    pub channel: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebConfig {
    pub port: u16,
}

// ─── Presets ───────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub config: AppConfig,
    pub is_builtin: bool,
}

// ─── Config Operations ────────────────────────────────────

impl AppConfig {
    /// Load config from a JSON file. Falls back to default if file doesn't exist.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = std::fs::read_to_string(path)
            .map_err(|e| ConfigError::IoError(e.to_string()))?;
        let config: Self = serde_json::from_str(&content)
            .map_err(|e| ConfigError::ParseError(e.to_string()))?;
        config.validate()?;
        Ok(config)
    }

    /// Settings at start-up. A damaged file (worn SD card) is replaced by the
    /// copy of the last good start, so the Wi-Fi password stays the same. Without
    /// a copy: factory settings, and those of the USB key are restored like on
    /// a new card. The message says what was done.
    pub fn load_or_recover(path: &Path) -> (Self, Option<String>) {
        let copy = path.with_extension("json.bak");
        let missing = !path.exists() && copy.exists();
        let error = match Self::load(path) {
            Ok(config) if !missing => {
                if let Ok(good) = std::fs::read(path) {
                    if std::fs::read(&copy).ok().as_ref() != Some(&good) {
                        let _ = write_atomic(&copy, &good, 0o600);
                    }
                }
                return (config, None);
            }
            Ok(_) => "fichier absent".to_string(),
            Err(e) => e.to_string(),
        };
        let _ = std::fs::rename(path, path.with_extension("json.invalid"));
        if let Some(config) = copy.exists().then(|| Self::load(&copy).ok()).flatten() {
            let _ = config.save(path);
            return (config, Some(format!("Réglages abîmés ({}) : copie du dernier démarrage remise en place", error)));
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::remove_file(dir.join(USER_SETTINGS_MARKER));
        }
        (Self::default(), Some(format!("Réglages abîmés ({}) : réglages de la clé USB s'il y en a, sinon ceux d'usine", error)))
    }

    /// Save config to a JSON file.
    ///
    /// The write is atomic (temporary file + fsync + rename) so a power cut
    /// in the field can never leave a truncated config behind, and the file
    /// is created with mode 0600 because it contains the Wi-Fi password.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let content = serde_json::to_string_pretty(self)
            .map_err(|e| ConfigError::SerializeError(e.to_string()))?;
        write_atomic(path, content.as_bytes(), 0o600)
            .map_err(|e| ConfigError::IoError(e.to_string()))
    }

    /// Build a new config from a preset: only the camera/detection/schedule
    /// parameters come from the preset. Network, web and storage settings are
    /// machine specific and always kept from `self` (a preset must never
    /// reset the Wi-Fi password to its default value).
    pub fn with_preset(&self, preset: &AppConfig, preset_name: &str) -> AppConfig {
        AppConfig {
            exposure: preset.exposure.clone(),
            detection: preset.detection.clone(),
            capture: preset.capture.clone(),
            time_range: preset.time_range.clone(),
            storage: self.storage.clone(),
            network: self.network.clone(),
            web: self.web.clone(),
            preset_name: preset_name.to_string(),
            expedition: self.expedition.clone(),
            online_update: self.online_update.clone(),
            location: self.location.clone(),
            power: self.power.clone(),
            heat: self.heat.clone(),
        }
    }

    /// Copy of the config safe to expose or store in a preset file
    /// (Wi-Fi password replaced by the mask).
    pub fn masked(&self) -> AppConfig {
        let mut cfg = self.clone();
        cfg.network.password = PASSWORD_MASK.to_string();
        if !cfg.online_update.password.is_empty() {
            cfg.online_update.password = PASSWORD_MASK.to_string();
        }
        cfg
    }

    /// Validate configuration bounds.
    /// Checks for a config saved from the interface: [`Self::validate`]
    /// plus the rules a config already on the card must not be refused for
    /// at boot (a refused config falls back to the defaults, factory Wi-Fi
    /// password included).
    pub fn validate_for_save(&self) -> Result<(), ConfigError> {
        self.validate()?;
        // Same start and end: the range would last an instant and the night
        // would never start (the hotspot being already off). Timer mode
        // ignores the range.
        if self.time_range.duration_hours.is_none() && self.time_range.start == self.time_range.end {
            return Err(ConfigError::ValidationError(
                "La plage horaire doit avoir un début et une fin différents".into(),
            ));
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        // ─── Exposure ────────────────────────────────────────
        if self.exposure.iso_min > self.exposure.iso_max {
            return Err(ConfigError::ValidationError(
                "ISO min doit être ≤ ISO max".into(),
            ));
        }
        if self.exposure.shutter_min_us > self.exposure.shutter_max_us {
            return Err(ConfigError::ValidationError(
                "Obturateur min doit être ≤ obturateur max".into(),
            ));
        }
        if self.exposure.iso_min < 1 || self.exposure.iso_max > 25_600 {
            return Err(ConfigError::ValidationError(
                "ISO doit être entre 1 et 25600".into(),
            ));
        }
        if self.exposure.shutter_min_us < 1 || self.exposure.shutter_max_us > 240_000_000 {
            return Err(ConfigError::ValidationError(
                "L'obturateur doit être entre 1 µs et 240 s".into(),
            ));
        }
        if !(0.0..=1.0).contains(&self.exposure.target_percentile)
            || !(1.0..=255.0).contains(&self.exposure.target_brightness)
            || !(1.0..=255.0).contains(&self.exposure.saturation_reject)
        {
            return Err(ConfigError::ValidationError(
                "Paramètres de mesure d'exposition hors bornes".into(),
            ));
        }
        if self.exposure.ev_step_max <= 0.0 || self.exposure.ev_step_max > 2.0 {
            return Err(ConfigError::ValidationError(
                "EV step max doit être entre 0 et 2".into(),
            ));
        }

        // ─── Detection ───────────────────────────────────────
        if self.detection.roi_top_percent < 50 || self.detection.roi_top_percent > 99 {
            return Err(ConfigError::ValidationError(
                "ROI doit être entre 50% et 99%".into(),
            ));
        }
        if self.detection.consecutive_required < 1 || self.detection.consecutive_required > 100 {
            return Err(ConfigError::ValidationError(
                "Le nombre de détections consécutives doit être entre 1 et 100".into(),
            ));
        }
        if self.detection.hysteresis_off >= self.detection.hysteresis_on {
            return Err(ConfigError::ValidationError(
                "Hystérésis OFF doit être < hystérésis ON (sinon la détection ne peut jamais basculer)".into(),
            ));
        }
        if self.detection.green_threshold < 0.0
            || self.detection.red_threshold < 0.0
            || self.detection.blue_threshold < 0.0
        {
            return Err(ConfigError::ValidationError(
                "Les seuils de détection doivent être ≥ 0".into(),
            ));
        }

        if self.detection.pretrigger_frames > MAX_PRETRIGGER_FRAMES {
            return Err(ConfigError::ValidationError(format!(
                "Le tampon de pré-déclenchement compte au plus {} images",
                MAX_PRETRIGGER_FRAMES
            )));
        }
        if self.detection.watch_again_minutes > 720 {
            return Err(ConfigError::ValidationError(
                "Le retour en surveillance doit être entre 0 (jamais) et 720 minutes".into(),
            ));
        }
        if self.power.idle_off_minutes != 0 && !(10..=1440).contains(&self.power.idle_off_minutes) {
            return Err(ConfigError::ValidationError(
                "L'extinction automatique doit être 0 (jamais) ou entre 10 et 1440 minutes".into(),
            ));
        }
        if !(5.0..=500.0).contains(&self.power.battery_wh) || !(1.0..=30.0).contains(&self.power.night_watts) {
            return Err(ConfigError::ValidationError(
                "La batterie doit être entre 5 et 500 Wh, la consommation entre 1 et 30 W".into(),
            ));
        }
        let h = &self.heat;
        if !(30.0..=80.0).contains(&h.warn_c) || !(30.0..=80.0).contains(&h.stop_c) || h.warn_c > h.slow_c || h.slow_c > h.stop_c {
            return Err(ConfigError::ValidationError(
                "Les températures du capteur doivent être entre 30 et 80 °C, dans l'ordre : prévenir, ralentir, arrêter".into(),
            ));
        }
        if let Some(ref l) = self.location {
            if !(-90.0..=90.0).contains(&l.latitude) || !(-180.0..=180.0).contains(&l.longitude) {
                return Err(ConfigError::ValidationError(
                    "Lieu : latitude entre -90 et 90°, longitude entre -180 et 180°".into(),
                ));
            }
            if l.name.chars().count() > 60 || l.name.chars().any(|c| c.is_control()) {
                return Err(ConfigError::ValidationError("Nom du lieu trop long ou invalide".into()));
            }
        }

        // ─── Capture ─────────────────────────────────────────
        if self.capture.watch_interval_secs < 5 {
            return Err(ConfigError::ValidationError(
                "L'intervalle d'observation doit être >= 5 secondes".into(),
            ));
        }
        if self.capture.capture_interval_secs as u64 > self.capture.watch_interval_secs {
            return Err(ConfigError::ValidationError(
                "L'intervalle de capture ne peut pas dépasser l'intervalle d'observation".into(),
            ));
        }
        if self.capture.foreground_secs != 0 && !(15..=120).contains(&self.capture.foreground_secs) {
            return Err(ConfigError::ValidationError("La pose longue du paysage doit durer entre 15 et 120 secondes (0 : aucune)".into()));
        }
        if self.capture.calm_secs > 60 {
            return Err(ConfigError::ValidationError("Sans aurore, l'écart entre deux photos doit être de 60 secondes au plus".into()));
        }
        if let Some(n) = self.capture.regular_secs {
            if !(8..=60).contains(&n) {
                return Err(ConfigError::ValidationError("Le rythme régulier doit être entre 8 et 60 secondes".into()));
            }
            if self.exposure.shutter_min_us > (n - REGULAR_MARGIN_SECS) as u64 * 1_000_000 {
                return Err(ConfigError::ValidationError(format!(
                    "Rythme d'une photo toutes les {} s : la pose minimale doit être de {} s au plus",
                    n, n - REGULAR_MARGIN_SECS
                )));
            }
        }
        if self.capture.denoise.stack_frames == 1 || self.capture.denoise.stack_frames > 16 {
            return Err(ConfigError::ValidationError(
                "L'empilement doit être désactivé (0) ou compter entre 2 et 16 images".into(),
            ));
        }
        if !ISP_DENOISE_MODES.contains(&self.capture.denoise.isp_denoise.as_str()) {
            return Err(ConfigError::ValidationError(format!(
                "Débruitage capteur inconnu (valeurs : {})",
                ISP_DENOISE_MODES.join(", ")
            )));
        }
        if !AWB_MODES.contains(&self.capture.awb.as_str()) {
            return Err(ConfigError::ValidationError(format!(
                "Balance des blancs inconnue (valeurs : {})",
                AWB_MODES.join(", ")
            )));
        }
        if self.capture.denoise.hot_pixel_threshold < 10 {
            return Err(ConfigError::ValidationError(
                "Le seuil des pixels chauds doit être d'au moins 10".into(),
            ));
        }
        if self.capture.focal_length_mm <= 0.0 {
            return Err(ConfigError::ValidationError(
                "La longueur focale doit être > 0 mm".into(),
            ));
        }
        if let Some(n) = self.capture.aperture {
            if !(0.7..=22.0).contains(&n) {
                return Err(ConfigError::ValidationError(
                    "L'ouverture de l'objectif doit être entre f/0.7 et f/22".into(),
                ));
            }
        }

        if let Some(hours) = self.time_range.duration_hours {
            if !(hours > 0.0 && hours <= 48.0) {
                return Err(ConfigError::ValidationError(
                    "La durée du minuteur doit être entre 0 et 48 heures".into(),
                ));
            }
        }

        // ─── Stockage ────────────────────────────────────────
        if self.storage.warning_percent > 100
            || self.storage.critical_percent >= self.storage.warning_percent
        {
            return Err(ConfigError::ValidationError(
                "Le seuil critique doit être inférieur au seuil d'alerte (≤ 100 %)".into(),
            ));
        }
        if !self.storage.mount_point.starts_with('/') && !self.storage.mount_point.starts_with('.') {
            return Err(ConfigError::ValidationError(
                "Le point de montage doit être un chemin".into(),
            ));
        }

        // ─── Réseau ──────────────────────────────────────────
        validate::validate_ssid(&self.network.ssid).map_err(ConfigError::ValidationError)?;
        validate::validate_wpa_passphrase(&self.network.password, MIN_WIFI_PASSWORD_LEN)
            .map_err(ConfigError::ValidationError)?;
        validate::validate_channel(self.network.channel).map_err(ConfigError::ValidationError)?;
        if !self.online_update.ssid.is_empty() {
            validate::validate_ssid(&self.online_update.ssid).map_err(ConfigError::ValidationError)?;
            validate::validate_wpa_passphrase(&self.online_update.password, 8).map_err(ConfigError::ValidationError)?;
        }

        // ─── Web ─────────────────────────────────────────────
        if self.web.port < 1024 {
            return Err(ConfigError::ValidationError(
                "Le port web doit être >= 1024 (ports < 1024 sont réservés au système)".into(),
            ));
        }

        Ok(())
    }

    /// Get the config file path (next to the executable or at a known location).
    pub fn default_path() -> PathBuf {
        PathBuf::from("config/aurion.json")
    }

    /// Get the presets directory path.
    pub fn presets_dir() -> PathBuf {
        PathBuf::from("config/presets")
    }
}

impl AppConfig {
    /// Longest exposure of the night (µs): the user maximum, shortened when
    /// a regular timelapse is chosen so that every photo fits its period.
    pub fn longest_shutter_us(&self) -> u64 {
        let max = self.exposure.shutter_max_us;
        self.capture.regular_secs.map_or(max, |n| {
            max.min(n.saturating_sub(REGULAR_MARGIN_SECS) as u64 * 1_000_000).max(self.exposure.shutter_min_us)
        })
    }

    /// Exposure settings with that longest exposure: night, preview and
    /// darks must all use the same.
    pub fn night_exposure(&self) -> ExposureConfig {
        ExposureConfig { shutter_max_us: self.longest_shutter_us(), ..self.exposure.clone() }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            exposure: ExposureConfig {
                iso_min: 100,
                iso_max: 3200,
                shutter_min_us: 1_000_000,
                shutter_max_us: 30_000_000,
                ev_step_max: 0.33,
                detect_alpha: 0.08,
                detect_rate_up: 0.15,
                detect_rate_down: 0.20,
                capture_alpha: 0.03,
                capture_rate_up: 0.03,
                capture_rate_down: 0.05,
                target_percentile: 0.80,
                target_brightness: 60.0,
                saturation_reject: 250.0,
                lock_in_run: false,
                aurora_priority: true,
            },
            detection: DetectionConfig {
                roi_top_percent: 65,
                green_threshold: 15.0,
                luminosity_threshold: 30.0,
                variation_threshold: 10.0,
                consecutive_required: 2,
                detection_capture_enabled: false, // SAFE by default
                area_min_percent: 1.0,
                hysteresis_on: 1.0,
                hysteresis_off: 0.7,
                red_threshold: 10.0,
                blue_threshold: 8.0,
                moon_mask_enabled: true,
                moon_luminance_threshold: 240.0,
                pretrigger_frames: default_pretrigger_frames(),
                watch_thumbnails: true,
                watch_again_minutes: default_watch_again(),
            },
            capture: CaptureConfig {
                watch_interval_secs: 60,
                preview_interval_secs: 30,
                output_format: OutputFormat::RawDng,
                focal_length_mm: DEFAULT_FOCAL_MM,
                aperture: None,
                capture_interval_secs: 0,
                regular_secs: None,
                calm_secs: default_calm_secs(),
                orientation: Orientation::default(),
                foreground_secs: default_foreground_secs(),
                denoise: DenoiseConfig::default(),
                awb: default_awb(),
                immediate: false,
                small_watch: false,
            },
            time_range: TimeRangeConfig {
                start: hm(21, 0),
                end: hm(6, 0),
                duration_hours: None,
                auto_twilight: false,
                nautical_start: false,
                sunrise_end: false,
            },
            storage: StorageConfig {
                mount_point: "/mnt/capture".into(),
                warning_percent: 15,
                critical_percent: 5,
            },
            network: NetworkConfig {
                ssid: "Aurion".into(),
                password: DEFAULT_WIFI_PASSWORD.into(),
                channel: 6,
            },
            web: WebConfig { port: 8080 },
            preset_name: "FullDark".into(),
            expedition: ExpeditionConfig::default(),
            online_update: OnlineUpdateConfig::default(),
            location: None,
            power: PowerConfig::default(),
            heat: HeatConfig::default(),
        }
    }
}

// ─── Built-in Presets ──────────────────────────────────────

impl AppConfig {
    pub fn preset_full_dark() -> Self {
        Self::default()
    }

    pub fn preset_semi_polluted() -> Self {
        let mut config = Self::default();
        config.exposure.iso_max = 1600;
        config.exposure.shutter_max_us = 15_000_000;
        config.detection.green_threshold = 20.0;
        config.detection.luminosity_threshold = 40.0;
        config.preset_name = "SemiPolluted".into();
        config
    }

    pub fn preset_moonlight() -> Self {
        let mut config = Self::default();
        config.exposure.iso_max = 800;
        config.exposure.shutter_max_us = 10_000_000;
        config.detection.green_threshold = 25.0;
        config.detection.luminosity_threshold = 50.0;
        config.detection.variation_threshold = 15.0;
        config.preset_name = "Moonlight".into();
        config
    }

    pub fn builtin_presets() -> Vec<Preset> {
        vec![
            Preset {
                name: "FullDark".into(),
                config: Self::preset_full_dark(),
                is_builtin: true,
            },
            Preset {
                name: "SemiPolluted".into(),
                config: Self::preset_semi_polluted(),
                is_builtin: true,
            },
            Preset {
                name: "Moonlight".into(),
                config: Self::preset_moonlight(),
                is_builtin: true,
            },
        ]
    }
}

// ─── Password reset from the USB key ──────────────────────

/// File that resets the Wi-Fi password when found at the root of the key.
pub const WIFI_RESET_FILE: &str = "aurion-reset-wifi.txt";

/// "Forgot the Wi-Fi password": if `aurion-reset-wifi.txt` is present at the
/// root of the capture drive, restore the factory password, rename the file
/// (`.done`) and return true. The caller saves the config.
pub fn apply_usb_wifi_reset(config: &mut AppConfig) -> bool {
    let path = Path::new(&config.storage.mount_point).join(WIFI_RESET_FILE);
    if !path.is_file() {
        return false;
    }
    config.network.password = DEFAULT_WIFI_PASSWORD.to_string();
    let _ = std::fs::rename(&path, path.with_extension("txt.done"));
    true
}

// ─── Settings kept on the USB key ──────────────────────────
//
// The SD card holds the system ("firmware": Raspberry Pi OS + Aurion); the
// USB key holds the photos and a copy of the settings. Flashing a new image
// on the SD card therefore loses nothing: at first start, Aurion finds its
// settings on the key.

/// Copy of the settings at the root of the capture drive.
pub const USB_SETTINGS_FILE: &str = "aurion-reglages.json";
/// Next to the config: the user has saved settings on this SD card.
const USER_SETTINGS_MARKER: &str = ".reglages-utilisateur";

impl AppConfig {
    /// Write the copy of the settings on the key (best effort: no key, no
    /// copy). The password of the phone hotspot is not copied: it is not
    /// the camera's own secret.
    pub fn save_usb_backup(&self) -> std::io::Result<()> {
        let mut copy = self.clone();
        copy.online_update = OnlineUpdateConfig::default();
        let json = serde_json::to_vec_pretty(&copy).map_err(std::io::Error::other)?;
        let mount = Path::new(&self.storage.mount_point);
        if !mount.is_dir() {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "clé absente"));
        }
        write_atomic(&mount.join(USB_SETTINGS_FILE), &json, 0o600)
    }
}

/// The user saved settings on this SD card (they win over the key copy).
pub fn mark_user_settings(config_file: &Path) {
    if let Some(dir) = config_file.parent() {
        let _ = write_atomic(&dir.join(USER_SETTINGS_MARKER), b"1", 0o600);
    }
}

/// Settings were saved on this SD card (normal boots): the hotspot can start
/// before the USB key is ready, nothing needs to be restored from it.
pub fn has_user_settings(config_file: &Path) -> bool {
    config_file.parent().map(|d| d.join(USER_SETTINGS_MARKER).exists()).unwrap_or(false)
}

/// Settings to restore from the key on a freshly flashed SD card: only when
/// nothing was ever saved on this card and the key holds a valid copy.
/// The local mount point is kept.
pub fn settings_from_usb(current: &AppConfig, config_file: &Path) -> Option<AppConfig> {
    let dir = config_file.parent()?;
    if dir.join(USER_SETTINGS_MARKER).exists() {
        return None;
    }
    let data = std::fs::read(Path::new(&current.storage.mount_point).join(USB_SETTINGS_FILE)).ok()?;
    let mut restored: AppConfig = serde_json::from_slice(&data).ok()?;
    restored.storage.mount_point = current.storage.mount_point.clone();
    restored.validate().ok()?;
    Some(restored)
}

// ─── Errors ────────────────────────────────────────────────

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("IO error: {0}")]
    IoError(String),
    #[error("Parse error: {0}")]
    ParseError(String),
    #[error("Serialize error: {0}")]
    SerializeError(String),
    #[error("Validation error: {0}")]
    ValidationError(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config_is_valid() {
        let config = AppConfig::default();
        assert!(config.validate().is_ok());
    }

    #[test]
    fn damaged_settings_come_back_from_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("aurion.json");
        assert!(AppConfig::load_or_recover(&file).1.is_none(), "first start");

        let mut mine = AppConfig::default();
        mine.network.password = "monmotdepasse".into();
        mine.save(&file).unwrap();
        mark_user_settings(&file);
        assert!(AppConfig::load_or_recover(&file).1.is_none());

        // Damaged, then lost
        for damage in [true, false] {
            if damage { std::fs::write(&file, b"{\"exposure\":").unwrap() } else { std::fs::remove_file(&file).unwrap() }
            let (config, message) = AppConfig::load_or_recover(&file);
            assert_eq!(config.network.password, "monmotdepasse");
            assert!(message.unwrap().contains("copie"));
            assert_eq!(AppConfig::load(&file).unwrap().network.password, "monmotdepasse", "back on the card");
        }

        // No copy either: the settings of the key may be restored
        std::fs::write(&file, b"").unwrap();
        std::fs::write(dir.path().join("aurion.json.bak"), b"").unwrap();
        assert!(AppConfig::load_or_recover(&file).1.unwrap().contains("clé USB"));
        assert!(!has_user_settings(&file));
    }

    #[test]
    fn test_invalid_iso_range() {
        let mut config = AppConfig::default();
        config.exposure.iso_min = 3200;
        config.exposure.iso_max = 100;
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_invalid_roi() {
        let mut config = AppConfig::default();
        config.detection.roi_top_percent = 20; // Below the 30% minimum
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_invalid_hysteresis() {
        let mut config = AppConfig::default();
        // hysteresis_off >= hysteresis_on → detection can never flip off
        config.detection.hysteresis_off = 0.8;
        config.detection.hysteresis_on = 0.5;
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_back_to_back_capture_is_the_default() {
        let config = AppConfig::default();
        assert_eq!(config.capture.capture_interval_secs, 0, "no pause: the exposure sets the pace");
        assert_eq!(config.capture.regular_secs, None);
        assert_eq!(config.capture.output_format, OutputFormat::RawDng, "RAW only by default");
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_serialization_roundtrip() {
        let config = AppConfig::default();
        let json = serde_json::to_string_pretty(&config).unwrap();
        let parsed: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.exposure.iso_min, config.exposure.iso_min);
        assert_eq!(parsed.preset_name, "FullDark");
    }

    #[test]
    fn test_builtin_presets() {
        let presets = AppConfig::builtin_presets();
        assert_eq!(presets.len(), 3);
        assert!(presets.iter().all(|p| p.is_builtin));
    }

    #[test]
    fn test_short_wifi_password() {
        let mut config = AppConfig::default();
        config.network.password = "court".into(); // 5 chars < 10
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_privileged_port() {
        let mut config = AppConfig::default();
        config.web.port = 80; // port privilégié
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_zero_focal_length() {
        let mut config = AppConfig::default();
        config.capture.focal_length_mm = 0.0;
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_ssid_injection_rejected() {
        let mut config = AppConfig::default();
        config.network.ssid = "Aurion\nwpa=0".into();
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_password_too_long_or_non_ascii() {
        let mut config = AppConfig::default();
        config.network.password = "x".repeat(64);
        assert!(config.validate().is_err());
        config.network.password = "motdepasseé1".into();
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_invalid_channel() {
        let mut config = AppConfig::default();
        config.network.channel = 0;
        assert!(config.validate().is_err());
        config.network.channel = 165;
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_storage_thresholds_order() {
        let mut config = AppConfig::default();
        config.storage.warning_percent = 5;
        config.storage.critical_percent = 10;
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_timer_bounds() {
        let mut config = AppConfig::default();
        config.time_range.duration_hours = Some(0.0);
        assert!(config.validate().is_err());
        config.time_range.duration_hours = Some(100.0);
        assert!(config.validate().is_err());
        config.time_range.duration_hours = Some(8.0);
        assert!(config.validate().is_ok());
    }

    #[test]
    fn empty_time_range_is_refused_unless_timer() {
        let mut config = AppConfig::default();
        config.time_range.duration_hours = None;
        config.time_range.end = config.time_range.start;
        assert!(config.validate_for_save().is_err(), "the night would never start");
        assert!(config.validate().is_ok(), "still loaded at boot (no fallback to the defaults)");
        config.time_range.duration_hours = Some(2.0);
        assert!(config.validate_for_save().is_ok(), "timer mode ignores the range");
    }

    #[test]
    fn test_all_builtin_presets_are_valid() {
        for preset in AppConfig::builtin_presets() {
            assert!(preset.config.validate().is_ok(), "preset {} invalide", preset.name);
        }
    }

    #[test]
    fn test_with_preset_keeps_machine_settings() {
        let mut current = AppConfig::default();
        current.network.password = "MonSuperMotDePasse".into();
        current.network.ssid = "Aurion-Nord".into();
        current.storage.mount_point = "/media/usb".into();
        let preset = AppConfig::preset_moonlight();
        let merged = current.with_preset(&preset, "Moonlight");
        assert_eq!(merged.network.password, "MonSuperMotDePasse");
        assert_eq!(merged.network.ssid, "Aurion-Nord");
        assert_eq!(merged.storage.mount_point, "/media/usb");
        assert_eq!(merged.exposure.iso_max, 800);
        assert_eq!(merged.preset_name, "Moonlight");
    }

    #[cfg(unix)] // rights of the file, as on the camera
    #[test]
    fn test_save_is_atomic_and_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/aurion.json");
        let config = AppConfig::default();
        config.save(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let loaded = AppConfig::load(&path).unwrap();
        assert_eq!(loaded.network.ssid, config.network.ssid);
        // No temporary file left behind
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn test_default_json_file_loads() {
        // Non-regression: the shipped config/default.json must stay loadable.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/default.json");
        let cfg = AppConfig::load(&path).expect("config/default.json doit être valide");
        assert_eq!(cfg.web.port, 8080);
    }

    #[test]
    fn test_denoise_validation() {
        let mut config = AppConfig::default();
        assert!(!config.capture.denoise.hot_pixels, "off by default (battery, sensor heat)");
        config.capture.awb = "rainbow".into();
        assert!(config.validate().is_err());
        config.capture.awb = "daylight".into();
        config.capture.denoise.stack_frames = 1;
        assert!(config.validate().is_err());
        config.capture.denoise.stack_frames = 17;
        assert!(config.validate().is_err());
        config.capture.denoise.stack_frames = 4;
        assert!(config.validate().is_ok());
        config.capture.denoise.isp_denoise = "magic; rm -rf /".into();
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_usb_wifi_reset() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.storage.mount_point = dir.path().to_string_lossy().to_string();
        config.network.password = "MotDePasseOublie".into();
        assert!(!apply_usb_wifi_reset(&mut config), "no file, no reset");
        std::fs::write(dir.path().join(WIFI_RESET_FILE), b"").unwrap();
        assert!(apply_usb_wifi_reset(&mut config));
        assert_eq!(config.network.password, DEFAULT_WIFI_PASSWORD);
        assert!(!dir.path().join(WIFI_RESET_FILE).exists(), "file consumed");
        assert!(dir.path().join("aurion-reset-wifi.txt.done").exists());
        assert!(!apply_usb_wifi_reset(&mut config), "only once");
    }

    #[test]
    fn settings_survive_a_new_sd_card() {
        let key = tempfile::tempdir().unwrap();
        let sd1 = tempfile::tempdir().unwrap();
        let mut c = AppConfig::default();
        c.storage.mount_point = key.path().to_string_lossy().to_string();
        c.network.password = "MonMotDePasse2026".into();
        c.expedition.enabled = true;
        c.online_update = OnlineUpdateConfig { ssid: "Tel".into(), password: "secretdutel".into() };
        c.save_usb_backup().unwrap();
        let copy = std::fs::read_to_string(key.path().join(USB_SETTINGS_FILE)).unwrap();
        assert!(!copy.contains("secretdutel"), "the phone hotspot password stays on the SD card");

        // New SD card (factory settings, nothing saved yet): restored
        let mut fresh = AppConfig::default();
        fresh.storage.mount_point = c.storage.mount_point.clone();
        let cfg_file = sd1.path().join("aurion.json");
        let r = settings_from_usb(&fresh, &cfg_file).expect("restored");
        assert_eq!(r.network.password, "MonMotDePasse2026");
        assert!(r.expedition.enabled);
        // Once the user saved on this card, the card wins
        mark_user_settings(&cfg_file);
        assert!(settings_from_usb(&fresh, &cfg_file).is_none());
        // No key or a broken copy: nothing
        let sd2 = tempfile::tempdir().unwrap();
        std::fs::write(key.path().join(USB_SETTINGS_FILE), b"{broken").unwrap();
        assert!(settings_from_usb(&fresh, &sd2.path().join("aurion.json")).is_none());
    }

    #[test]
    fn test_capture_interval_exceeds_watch() {
        let mut config = AppConfig::default();
        config.capture.watch_interval_secs = 10;
        config.capture.capture_interval_secs = 15; // > watch_interval
        assert!(config.validate().is_err());
    }

    #[test]
    fn regular_timelapse_shortens_the_exposure_to_fit() {
        let mut c = AppConfig::default();
        assert_eq!(c.longest_shutter_us(), 30_000_000, "off: the user maximum");
        assert!(!serde_json::to_string(&c).unwrap().contains("regular_secs"), "older files keep their format");
        c.capture.regular_secs = Some(12);
        c.validate().unwrap();
        assert_eq!(c.longest_shutter_us(), 9_000_000);
        assert_eq!(c.night_exposure().shutter_max_us, 9_000_000);
        assert_eq!(c.capture.period_secs(11.0), 12.0);
        c.exposure.shutter_max_us = 4_000_000;
        assert_eq!(c.longest_shutter_us(), 4_000_000, "a shorter user maximum stays");
        c.exposure.shutter_max_us = 30_000_000;
        c.exposure.shutter_min_us = 10_000_000;
        assert!(c.validate().is_err(), "the shortest exposure must fit");
        c.exposure.shutter_min_us = 1_000_000;
        c.capture.regular_secs = Some(5);
        assert!(c.validate().is_err());
    }
}
