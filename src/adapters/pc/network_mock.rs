use async_trait::async_trait;
use std::sync::Mutex;
use tracing::info;

use crate::ports::network::{NetworkApPort, NetworkError};

/// PC mock network: no-op, just logs AP start/stop.
pub struct NetworkMock {
    active: Mutex<bool>,
    /// Starts that still have to fail.
    failures: Mutex<u32>,
}

impl Default for NetworkMock {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkMock {
    pub fn new() -> Self {
        Self {
            active: Mutex::new(false),
            failures: Mutex::new(0),
        }
    }

    /// A Wi-Fi chip that refuses the first `n` starts.
    pub fn failing(n: u32) -> Self {
        Self { failures: Mutex::new(n), ..Self::new() }
    }
}

#[async_trait]
impl NetworkApPort for NetworkMock {
    async fn start_ap(&self, ssid: &str, _password: &str, channel: u32) -> Result<(), NetworkError> {
        let mut failures = self.failures.lock().unwrap();
        if *failures > 0 {
            *failures -= 1;
            return Err(NetworkError::StartFailed("simulated".into()));
        }
        info!("NetworkMock: starting AP '{}' on channel {}", ssid, channel);
        *self.active.lock().unwrap() = true;
        Ok(())
    }

    async fn stop_ap(&self) -> Result<(), NetworkError> {
        info!("NetworkMock: stopping AP");
        *self.active.lock().unwrap() = false;
        Ok(())
    }

    fn is_ap_active(&self) -> bool {
        *self.active.lock().unwrap()
    }
}
