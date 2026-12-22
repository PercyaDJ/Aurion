//! Which camera takes the photos: the ribbon one (`rpicam-still`) or a ZWO
//! ASI USB camera (`aurion zwo-still`, which takes the same options).
//!
//! A ZWO camera plugged in wins: nobody carries one for nothing. The choice
//! is made again at every photo from the USB list of the kernel, and sticks
//! once made: a USB camera lost in the night gives a message about its cable,
//! not about a ribbon.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::RwLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// USB vendor of ZWO (cameras, but also focusers and filter wheels).
const ZWO_VENDOR: &str = "03c3";

/// What `aurion-asi list` says of a camera.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZwoCamera {
    pub name: String,
    pub sensor_width: u32,
    pub sensor_height: u32,
    pub color: bool,
    pub bayer: u8,
    pub pixel_um: f64,
    pub bits: u32,
    /// Plugged into a USB 3 port.
    pub usb3: bool,
}

static ZWO_SEEN: AtomicBool = AtomicBool::new(false);
static ZWO: RwLock<Option<ZwoCamera>> = RwLock::new(None);

/// A ZWO camera is on the USB bus (`AURION_USB_DIR`: test bench only).
fn zwo_plugged() -> bool {
    zwo_plugged_at(&usb_dir())
}

fn usb_dir() -> PathBuf {
    std::env::var_os("AURION_USB_DIR").map(PathBuf::from).unwrap_or_else(|| "/sys/bus/usb/devices".into())
}

fn read(p: PathBuf) -> String {
    std::fs::read_to_string(p).unwrap_or_default().trim().to_string()
}

pub fn zwo_plugged_at(dir: &Path) -> bool {
    zwo_device(dir).is_some()
}

/// Folder of the ZWO camera in the USB list.
fn zwo_device(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|d| d.path()).find(|d| {
        let product = read(d.join("product")).to_ascii_uppercase();
        read(d.join("idVendor")).eq_ignore_ascii_case(ZWO_VENDOR)
            // Focuser, filter wheel, rotator, guide port: not cameras
            && !["EAF", "EFW", "CAA", "ST4"].iter().any(|k| product.contains(k))
    })
}

/// The photos come from a ZWO camera (Raspberry Pi build only).
pub fn is_zwo() -> bool {
    if cfg!(feature = "rpi") && !ZWO_SEEN.load(Relaxed) && zwo_plugged() {
        tracing::info!("Caméra USB ZWO branchée : elle prend les photos");
        ZWO_SEEN.store(true, Relaxed);
    }
    ZWO_SEEN.load(Relaxed)
}

/// Program and first arguments that take a photo, with the options of
/// `rpicam-still`.
pub fn still_program() -> (&'static str, &'static [&'static str]) {
    if is_zwo() {
        // Not the path: it may name another version after an update
        ("/proc/self/exe", &["zwo-still"])
    } else {
        ("rpicam-still", &[])
    }
}

/// Take a photo with the options of `rpicam-still`.
pub async fn still(args: &[&str], timeout: Duration) -> Result<String, String> {
    let (program, first) = still_program();
    let all: Vec<&str> = first.iter().chain(args).copied().collect();
    crate::sys::run(program, &all, timeout).await.map_err(|e| e.replace("/proc/self/exe", "zwo-still"))
}

/// `asi/aurion-asi` next to the application (`AURION_ASI`: tests only).
pub fn asi_program() -> PathBuf {
    std::env::var_os("AURION_ASI").map(PathBuf::from).unwrap_or_else(|| {
        std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("asi/aurion-asi"))).unwrap_or_default()
    })
}

/// Reset the USB link of a camera that no longer answers, as if its cable was
/// unplugged and plugged back in.
pub async fn reset_zwo() -> Result<(), String> {
    let device = zwo_device(&usb_dir()).ok_or("asi: no camera (absente de l'USB)")?;
    let (bus, number) = (read(device.join("busnum")), read(device.join("devnum")));
    crate::sys::run(&asi_program().to_string_lossy(), &["reset", &bus, &number], Duration::from_secs(10)).await.map(|_| ())
}

/// Ask the ZWO library which camera is there, and remember it.
pub async fn detect_zwo() -> Result<ZwoCamera, String> {
    let out = crate::sys::run(&asi_program().to_string_lossy(), &["list"], Duration::from_secs(20)).await?;
    let cam: ZwoCamera = out
        .lines()
        .find_map(|l| serde_json::from_str(l).ok())
        .ok_or("asi: no camera (vue sur l'USB, mais pas par la bibliothèque ZWO)")?;
    *ZWO.write().unwrap() = Some(cam.clone());
    Ok(cam)
}

/// The ZWO camera in use, once detected.
pub fn zwo() -> Option<ZwoCamera> {
    ZWO.read().unwrap().clone()
}

/// Pixel pitch of the camera in use, in µm (NPF rule).
pub fn pixel_um() -> f64 {
    zwo().map(|z| z.pixel_um).filter(|p| *p > 0.0).unwrap_or(crate::core::lens::HQ_CAMERA_PIXEL_UM)
}

/// Name written in the calibration files.
pub fn instrument() -> String {
    zwo().map(|z| z.name).unwrap_or_else(|| "Raspberry Pi HQ Camera (IMX477)".into())
}

/// Size of a RAW before the first one is on the key.
pub fn typical_dng_bytes() -> u64 {
    zwo().map(|z| z.sensor_width as u64 * z.sensor_height as u64 * 2).unwrap_or(14_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_zwo_cameras_count() {
        let t = tempfile::tempdir().unwrap();
        let mk = |name: &str, vendor: &str, product: &str| {
            let d = t.path().join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("idVendor"), format!("{}\n", vendor)).unwrap();
            std::fs::write(d.join("product"), format!("{}\n", product)).unwrap();
        };
        assert!(!zwo_plugged_at(&t.path().join("absent")));
        mk("1-1", "0781", "Ultra Fit");
        mk("1-2", "03c3", "ZWO EAF");
        assert!(!zwo_plugged_at(t.path()));
        mk("2-1", "03c3", "ASI585MC");
        assert!(zwo_plugged_at(t.path()));
    }
}
