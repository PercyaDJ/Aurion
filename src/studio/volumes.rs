//! Disks, keys and network shares seen by this computer.

use std::path::{Path, PathBuf};

use crate::core::layout::SESSIONS_DIR;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Volume {
    pub path: PathBuf,
    /// Key written by the camera.
    pub aurion: bool,
    /// Holds `2027/03 - Mars/...`.
    pub nas: bool,
}

pub fn list() -> Vec<Volume> {
    roots().into_iter().map(|path| Volume { aurion: path.join(SESSIONS_DIR).is_dir(), nas: is_library(&path), path }).collect()
}

/// A folder of years that hold months, as labo-photo keeps the photos.
pub fn is_library(dir: &Path) -> bool {
    let Ok(years) = std::fs::read_dir(dir) else { return false };
    years.flatten().filter(|e| super::nas::year_of(&e.file_name().to_string_lossy()).is_some()).any(|y| {
        std::fs::read_dir(y.path()).is_ok_and(|months| months.flatten().any(|m| super::nas::month_of(&m.file_name().to_string_lossy()).is_some()))
    })
}

#[cfg(windows)]
fn roots() -> Vec<PathBuf> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLogicalDrives() -> u32;
    }
    // SAFETY: no argument, returns one bit per drive letter.
    let drives = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| drives >> i & 1 == 1).map(|i| PathBuf::from(format!("{}:\\", (b'A' + i) as char))).collect()
}

#[cfg(not(windows))]
fn roots() -> Vec<PathBuf> {
    let user = std::env::var("USER").unwrap_or_default();
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    let mut found: Vec<PathBuf> = [format!("/media/{user}"), format!("/run/media/{user}"), "/mnt".into(), format!("{runtime}/gvfs")]
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    found.extend(std::env::var_os("HOME").map(PathBuf::from));
    found.sort();
    found
}

/// Keep the computer awake while photos are processed.
pub fn stay_awake(on: bool) {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn SetThreadExecutionState(flags: u32) -> u32;
        }
        const CONTINUOUS: u32 = 0x8000_0000;
        const SYSTEM_REQUIRED: u32 = 1;
        // SAFETY: documented flags, for the calling thread only.
        unsafe { SetThreadExecutionState(CONTINUOUS | if on { SYSTEM_REQUIRED } else { 0 }) };
    }
    #[cfg(not(windows))]
    let _ = on;
}
