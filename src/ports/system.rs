use async_trait::async_trait;

/// Port for system-level operations (shutdown, reboot).
/// Implementations: SystemMock (PC, log only), SystemRpi (real shutdown).
#[async_trait]
pub trait SystemPort: Send + Sync {
    /// Perform a clean system shutdown.
    async fn shutdown(&self) -> Result<(), SystemError>;

    /// Restart the board: last resort when the camera no longer answers.
    async fn reboot(&self) -> Result<(), SystemError> {
        Err(SystemError::RebootFailed("non disponible".into()))
    }

    /// Set the system clock.
    async fn set_clock(&self, _at: crate::core::time::Timestamp) -> Result<(), SystemError> {
        Err(SystemError::ClockFailed("non disponible".into()))
    }

    /// The board can power itself on at a given time (RTC alarm, Pi 5).
    fn can_wake(&self) -> bool {
        false
    }

    /// Night power profile (CPU frequency, unused network port).
    async fn set_power_profile(&self, _profile: PowerProfile) -> Result<(), SystemError> {
        Ok(())
    }

    /// Processor temperature (°C). The HQ camera sits next to the
    /// processor: it follows the sensor temperature (darks reminder).
    fn temperature_c(&self) -> Option<f64> {
        None
    }

    /// Red light at the back of the enclosure (optional).
    async fn set_light(&self, _light: Light) -> Result<(), SystemError> {
        Ok(())
    }

    /// Program the power-on time used after the next shutdown.
    async fn schedule_wake(&self, _at: crate::core::time::Timestamp) -> Result<(), SystemError> {
        Err(SystemError::WakeUnsupported)
    }
}

/// The light of the USB key: dark all night, it would show from far away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Light {
    Off,
    /// The first photo of the night is on the key.
    Blink,
    /// The key is being written for the last time: wait. The kernel switches
    /// it off once the key is unmounted.
    On,
}

impl Light {
    pub fn as_str(self) -> &'static str {
        match self {
            Light::Off => "off",
            Light::Blink => "blink",
            Light::On => "on",
        }
    }
}

/// Energy profile during the night.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerProfile {
    /// Watching the sky: one small photo per minute, CPU at minimum.
    Watch,
    /// Capturing: normal CPU frequency (each frame is encoded).
    Capture,
}

impl PowerProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            PowerProfile::Watch => "watch",
            PowerProfile::Capture => "capture",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SystemError {
    #[error("Shutdown failed: {0}")]
    ShutdownFailed(String),
    #[error("Redémarrage impossible : {0}")]
    RebootFailed(String),
    #[error("Heure non réglée : {0}")]
    ClockFailed(String),
    #[error("Réveil programmé impossible sur cette carte")]
    WakeUnsupported,
}
