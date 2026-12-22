//! What `rpicam-still` and `rpicam-hello` print, turned into plain words.
//!
//! Every text matched here comes from the source code, never from memory:
//!
//! - rpicam-apps 1.15.0 (github.com/raspberrypi/rpicam-apps, commit
//!   `fb3d23f`, 26 November 2026):
//!   - `core/options.cpp`, `--list-cameras`: prints `Available cameras`, a
//!     line of dashes, then one line per camera
//!     `<index> : <model> [<width>x<height> <bits>-bit <cfa>] (<id>)`, or
//!     `No cameras available!` when there is none;
//!   - `core/rpicam_app.cpp`, `OpenCamera`: `no cameras available`,
//!     `failed to acquire camera <id>`; `ConfigureStill` / buffer setup:
//!     `failed to allocate capture buffers for stream`;
//!   - `core/dma_heaps.cpp`: `Could not open any dmaHeap device`,
//!     `dmaHeap allocation failure for <name>`;
//!   - `apps/rpicam_still.cpp`: `ERROR: Device timeout detected, attempting
//!     a restart!!!`, and every exception printed as `ERROR: *** <text> ***`.
//! - libcamera 0.8.0 (github.com/raspberrypi/libcamera, commit `670581c`):
//!   - `src/libcamera/camera.cpp`, `Camera::acquire`: `Pipeline handler in
//!     use by another process`;
//!   - `src/libcamera/pipeline/rpi/common/pipeline_base.cpp`,
//!     `cameraTimeout`: `Camera frontend has timed out!`.
//! - The model in the camera list is the libcamera `Model` property: the
//!   name of the sensor sub-device up to the first space
//!   (`V4L2Subdevice::model`, `src/libcamera/v4l2_subdevice.cpp`). For the
//!   HQ Camera it should read `imx477`: to be validated on the hardware.
//! - Aurion's own messages: `crate::sys::run` (`délai dépassé`, program not
//!   found) and `CameraRpi` (`timeout after`).
//!
//! The exact wording printed on Raspberry Pi OS is to be validated on the
//! hardware (versions of the packages may differ).

/// Sensor models listed by `rpicam-hello --list-cameras`, in order.
pub fn parse_camera_models(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| {
            let (index, rest) = line.trim_start().split_once(" : ")?;
            if index.is_empty() || !index.chars().all(|c| c.is_ascii_digit()) || !rest.contains('[') {
                return None;
            }
            let model = rest.split(['[', ' ']).next()?.trim();
            (!model.is_empty()).then(|| model.to_string())
        })
        .collect()
}

/// The sensor of the Raspberry Pi HQ Camera (Sony IMX477).
pub fn is_hq_camera(model: &str) -> bool {
    model.to_ascii_lowercase().contains("imx477")
}

/// Kind of camera failure recognised in an error text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraFailure {
    NoCamera,
    Busy,
    Timeout,
    Memory,
    NotInstalled,
    /// USB camera (ZWO): not found, or lost during the photo.
    UsbLost,
    /// USB camera seen, but Aurion may not open it.
    UsbRefused,
    /// ZWO library or its program missing or unusable.
    UsbLibrary,
    /// Monochrome USB camera.
    UsbMono,
}

impl CameraFailure {
    /// What the user can do, in plain words.
    pub fn advice(self) -> &'static str {
        match self {
            CameraFailure::NoCamera => "Aucune caméra détectée : débranchez le Raspberry Pi, vérifiez la nappe \
                (sens et loquet) des deux côtés, puis rallumez.",
            CameraFailure::Busy => "Caméra occupée par une autre prise de vue (aperçu, darks, vérification ou \
                nuit) : attendez qu'elle se termine et réessayez. Si cela dure, redémarrez le Raspberry Pi.",
            CameraFailure::Timeout => "La caméra ne répond plus : nappe mal enfoncée ou abîmée le plus souvent. \
                Débranchez, remettez la nappe des deux côtés, puis rallumez.",
            CameraFailure::Memory => "Mémoire de la caméra insuffisante : redémarrez le Raspberry Pi. Si l'erreur \
                revient, envoyez le rapport (Diagnostics).",
            CameraFailure::NotInstalled => "Logiciel de la caméra (rpicam-apps) absent : regravez la carte SD \
                avec l'image Aurion.",
            CameraFailure::UsbLost => "La caméra USB ne répond pas : débranchez puis rebranchez son câble, directement \
                sur un port bleu (USB 3) du Raspberry Pi, sans rallonge ni multiprise USB. Un câble long ou fin, ou \
                une alimentation trop faible, suffit à la perdre.",
            CameraFailure::UsbRefused => "La caméra USB est vue mais ne s'ouvre pas : débranchez puis rebranchez son \
                câble. Si cela dure, réinstallez Aurion (accès USB non autorisé).",
            CameraFailure::UsbLibrary => "Logiciel de la caméra USB absent ou inutilisable : mettez Aurion à jour avec \
                le paquet complet (Diagnostics), ou regravez la carte SD avec l'image Aurion.",
            CameraFailure::UsbMono => "Caméra monochrome : Aurion ne gère que les caméras couleur (nom en MC) pour \
                l'instant.",
        }
    }
}

/// Recognise a camera failure in the text of an error (stderr of
/// `rpicam-still`, or Aurion's own wrapping of it).
pub fn classify(text: &str) -> Option<CameraFailure> {
    let t = text.to_ascii_lowercase();
    // ZWO camera first: its messages come from `aurion-asi` and `zwo-still`
    if t.contains("asi: camera not opened") || t.contains("asi: camera not initialised") {
        Some(CameraFailure::UsbRefused)
    } else if t.contains("asi: library unusable") || t.contains("asi: program missing") || t.contains("aurion-asi: no such file") {
        Some(CameraFailure::UsbLibrary)
    } else if t.contains("asi: monochrome") {
        Some(CameraFailure::UsbMono)
    } else if t.contains("asi: no camera")
        || t.contains("asi: camera lost")
        || t.contains("asi: exposure")
        || t.contains("asi: library stopped")
        || (t.contains("zwo-still") && (t.contains("timeout after") || t.contains("délai dépassé")))
    {
        Some(CameraFailure::UsbLost)
    } else if t.contains("no cameras available") {
        Some(CameraFailure::NoCamera)
    } else if t.contains("failed to acquire camera") || t.contains("pipeline handler in use by another process") {
        Some(CameraFailure::Busy)
    } else if t.contains("dmaheap allocation failure")
        || t.contains("could not open any dmaheap device")
        || t.contains("failed to allocate capture buffers")
    {
        Some(CameraFailure::Memory)
    } else if t.contains("device timeout detected")
        || t.contains("camera frontend has timed out")
        || t.contains("timeout after")
        || t.contains("délai dépassé")
    {
        Some(CameraFailure::Timeout)
    } else if t.contains("rpicam-still: no such file") || t.contains("rpicam-hello: no such file") {
        Some(CameraFailure::NotInstalled)
    } else {
        None
    }
}

/// The last meaningful line of an error text (what rpicam-still said last).
fn last_line(text: &str) -> &str {
    text.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("")
}

/// Error text for the user: the advice when the failure is known, followed
/// by the original message (kept short) for the report.
pub fn explain(text: &str) -> String {
    let raw = last_line(text);
    let raw: String = raw.chars().take(200).collect();
    match classify(text) {
        Some(f) if raw.is_empty() => f.advice().to_string(),
        Some(f) => format!("{} (message : {})", f.advice(), raw),
        None if raw.is_empty() => "Erreur de la caméra sans message".to_string(),
        None => raw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shape printed by `--list-cameras`, rebuilt from the code of
    /// rpicam-apps `core/options.cpp` (the numbers of the mode lines are
    /// illustrative: only the camera lines are read). Real output to be
    /// validated on the hardware.
    const LIST: &str = "Available cameras\n-----------------\n\
        0 : imx477 [4056x3040 12-bit RGGB] (/base/soc/i2c0mux/i2c@1/imx477@1a)\n    \
        Modes: 'SRGGB10_CSI2P' : 1332x990 [120.05 fps - (696, 528)/2664x1980 crop]\n           \
        'SRGGB12_CSI2P' : 2028x1080 [50.03 fps - (0, 440)/4056x2160 crop]\n\n\
        1 : imx708_wide [4608x2592 10-bit RGGB] (/base/axi/pcie@120000/rp1/i2c@88000/imx708@1a)\n";

    #[test]
    fn camera_list() {
        assert_eq!(parse_camera_models(LIST), vec!["imx477", "imx708_wide"]);
        assert!(parse_camera_models("No cameras available!\n").is_empty());
        assert!(parse_camera_models("").is_empty());
        assert!(is_hq_camera("imx477"));
        assert!(!is_hq_camera("imx708_wide"));
    }

    #[test]
    fn known_errors_get_advice() {
        let cases = [
            ("ERROR: *** no cameras available ***", CameraFailure::NoCamera),
            ("ERROR: *** failed to acquire camera /base/soc/i2c0mux/i2c@1/imx477@1a ***", CameraFailure::Busy),
            ("Pipeline handler in use by another process", CameraFailure::Busy),
            ("ERROR: Device timeout detected, attempting a restart!!!", CameraFailure::Timeout),
            ("Camera frontend has timed out!", CameraFailure::Timeout),
            ("rpicam-still: délai dépassé (40 s)", CameraFailure::Timeout),
            ("rpicam-still timeout after 110s", CameraFailure::Timeout),
            ("ERROR: dmaHeap allocation failure for rpicam-apps0", CameraFailure::Memory),
            ("ERROR: *** failed to allocate capture buffers for stream ***", CameraFailure::Memory),
            ("rpicam-still: No such file or directory (os error 2)", CameraFailure::NotInstalled),
            ("asi: no camera (code 0)", CameraFailure::UsbLost),
            ("asi: exposure failed (code 3)", CameraFailure::UsbLost),
            ("zwo-still timeout after 32s", CameraFailure::UsbLost),
            ("zwo-still: délai dépassé (32 s)", CameraFailure::UsbLost),
            ("asi: camera not opened (code 5)", CameraFailure::UsbRefused),
            ("asi: library unusable: libusb-1.0.so.0: cannot open shared object file", CameraFailure::UsbLibrary),
            ("asi: monochrome: ZWO ASI585MM", CameraFailure::UsbMono),
        ];
        for (text, kind) in cases {
            assert_eq!(classify(text), Some(kind), "{}", text);
            assert!(explain(text).starts_with(kind.advice()), "{}", text);
        }
    }

    #[test]
    fn unknown_errors_are_kept_as_they_are() {
        assert_eq!(classify("ERROR: *** Invalid denoise mode foo ***"), None);
        assert_eq!(explain("line 1\nERROR: *** Invalid denoise mode foo ***\n\n"), "ERROR: *** Invalid denoise mode foo ***");
        assert_eq!(explain(""), "Erreur de la caméra sans message");
        let e = explain("x\nERROR: *** no cameras available ***\n");
        assert!(e.ends_with("(message : ERROR: *** no cameras available ***)"), "{}", e);
    }
}
