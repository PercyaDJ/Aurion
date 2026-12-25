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

/// A ribbon sensor that Aurion knows.
#[derive(Debug, PartialEq)]
pub struct Sensor {
    /// Name given by libcamera.
    pub model: &'static str,
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    pub pixel_um: f64,
    /// Size of a RAW before the first one is on the key.
    dng_bytes: u64,
    /// Output of a focus shot: the central fifth, one pixel per sensor pixel.
    pub focus: (u32, u32),
}

/// The HQ Camera first: it is assumed until the camera answers.
static SENSORS: [Sensor; 2] = [
    Sensor {
        model: "imx477", name: "Raspberry Pi HQ Camera (IMX477)", width: 4056, height: 3040,
        pixel_um: crate::core::lens::HQ_CAMERA_PIXEL_UM, dng_bytes: 14_000_000, focus: (812, 608),
    },
    // Readout mode 0 of the kernel driver (imx283.c): 5472x3648, 12 bits.
    // Same highest analogue gain as the HQ Camera (x22.5), so same ISO limit.
    // The DNG of rpicam-still is not compressed: 2 bytes per pixel.
    Sensor {
        model: "imx283", name: "Sony IMX283", width: 5472, height: 3648,
        pixel_um: 2.4, dng_bytes: 40_000_000, focus: (1094, 730),
    },
];

static RIBBON: RwLock<Option<&'static Sensor>> = RwLock::new(None);

pub fn known_sensor(model: &str) -> Option<&'static Sensor> {
    let model = model.to_ascii_lowercase();
    SENSORS.iter().find(|s| model.contains(s.model))
}

/// Remember which ribbon camera answered (`rpicam-hello --list-cameras`).
pub fn set_ribbon(models: &[String]) {
    if let Some(s) = models.iter().find_map(|m| known_sensor(m)) {
        *RIBBON.write().unwrap() = Some(s);
    }
}

/// The ribbon sensor in use.
pub fn sensor() -> &'static Sensor {
    RIBBON.read().unwrap().unwrap_or(&SENSORS[0])
}

impl Sensor {
    /// `--mode` of the full sensor, packed on 12 bits.
    pub fn full_mode(&self) -> String {
        format!("{}:{}:12:P", self.width, self.height)
    }

    /// Options of a RAW. On a Raspberry Pi 5 the default (packed) format goes
    /// through a lossy compression of the image processor (PISP_COMP1 in
    /// libcamera, `uncompress` in rpicam-apps): ask for whole values instead.
    pub fn raw_options(&self, pi5: bool) -> Vec<String> {
        if pi5 { vec!["--mode".into(), format!("{}:{}:12:U", self.width, self.height)] } else { Vec::new() }
    }
}

/// Options to add to a RAW of the camera in use.
pub fn raw_options() -> Vec<String> {
    if is_zwo() { Vec::new() } else { sensor().raw_options(crate::sys::is_pi5()) }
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
    let raw = if args.contains(&"--raw") && !args.contains(&"--mode") { raw_options() } else { Vec::new() };
    let all: Vec<&str> = first.iter().chain(args).copied().chain(raw.iter().map(String::as_str)).collect();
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
    zwo().map(|z| z.pixel_um).filter(|p| *p > 0.0).unwrap_or(sensor().pixel_um)
}

/// Name written in the calibration files.
pub fn instrument() -> String {
    zwo().map(|z| z.name).unwrap_or_else(|| sensor().name.into())
}

/// Size of a RAW before the first one is on the key.
pub fn typical_dng_bytes() -> u64 {
    zwo().map(|z| z.sensor_width as u64 * z.sensor_height as u64 * 2).unwrap_or(sensor().dng_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ribbon_sensors() {
        let s = known_sensor("imx283").unwrap();
        assert_eq!((s.full_mode().as_str(), s.pixel_um), ("5472:3648:12:P", 2.4));
        assert_eq!(s.raw_options(true), ["--mode", "5472:3648:12:U"]);
        assert!(s.raw_options(false).is_empty());
        for s in &SENSORS {
            // About a fifth of the sensor, even numbers
            assert!((s.focus.0 as f64 / s.width as f64 - 0.2).abs() < 0.001 && (s.focus.1 as f64 / s.height as f64 - 0.2).abs() < 0.001);
            assert!(s.focus.0 % 2 == 0 && s.focus.1 % 2 == 0);
        }
        assert!(known_sensor("imx708_wide").is_none());
        assert_eq!(sensor().model, "imx477", "until a camera answers");
    }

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
