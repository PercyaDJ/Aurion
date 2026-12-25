//! Which camera takes the photos: the ribbon one (`rpicam-still`) or a ZWO
//! ASI USB camera (`aurion zwo-still`, which takes the same options).
//!
//! A ZWO camera plugged in wins: nobody carries one for nothing. The choice
//! is made again at every photo from the USB list of the kernel, and sticks
//! once made: a USB camera lost in the night gives a message about its cable,
//! not about a ribbon.
//!
//! With both cameras connected, the ribbon one is the spare ([`Spare`]): it
//! takes over when the USB one stays mute after two resets of its link.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant};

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
static SPARE: Mutex<Spare> = Mutex::new(Spare::new());
/// `SPARE` in use, read at every question about the camera.
static ON_SPARE: AtomicBool = AtomicBool::new(false);
/// The spare camera took photos since the start of the program.
static SPARE_USED: AtomicBool = AtomicBool::new(false);

/// Failures in a row between two resets of the USB link.
const RESET_EVERY: u32 = 3;
/// Failures in a row (two resets included) before the spare camera.
const GIVE_UP_AFTER: u32 = 6;
/// The USB camera gets one new chance after this long: its larger sensor is
/// worth one lost photo.
const RETRY_AFTER: Duration = Duration::from_secs(30 * 60);
/// Failures in a row of the spare camera before going back to the USB one.
const SPARE_FAILURES: u32 = 3;

/// What to do after a failed photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterFailure {
    Nothing,
    ResetUsb,
    /// Use the other camera, or reset the USB link when there is none.
    TryOther,
}

/// Which of two connected cameras takes the photos.
#[derive(Debug)]
pub struct Spare {
    /// Failures in a row of the camera in use.
    failures: u32,
    since: Option<Instant>,
}

impl Spare {
    pub const fn new() -> Self {
        Self { failures: 0, since: None }
    }

    pub fn success(&mut self) {
        self.failures = 0;
    }

    pub fn failure(&mut self) -> AfterFailure {
        self.failures = self.failures.saturating_add(1);
        match (self.since, self.failures) {
            (Some(_), n) if n >= SPARE_FAILURES => AfterFailure::TryOther,
            (Some(_), _) => AfterFailure::Nothing,
            (None, n) if !n.is_multiple_of(RESET_EVERY) => AfterFailure::Nothing,
            (None, n) if n < GIVE_UP_AFTER => AfterFailure::ResetUsb,
            (None, _) => AfterFailure::TryOther,
        }
    }

    pub fn start(&mut self, now: Instant) {
        *self = Self { failures: 0, since: Some(now) };
    }

    /// Back to the USB camera; `failures` it still has before giving up.
    fn stop(&mut self, chances: u32) {
        *self = Self { failures: GIVE_UP_AFTER - chances, since: None };
    }

    /// Before a photo: is it time to give the USB camera its new chance?
    pub fn retry_due(&mut self, now: Instant) -> bool {
        let due = self.since.is_some_and(|t| now.duration_since(t) >= RETRY_AFTER);
        if due {
            self.stop(1);
        }
        due
    }
}

impl Default for Spare {
    fn default() -> Self {
        Self::new()
    }
}

/// Before each photo of the night.
pub fn before_photo() {
    if SPARE.lock().unwrap().retry_due(Instant::now()) {
        tracing::info!("Caméra USB : nouvel essai");
        ON_SPARE.store(false, Relaxed);
    }
}

/// After each photo of the night. Returns whether the USB camera must be
/// released (its link was reset, or the other camera takes over).
pub async fn after_photo(ok: bool) -> bool {
    if !ZWO_SEEN.load(Relaxed) {
        return false;
    }
    let next = {
        let mut spare = SPARE.lock().unwrap();
        if ok {
            spare.success();
            AfterFailure::Nothing
        } else {
            spare.failure()
        }
    };
    if ok && ON_SPARE.load(Relaxed) {
        SPARE_USED.store(true, Relaxed);
    }
    match next {
        AfterFailure::Nothing => return false,
        AfterFailure::TryOther if ON_SPARE.load(Relaxed) => {
            tracing::warn!("La caméra à nappe ne répond pas non plus : retour à la caméra USB");
            SPARE.lock().unwrap().stop(RESET_EVERY);
            ON_SPARE.store(false, Relaxed);
            return false;
        }
        AfterFailure::TryOther if ribbon_camera().await => {
            tracing::warn!("La caméra USB ne répond plus : la caméra à nappe prend les photos");
            SPARE.lock().unwrap().start(Instant::now());
            ON_SPARE.store(true, Relaxed);
        }
        _ => {}
    }
    true
}

/// A ribbon camera is connected.
async fn ribbon_camera() -> bool {
    crate::sys::run("rpicam-hello", &["--list-cameras"], Duration::from_secs(20))
        .await
        .is_ok_and(|o| !crate::core::camera_info::parse_camera_models(&o).is_empty())
}

/// The ribbon camera replaced the USB one (morning report).
pub fn spare_used() -> bool {
    SPARE_USED.load(Relaxed)
}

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
    ZWO_SEEN.load(Relaxed) && !ON_SPARE.load(Relaxed)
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
    ZWO.read().unwrap().clone().filter(|_| !ON_SPARE.load(Relaxed))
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
    fn a_mute_usb_camera_leaves_its_place_then_gets_a_new_chance() {
        use AfterFailure::*;
        let mut s = Spare::new();
        let start = Instant::now();
        assert_eq!([0; 6].map(|_| s.failure()), [Nothing, Nothing, ResetUsb, Nothing, Nothing, TryOther]);
        // No other camera: asked again every 3 failures
        assert_eq!([0; 3].map(|_| s.failure()), [Nothing, Nothing, TryOther]);
        s.start(start);
        assert_eq!(s.failure(), Nothing);
        s.success();
        assert!(!s.retry_due(start + Duration::from_secs(1700)));
        assert!(s.retry_due(start + Duration::from_secs(1800)));
        // One failure is enough to go back to the spare camera
        assert_eq!(s.failure(), TryOther);
        s.start(start);
        assert_eq!([0; 3].map(|_| s.failure()), [Nothing, Nothing, TryOther], "spare broken too");
        s.stop(RESET_EVERY);
        assert_eq!([0; 3].map(|_| s.failure()), [Nothing, Nothing, TryOther]);
        // A photo that succeeds forgets everything
        s.stop(1);
        s.success();
        assert_eq!(s.failure(), Nothing);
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
