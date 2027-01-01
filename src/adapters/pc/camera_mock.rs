use async_trait::async_trait;
use std::sync::Mutex;
use std::path::PathBuf;
use tracing::info;

use crate::core::models::{CaptureFormat, CaptureFrame, ExposureSettings, FrameMetadata};
use crate::ports::camera::{CameraError, CameraPort};

/// Sky simulated by the synthetic frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkyPattern {
    /// Aurora on frames where `index % 5 >= 3` (two consecutive hits every 5 frames).
    Intermittent,
    /// Always a dark sky, never an aurora.
    Dark,
    /// Aurora on every frame.
    Aurora,
    /// Aurora on camera frames `from..to` only (one aurora episode).
    Burst { from: usize, to: usize },
    /// Bright twilight sky, purple under a daylight white balance (red and
    /// blue above the green): looks violet to the colour rules, no aurora.
    Twilight,
    /// Faint aurora low on the horizon: grey sky (luminance 40) with a band
    /// of green dominance 20 on the lowest 20 % of the 65 % sky zone.
    LowBand,
    /// Dusk: grey sky whose brightness follows the exposure (linear sensor,
    /// sRGB JPEG) and a light that halves every `halving_secs` from the
    /// first capture, then stays constant after `dark_after_secs`.
    Dusk { halving_secs: u64, dark_after_secs: u64 },
}

/// Linear light of the [`SkyPattern::Dusk`] sky at the first capture, per
/// unit of ISO × exposure (ISO × µs / 10⁹): ISO 100 at 1 s gives 0.0225 at
/// first, about the target of the metering (60 in sRGB) at twice that.
pub const DUSK_START_LIGHT: f64 = 0.0225;

/// PC mock camera: reads JPG files from a test data directory.
/// Cycles through files in order to simulate a sequence of captures.
/// Without test files, generates synthetic frames following a [`SkyPattern`].
pub struct CameraMock {
    test_dir: PathBuf,
    frame_index: Mutex<usize>,
    connected: bool,
    pattern: SkyPattern,
    /// Number of upcoming captures that must fail (failure injection).
    failures_left: Mutex<u32>,
    /// Total number of capture attempts.
    attempts: Mutex<u32>,
    /// Produce Pi-like captures: full-resolution JPEG (with hot pixels) in
    /// `raw_bytes` + EXIF thumbnail used for analysis.
    jpeg_output: bool,
    /// Each capture lasts its exposure time (virtual time in tests).
    real_exposure: bool,
    /// RAW captures requested (shared with the test).
    raw_calls: std::sync::Arc<std::sync::atomic::AtomicU32>,
    /// RAW captures are real (small) DNG files instead of the RGB pixels.
    dng_output: bool,
    /// Camera metadata reported with every frame (sensor temperature).
    reported_temp_c: Option<f64>,
    /// Time of the first capture (dusk pattern).
    first_capture: Mutex<Option<tokio::time::Instant>>,
}

/// Size of the full-resolution JPEG produced in `jpeg_output` mode.
const MOCK_FULL_W: u32 = 1280;
const MOCK_FULL_H: u32 = 960;
/// Hot pixels added to each full-resolution mock capture.
pub const MOCK_HOT_PIXELS: usize = 50;

impl CameraMock {
    pub fn new(test_dir: PathBuf) -> Self {
        Self {
            test_dir,
            frame_index: Mutex::new(0),
            connected: true,
            pattern: SkyPattern::Intermittent,
            failures_left: Mutex::new(0),
            attempts: Mutex::new(0),
            jpeg_output: false,
            real_exposure: false,
            raw_calls: Default::default(),
            dng_output: false,
            reported_temp_c: None,
            first_capture: Mutex::new(None),
        }
    }

    /// RAW captures are readable DNG files (CFA mosaic built from the
    /// synthetic frame, 12-bit values, black level 256), like rpicam-still.
    pub fn with_dng_output(mut self) -> Self {
        self.dng_output = true;
        self
    }

    /// Every frame reports camera metadata, like `rpicam-still --metadata`:
    /// exposure and gains as requested, this sensor temperature.
    pub fn with_reported_metadata(mut self, sensor_temp_c: f64) -> Self {
        self.reported_temp_c = Some(sensor_temp_c);
        self
    }

    fn frame_metadata(&self, exposure: &ExposureSettings) -> FrameMetadata {
        let m = FrameMetadata::requested(exposure);
        match self.reported_temp_c {
            None => m,
            Some(t) => m.with_reported(crate::core::rpicam_metadata::RpicamMetadata {
                exposure_time_us: Some(exposure.shutter_us),
                analogue_gain: Some(exposure.iso as f64 / 100.0),
                digital_gain: Some(1.0),
                sensor_temp_c: Some(t),
                retaken: None,
            }),
        }
    }

    /// RGGB mosaic of an RGB frame as a DNG.
    fn synthetic_dng(frame: &CaptureFrame) -> Vec<u8> {
        let (w, h) = (frame.width, frame.height);
        let px: Vec<u16> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let c = match (y % 2, x % 2) {
                    (0, 0) => 0,
                    (1, 1) => 2,
                    _ => 1,
                };
                256 + frame.data[(i * 3 + c) as usize] as u16 * 14
            })
            .collect();
        let exif = Self::exif(frame);
        let camera = crate::core::dng::DngCamera {
            make: exif.make,
            model: exif.model,
            date_time: exif.date_time,
            utc_offset: "+01:00".into(),
            exposure_us: exif.exposure_us,
            iso: exif.iso,
            color_matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            neutral: [1.0; 3],
            focal_mm: None,
            pixel_um: None,
        };
        let mut dng = Vec::new();
        crate::core::dng::write_dng(&mut dng, w, h, &px, &crate::core::dng::DngLayout::default(), Some(&camera)).expect("write to memory");
        dng
    }

    /// Captures take their exposure time, like the real sensor.
    pub fn with_real_exposure(mut self) -> Self {
        self.real_exposure = true;
        self
    }

    /// Counter of RAW captures (clone it before handing the camera over).
    pub fn raw_calls(&self) -> std::sync::Arc<std::sync::atomic::AtomicU32> {
        self.raw_calls.clone()
    }

    /// Produce captures like `rpicam-still` (see [`CameraMock::jpeg_output`]).
    pub fn with_jpeg_output(mut self) -> Self {
        self.jpeg_output = true;
        self
    }

    /// What the camera writes in its photos: maker, model, exposure.
    fn exif(frame: &CaptureFrame) -> crate::core::jpeg::ExifPhoto {
        crate::core::jpeg::ExifPhoto {
            make: "ZWO".into(),
            model: "ZWO ASI294MC".into(),
            date_time: "2026:01:15 21:00:00".into(),
            exposure_us: frame.metadata.shutter_us,
            iso: frame.metadata.iso,
        }
    }

    /// Turn a 320×240 synthetic frame into a Pi-like capture.
    fn to_pi_capture(&self, mut frame: CaptureFrame, index: usize) -> CaptureFrame {
        use crate::core::jpeg;
        let small = image::RgbImage::from_raw(frame.width, frame.height, frame.data.clone())
            .expect("synthetic frame size");
        let mut full = image::imageops::resize(&small, MOCK_FULL_W, MOCK_FULL_H, image::imageops::FilterType::Triangle);
        // Hot pixels: same sensor positions on every frame
        let mut rng = crate::core::denoise::XorShift::new(42);
        for _ in 0..MOCK_HOT_PIXELS {
            let x = 4 + rng.next_u32() % (MOCK_FULL_W - 8);
            let y = 4 + rng.next_u32() % (MOCK_FULL_H - 8);
            full.put_pixel(x, y, image::Rgb([255, 255, 255]));
        }
        let _ = index;
        let full_jpeg = crate::core::orchestrator::encode_jpeg(full.as_raw(), MOCK_FULL_W, MOCK_FULL_H).expect("encode");
        let thumb = crate::core::orchestrator::encode_jpeg(&frame.data, frame.width, frame.height).expect("encode");
        frame.raw_bytes = jpeg::insert_segment(&full_jpeg, &jpeg::build_exif(&Self::exif(&frame), Some(&thumb)));
        let (rgb, w, h, _) = jpeg::decode_for_analysis(&frame.raw_bytes, 640).expect("decode");
        frame.data = rgb;
        frame.width = w;
        frame.height = h;
        frame
    }

    /// Create a mock that generates synthetic frames (no test data needed).
    pub fn synthetic() -> Self {
        Self::new(PathBuf::from("testdata/watch_sequences"))
    }

    /// Synthetic frames following `pattern` (ignores test data files).
    pub fn with_pattern(pattern: SkyPattern) -> Self {
        let mut cam = Self::new(PathBuf::from("/nonexistent/aurion-testdata"));
        cam.pattern = pattern;
        cam
    }

    /// Make the next `n` captures fail.
    pub fn fail_next(self, n: u32) -> Self {
        *self.failures_left.lock().unwrap() = n;
        self
    }

    /// A camera that is not plugged in.
    pub fn disconnected() -> Self {
        let mut cam = Self::with_pattern(SkyPattern::Dark);
        cam.connected = false;
        cam
    }

    /// Number of capture attempts so far (successful or not).
    pub fn attempts(&self) -> u32 {
        *self.attempts.lock().unwrap()
    }

    fn generate_synthetic_frame(
        &self,
        exposure: &ExposureSettings,
        index: usize,
    ) -> CaptureFrame {
        // Generate a 320x240 synthetic image
        let width = 320u32;
        let height = 240u32;
        let mut data = Vec::with_capacity((width * height * 3) as usize);

        if let SkyPattern::Dusk { halving_secs, dark_after_secs } = self.pattern {
            let first = *self.first_capture.lock().unwrap().get_or_insert_with(tokio::time::Instant::now);
            let t = tokio::time::Instant::now().duration_since(first).as_secs().min(dark_after_secs) as f64;
            let sky = DUSK_START_LIGHT * 0.5f64.powf(t / halving_secs.max(1) as f64);
            let c = (sky * exposure.iso as f64 * exposure.shutter_us as f64 / 1e9).clamp(0.0, 1.0);
            let srgb = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
            let v = (srgb * 255.0).round() as u8;
            data.resize((width * height * 3) as usize, v);
            return CaptureFrame {
                data,
                width,
                height,
                format: CaptureFormat::Jpg,
                metadata: self.frame_metadata(exposure),
                raw_bytes: vec![],
            };
        }
        match self.pattern {
            SkyPattern::Twilight | SkyPattern::LowBand => {
                for y in 0..height {
                    let f = y as f64 / height as f64;
                    let px: [u8; 3] = match self.pattern {
                        SkyPattern::Twilight => [90, 60, 110],
                        _ if (0.52..0.65).contains(&f) => [30, 50, 30],
                        _ if f >= 0.65 => [12, 12, 12], // ground
                        _ => [40, 40, 40],
                    };
                    for _ in 0..width {
                        data.extend_from_slice(&px);
                    }
                }
                return CaptureFrame {
                    data,
                    width,
                    height,
                    format: CaptureFormat::Jpg,
                    metadata: self.frame_metadata(exposure),
                    raw_bytes: vec![],
                };
            }
            _ => {}
        }

        for y in 0..height {
            for x in 0..width {
                // Base: dark sky with slight gradient
                let base = 5u8;
                let gradient = (y as f64 / height as f64 * 10.0) as u8;

                let is_aurora_frame = match self.pattern {
                    SkyPattern::Intermittent => index % 5 >= 3,
                    SkyPattern::Dark => false,
                    SkyPattern::Aurora => true,
                    SkyPattern::Burst { from, to } => (from..to).contains(&index),
                    SkyPattern::Twilight | SkyPattern::LowBand | SkyPattern::Dusk { .. } => false,
                };

                if is_aurora_frame && y < height * 65 / 100 {
                    // Green aurora glow in top 65%
                    let intensity = (1.0 - (y as f64 / (height as f64 * 0.65))) * 80.0;
                    let wave = ((x as f64 / 20.0 + index as f64).sin() * 20.0) as u8;
                    data.push(base + (intensity * 0.3) as u8); // R
                    data.push(base + intensity as u8 + wave);   // G
                    data.push(base + (intensity * 0.4) as u8); // B
                } else {
                    // Dark sky / ground
                    data.push(base + gradient);
                    data.push(base + gradient);
                    data.push(base + gradient);
                }
            }
        }

        CaptureFrame {
            data,
            width,
            height,
            format: CaptureFormat::Jpg,
            metadata: self.frame_metadata(exposure),
            raw_bytes: vec![],
        }
    }

    fn next_index(&self) -> usize {
        let mut idx = self.frame_index.lock().unwrap();
        let current = *idx;
        *idx += 1;
        current
    }
}

#[async_trait]
impl CameraPort for CameraMock {
    async fn capture_jpg(&self, exposure: &ExposureSettings, _tmp_dir: &std::path::Path) -> Result<CaptureFrame, CameraError> {
        *self.attempts.lock().unwrap() += 1;
        if !self.connected {
            return Err(CameraError::NotConnected);
        }
        {
            let mut left = self.failures_left.lock().unwrap();
            if *left > 0 {
                *left -= 1;
                return Err(CameraError::CaptureFailed("injected failure".into()));
            }
        }

        let index = self.next_index();
        if self.real_exposure {
            tokio::time::sleep(std::time::Duration::from_micros(exposure.shutter_us)).await;
        }

        // Try to read from test data files
        let files: Vec<PathBuf> = std::fs::read_dir(&self.test_dir)
            .ok()
            .map(|entries| {
                let mut files: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| {
                        p.extension()
                            .map(|e| e == "jpg" || e == "jpeg" || e == "png")
                            .unwrap_or(false)
                    })
                    .collect();
                files.sort();
                files
            })
            .unwrap_or_default();

        if !files.is_empty() {
            let file_path = &files[index % files.len()];
            info!("CameraMock: reading {}", file_path.display());

            let img = image::open(file_path).map_err(|e| CameraError::CaptureFailed(e.to_string()))?;
            let rgb = img.to_rgb8();
            let (w, h) = rgb.dimensions();

            Ok(CaptureFrame {
                data: rgb.into_raw(),
                width: w,
                height: h,
                format: CaptureFormat::Jpg,
                metadata: self.frame_metadata(exposure),
                raw_bytes: vec![],
            })
        } else {
            // No test data: use synthetic frame
            info!("CameraMock: generating synthetic frame #{}", index);
            let frame = self.generate_synthetic_frame(exposure, index);
            Ok(if self.jpeg_output { self.to_pi_capture(frame, index) } else { frame })
        }
    }

    async fn capture_raw(&self, exposure: &ExposureSettings, tmp_dir: &std::path::Path) -> Result<CaptureFrame, CameraError> {
        // Mock: return same as JPG but marked as RAW
        self.raw_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut frame = self.capture_jpg(exposure, tmp_dir).await?;
        frame.format = CaptureFormat::RawDng;
        if self.dng_output {
            frame.raw_bytes = Self::synthetic_dng(&frame);
        }
        Ok(frame)
    }

    async fn capture_raw_and_jpg(
        &self,
        exposure: &ExposureSettings,
        tmp_dir: &std::path::Path,
    ) -> Result<(CaptureFrame, CaptureFrame), CameraError> {
        // One capture gives both, like `rpicam-still --raw`
        self.raw_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let jpg = self.capture_jpg(exposure, tmp_dir).await?;
        let mut raw = jpg.clone();
        raw.format = CaptureFormat::RawDng;
        if self.dng_output {
            raw.raw_bytes = Self::synthetic_dng(&jpg);
        }
        Ok((raw, jpg))
    }

    fn is_connected(&self) -> bool {
        self.connected
    }
}
