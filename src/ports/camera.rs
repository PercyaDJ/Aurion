use async_trait::async_trait;
use crate::core::models::{CaptureFrame, ExposureSettings};

use std::path::Path;

/// See [`CameraPort::set_pace`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pace {
    /// Photos back to back: the next exposure may start before the photo is
    /// asked for.
    pub back_to_back: bool,
    /// The JPEG is only looked at by the program: it may be smaller.
    pub small_jpg: bool,
    /// Focal length of the lens (µm), to be written in the RAW files. None
    /// while the settings do not say it.
    pub focal_um: Option<u32>,
}

/// Port for camera operations.
/// Implementations: CameraMock (PC), CameraRpi (Raspberry Pi).
#[async_trait]
pub trait CameraPort: Send + Sync {
    /// Capture a JPG image with the given exposure settings.
    async fn capture_jpg(&self, exposure: &ExposureSettings, tmp_dir: &Path) -> Result<CaptureFrame, CameraError>;

    /// Photo used to watch the sky (*Aurores seulement*). A camera may take
    /// it smaller; the field of view is the same.
    async fn capture_watch(&self, exposure: &ExposureSettings, tmp_dir: &Path) -> Result<CaptureFrame, CameraError> {
        self.capture_jpg(exposure, tmp_dir).await
    }

    /// Capture a RAW DNG image with the given exposure settings.
    async fn capture_raw(&self, exposure: &ExposureSettings, tmp_dir: &Path) -> Result<CaptureFrame, CameraError>;

    /// Capture both RAW and JPG simultaneously.
    async fn capture_raw_and_jpg(
        &self,
        exposure: &ExposureSettings,
        tmp_dir: &Path,
    ) -> Result<(CaptureFrame, CaptureFrame), CameraError>;

    /// How the next photos follow each other. Called before each of them, and
    /// with the default at the end of the night. A camera may ignore it.
    async fn set_pace(&self, _pace: Pace) {}

    /// Check if the camera is connected and operational.
    fn is_connected(&self) -> bool;
}

#[derive(Debug, thiserror::Error)]
pub enum CameraError {
    #[error("Camera not connected")]
    NotConnected,
    #[error("Capture failed: {0}")]
    CaptureFailed(String),
    #[error("Invalid exposure settings: {0}")]
    InvalidSettings(String),
}
