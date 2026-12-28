use async_trait::async_trait;
use tracing::{info, error, warn};
use tokio::process::Command;
use tokio::time::{timeout, Duration};

use crate::core::models::{CaptureFormat, CaptureFrame, ExposureSettings, FrameMetadata};
use crate::adapters::zwo_session::{Request, ZwoSession};
use crate::ports::camera::{CameraError, CameraPort, Pace};

/// Raspberry Pi camera adapter using rpicam-still, or `aurion zwo-still` when
/// a ZWO USB camera is plugged in (see [`crate::camera`]).
/// Uses async tokio::process::Command so captures never block the Tokio runtime.
///
/// Requires: rpicam-apps installed on the Pi.
pub struct CameraRpi {
    /// Whether the camera has been detected
    connected: bool,
    /// `rpicam-still --denoise` mode (ISP noise reduction)
    isp_denoise: String,
    /// `rpicam-still --awb` mode
    awb: String,
    /// `rpicam-still --immediate` (experimental)
    immediate: bool,
    /// Watch frames at half size (experimental). Switched off for the rest
    /// of the night when the camera refuses it.
    small_watch: std::sync::atomic::AtomicBool,
    pace: std::sync::Mutex<Pace>,
    /// ZWO camera kept open between back to back photos.
    zwo: tokio::sync::Mutex<ZwoSession>,
    /// Photos of the ZWO camera failed in a row.
    zwo_failures: std::sync::atomic::AtomicU32,
}

/// The USB link of a ZWO camera is reset every so many failures in a row.
const RESET_EVERY: u32 = 3;

/// Age above which a photo taken ahead no longer shows the sky of now.
const MAX_PHOTO_AGE: Duration = Duration::from_secs(10);

/// Half the sensor in each direction, read in full then reduced by the ISP:
/// same field of view, same metering, 4 times less to encode.
fn watch_size(s: &crate::camera::Sensor) -> [String; 6] {
    ["--mode".into(), s.full_mode(), "--width".into(), (s.width / 2).to_string(), "--height".into(), (s.height / 2).to_string()]
}

/// Width used when a capture has no EXIF thumbnail and must be decoded.
const ANALYSIS_MAX_WIDTH: u32 = 640;

impl Default for CameraRpi {
    fn default() -> Self {
        Self::new()
    }
}

impl CameraRpi {
    pub fn new() -> Self {
        // Synchronous check at startup only (before the async runtime is in full use)
        let connected = std::process::Command::new("rpicam-still")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);

        if connected {
            info!("CameraRpi: rpicam-still detected");
        } else {
            error!("CameraRpi: rpicam-still NOT found: only a USB camera can work");
        }

        Self { connected, isp_denoise: "cdn_hq".into(), awb: "daylight".into(), immediate: false, small_watch: false.into(), pace: Default::default(), zwo: Default::default(), zwo_failures: 0.into() }
    }

    /// Choose the white balance mode (validated by the config).
    pub fn with_awb(mut self, mode: &str) -> Self {
        if crate::core::config::AWB_MODES.contains(&mode) {
            self.awb = mode.to_string();
        }
        self
    }

    /// Capture without preview phase (experimental, see `CaptureConfig::immediate`).
    pub fn with_immediate(mut self, on: bool) -> Self {
        self.immediate = on;
        self
    }

    /// Smaller watch frames (experimental, see `CaptureConfig::small_watch`).
    pub fn with_small_watch(self, on: bool) -> Self {
        self.small_watch.store(on, std::sync::atomic::Ordering::Relaxed);
        self
    }

    /// Choose the ISP denoise mode (validated by the config).
    pub fn with_isp_denoise(mut self, mode: &str) -> Self {
        if crate::core::config::ISP_DENOISE_MODES.contains(&mode) {
            self.isp_denoise = mode.to_string();
        }
        self
    }

    fn build_capture_command(
        &self,
        exposure: &ExposureSettings,
        output_path: &str,
        raw: bool,
        metadata_path: &std::path::Path,
    ) -> Command {
        let (program, first) = crate::camera::still_program();
        let mut cmd = Command::new(program);
        cmd.args(first);
        cmd.arg("--nopreview");
        cmd.arg("-o").arg(output_path);
        // Values really applied (exposure, gains) and sensor temperature
        cmd.arg("--metadata").arg(metadata_path);
        cmd.arg("--metadata-format").arg("json");

        // Exposure settings
        let shutter_us = exposure.shutter_us;
        cmd.arg("--shutter").arg(shutter_us.to_string());

        // ISO → analogue gain (ISO 100 = gain 1.0, ISO 800 = gain 8.0)
        cmd.arg("--gain").arg(crate::core::exposure::rpicam_gain(exposure.iso));

        // Fixed white balance by default: same colours on every frame
        cmd.arg("--awb").arg(&self.awb);
        cmd.arg("--ev").arg("0");

        // Colour noise reduction of the ISP (applies to the JPEG, not to the DNG)
        cmd.arg("--denoise").arg(&self.isp_denoise);
        // Small JPEG embedded in the EXIF block: analysed instead of the
        // 12 MP image (≈150× less CPU per frame, i.e. battery life)
        cmd.arg("--thumb").arg("320:240:90");

        if raw {
            cmd.arg("--raw").args(crate::camera::raw_options());
        }

        if self.immediate {
            cmd.arg("--immediate");
        } else {
            // Minimal warmup time (ms) — just enough for the ISP pipeline
            cmd.arg("-t").arg("100");
        }

        cmd
    }

    /// Count the failures in a row of a ZWO camera, and reset its USB link
    /// when it seems stuck.
    async fn watch_zwo<T>(&self, result: Result<T, CameraError>) -> Result<T, CameraError> {
        use std::sync::atomic::Ordering::Relaxed;
        if result.is_ok() {
            self.zwo_failures.store(0, Relaxed);
        } else if crate::camera::is_zwo() && (self.zwo_failures.fetch_add(1, Relaxed) + 1).is_multiple_of(RESET_EVERY) {
            self.zwo.lock().await.close().await;
            match crate::camera::reset_zwo().await {
                Ok(()) => warn!("CameraRpi: USB camera reset after {} failures", RESET_EVERY),
                Err(e) => warn!("CameraRpi: USB camera not reset: {}", e),
            }
        }
        result
    }

    /// ZWO camera and photos back to back: take this one with the camera kept
    /// open, and return the options that develop it. Empty otherwise.
    async fn shoot_ahead(&self, exposure: &ExposureSettings, output: &std::path::Path) -> Result<Vec<String>, CameraError> {
        let pace = *self.pace.lock().unwrap();
        if !crate::camera::is_zwo() {
            return Ok(Vec::new());
        }
        let mut args: Vec<String> = Vec::new();
        if pace.back_to_back {
            let frame = output.with_extension("asi.raw");
            let gain: f64 = crate::core::exposure::rpicam_gain(exposure.iso).parse().unwrap_or(1.0);
            let bias = crate::cli::zwo_still::wants_black(std::path::Path::new("/tmp"), gain);
            let request = Request { exposure_us: exposure.shutter_us, gain, out: &frame, bias, max_age: MAX_PHOTO_AGE };
            let timeout = Duration::from_secs(Self::capture_timeout_secs(exposure));
            let failed = |e: String| CameraError::CaptureFailed(format!("zwo-still failed: {}", crate::core::camera_info::explain(&e)));
            let report = self.zwo.lock().await.shoot(&request, timeout).await.map_err(failed)?;
            let report_file = output.with_extension("asi.json");
            std::fs::write(&report_file, report).map_err(|e| failed(e.to_string()))?;
            args.extend(["--frame".into(), frame.to_string_lossy().into(), "--report".into(), report_file.to_string_lossy().into()]);
        }
        if pace.small_jpg {
            args.extend(["--width".into(), "1920".into()]);
        }
        if let Some(um) = pace.focal_um {
            args.extend(["--focal-um".into(), um.to_string()]);
        }
        Ok(args)
    }

    /// For the messages (`core::camera_info` reads them).
    fn program_name() -> &'static str {
        if crate::camera::is_zwo() { "zwo-still" } else { "rpicam-still" }
    }

    /// Compute a safe async timeout. With long exposures libcamera needs
    /// several frames of the requested duration before the capture, so
    /// allow three times the shutter time plus 20 s of headroom.
    fn capture_timeout_secs(exposure: &ExposureSettings) -> u64 {
        let shutter_secs = exposure.shutter_us.div_ceil(1_000_000);
        shutter_secs * 3 + 20
    }

    /// Metadata file of the current capture (removed before each capture).
    fn metadata_path() -> std::path::PathBuf {
        std::path::Path::new("/tmp").join(format!("aurion_{}_metadata.json", std::process::id()))
    }

    /// Requested settings plus what the camera reported. A missing or
    /// unreadable metadata file only leaves the reported fields empty.
    fn frame_metadata(exposure: &ExposureSettings) -> FrameMetadata {
        let reported = crate::core::rpicam_metadata::read(&Self::metadata_path());
        if reported.is_empty() {
            warn!("CameraRpi: no camera metadata for this frame");
        }
        FrameMetadata::requested(exposure).with_reported(reported)
    }

    /// One JPEG, with these extra `rpicam-still` arguments.
    async fn take_jpg(&self, exposure: &ExposureSettings, extra: &[&str]) -> Result<CaptureFrame, CameraError> {
        self.watch_zwo(self.try_jpg(exposure, extra).await).await
    }

    async fn try_jpg(&self, exposure: &ExposureSettings, extra: &[&str]) -> Result<CaptureFrame, CameraError> {
        if !self.is_connected() {
            return Err(CameraError::NotConnected);
        }

        // Always use /tmp for intermediate work files — NOT the USB mount point.
        // The USB is slow and may not be writable during early boot. The orchestrator
        // calls storage.save_file() separately to persist the final output.
        let pid = std::process::id();
        let tmp_path = std::path::Path::new("/tmp").join(format!("aurion_{}_capture.jpg", pid));
        let tmp_path_str = tmp_path.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&tmp_path); // never re-read a previous frame
        let _ = std::fs::remove_file(Self::metadata_path());

        let ahead = self.shoot_ahead(exposure, &tmp_path).await?;
        let timeout_secs = Self::capture_timeout_secs(exposure);
        let output = timeout(
            Duration::from_secs(timeout_secs),
            self.build_capture_command(exposure, &tmp_path_str, false, &Self::metadata_path()).args(ahead).args(extra).kill_on_drop(true).output(),
        )
        .await
        .map_err(|_| CameraError::CaptureFailed(crate::core::camera_info::explain(&format!("{} timeout after {}s", Self::program_name(), timeout_secs))))?
        .map_err(|e| CameraError::CaptureFailed(e.to_string()))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(CameraError::CaptureFailed(format!(
                "{} failed: {}",
                Self::program_name(),
                crate::core::camera_info::explain(&stderr)
            )));
        }

        let data = std::fs::read(&tmp_path)
            .map_err(|e| CameraError::CaptureFailed(format!("JPG read failed from {:?}: {}", tmp_path, e)))?;

        let (rgb, w, h, from_thumb) = crate::core::jpeg::decode_for_analysis(&data, ANALYSIS_MAX_WIDTH)
            .ok_or_else(|| CameraError::CaptureFailed("JPEG illisible".into()))?;
        info!("CameraRpi: captured JPG ({} bytes), analysis {}x{}{}", data.len(), w, h,
            if from_thumb { " (EXIF thumbnail)" } else { "" });

        Ok(CaptureFrame {
            data: rgb,
            width: w,
            height: h,
            format: CaptureFormat::Jpg,
            metadata: Self::frame_metadata(exposure),
            raw_bytes: data, // original JPEG bytes — used for lossless save
        })
    }

    async fn try_raw(&self, exposure: &ExposureSettings) -> Result<CaptureFrame, CameraError> {
        if !self.is_connected() {
            return Err(CameraError::NotConnected);
        }

        // Always use /tmp for intermediate work files.
        let pid = std::process::id();
        let tmp_jpg = std::path::Path::new("/tmp").join(format!("aurion_{}_raw.jpg", pid));
        let tmp_dng = std::path::Path::new("/tmp").join(format!("aurion_{}_raw.dng", pid));
        let tmp_jpg_str = tmp_jpg.to_string_lossy().to_string();
        // Never re-read the files of a previous frame if this capture fails.
        let _ = std::fs::remove_file(&tmp_jpg);
        let _ = std::fs::remove_file(&tmp_dng);
        let _ = std::fs::remove_file(Self::metadata_path());

        let ahead = self.shoot_ahead(exposure, &tmp_jpg).await?;
        let timeout_secs = Self::capture_timeout_secs(exposure);

        // rpicam-still --raw produces a DNG alongside the JPG
        let output = timeout(
            Duration::from_secs(timeout_secs),
            self.build_capture_command(exposure, &tmp_jpg_str, true, &Self::metadata_path()).args(ahead).kill_on_drop(true).output(),
        )
        .await
        .map_err(|_| CameraError::CaptureFailed(crate::core::camera_info::explain(&format!("{} RAW timeout after {}s", Self::program_name(), timeout_secs))))?
        .map_err(|e| CameraError::CaptureFailed(e.to_string()))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(CameraError::CaptureFailed(format!(
                "{} raw failed: {}",
                Self::program_name(),
                crate::core::camera_info::explain(&stderr)
            )));
        }

        // Read the DNG file
        let dng_data = std::fs::read(&tmp_dng)
            .map_err(|e| CameraError::CaptureFailed(format!("DNG read failed from {:?}: {}", tmp_dng, e)))?;

        info!("CameraRpi: captured RAW DNG ({} bytes)", dng_data.len());

        // No pixel decoding here: the DNG is saved as is, analysis uses the JPG.
        Ok(CaptureFrame {
            data: Vec::new(),
            width: 0,
            height: 0,
            format: CaptureFormat::RawDng,
            metadata: Self::frame_metadata(exposure),
            raw_bytes: dng_data, // original DNG bytes — used for lossless save
        })
    }
}

#[async_trait]
impl CameraPort for CameraRpi {
    async fn set_pace(&self, pace: Pace) {
        *self.pace.lock().unwrap() = pace;
        if !pace.back_to_back {
            self.zwo.lock().await.close().await;
        }
    }

    async fn capture_jpg(&self, exposure: &ExposureSettings, _tmp_dir: &std::path::Path) -> Result<CaptureFrame, CameraError> {
        self.take_jpg(exposure, &[]).await
    }

    async fn capture_watch(&self, exposure: &ExposureSettings, tmp_dir: &std::path::Path) -> Result<CaptureFrame, CameraError> {
        use std::sync::atomic::Ordering::Relaxed;
        if self.small_watch.load(Relaxed) {
            match self.take_jpg(exposure, &watch_size(crate::camera::sensor()).each_ref().map(String::as_str)).await {
                Ok(frame) => return Ok(frame),
                Err(e) => {
                    warn!("CameraRpi: small watch frame refused, back to full size: {}", e);
                    self.small_watch.store(false, Relaxed);
                }
            }
        }
        self.capture_jpg(exposure, tmp_dir).await
    }

    async fn capture_raw(&self, exposure: &ExposureSettings, _tmp_dir: &std::path::Path) -> Result<CaptureFrame, CameraError> {
        self.watch_zwo(self.try_raw(exposure).await).await
    }

    async fn capture_raw_and_jpg(
        &self,
        exposure: &ExposureSettings,
        _tmp_dir: &std::path::Path,
    ) -> Result<(CaptureFrame, CaptureFrame), CameraError> {
        // Single capture: raw() produces both DNG + JPG in one rpicam-still call
        // Pass /tmp explicitly — capture_raw ignores its _tmp_dir anyway
        let tmp = std::path::Path::new("/tmp");
        let raw = self.capture_raw(exposure, tmp).await?;

        // The JPG was produced alongside the DNG by rpicam-still --raw
        let pid = std::process::id();
        let tmp_jpg = std::path::Path::new("/tmp").join(format!("aurion_{}_raw.jpg", pid));
        let jpg_data = std::fs::read(&tmp_jpg)
            .map_err(|e| CameraError::CaptureFailed(format!("JPG read failed from {:?}: {}", tmp_jpg, e)))?;

        let (rgb, w, h, _) = crate::core::jpeg::decode_for_analysis(&jpg_data, ANALYSIS_MAX_WIDTH)
            .ok_or_else(|| CameraError::CaptureFailed("JPEG illisible".into()))?;

        let jpg = CaptureFrame {
            data: rgb,
            width: w,
            height: h,
            format: CaptureFormat::Jpg,
            metadata: raw.metadata.clone(),
            raw_bytes: jpg_data, // original JPEG bytes — used for lossless save
        };

        Ok((raw, jpg))
    }

    fn is_connected(&self) -> bool {
        self.connected || crate::camera::is_zwo()
    }
}
