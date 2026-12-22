//! The ZWO camera chain from end to end: `aurion zwo-still` → `aurion-asi`
//! (compiled here) → fake ZWO library (`native/asi/faux-asi.c`).
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use aurion::core::dng::DngReader;

fn native() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("asi");
        std::fs::create_dir_all(&dir).unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/asi");
        let cc = |out: &str, file: &str, extra: &[&str]| {
            let ok = Command::new("cc")
                .args(["-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-o"])
                .arg(dir.join(out))
                .arg(src.join(file))
                .args(extra)
                .status()
                .expect("cc (paquet gcc) est nécessaire à ce test");
            assert!(ok.success(), "{}", file);
        };
        cc("aurion-asi", "aurion-asi.c", &["-ldl"]);
        cc("libASICamera2.so", "faux-asi.c", &["-shared", "-fPIC", "-lm"]);
        dir
    })
}

/// A folder for the photos, `faux/` inside for the behaviour of the camera.
struct Camera(tempfile::TempDir);

impl Camera {
    fn new(flags: &[&str]) -> Self {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("faux")).unwrap();
        let c = Self(t);
        flags.iter().for_each(|f| std::fs::write(c.path("faux").join(f), "").unwrap());
        c
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
    fn command(&self, args: &str) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_aurion"));
        c.args(["zwo-still", "--nopreview", "-o"])
            .arg(self.path("photo.jpg"))
            .arg("--metadata")
            .arg(self.path("photo.json"))
            .args(args.split_whitespace())
            .env("AURION_ASI", native().join("aurion-asi"))
            .env("AURION_FAUX_ASI", self.path("faux"));
        c
    }
    fn shoot(&self, args: &str) -> Output {
        self.command(args).output().unwrap()
    }
}

fn ok(o: &Output) {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

fn advice(o: &Output) -> String {
    assert!(!o.status.success());
    aurion::core::camera_info::explain(&String::from_utf8_lossy(&o.stderr))
}

#[test]
fn night_photo_with_its_raw() {
    let c = Camera::new(&[]);
    ok(&c.shoot("--shutter 500000 --gain 8.0 --awb daylight --ev 0 --denoise cdn_hq --thumb 320:240:90 --raw -t 100"));

    let jpg = std::fs::read(c.path("photo.jpg")).unwrap();
    let full = image::load_from_memory(&jpg).unwrap().to_rgb8();
    assert_eq!(full.dimensions(), (3840, 2160));
    let (rgb, w, h, from_thumb) = aurion::core::jpeg::decode_for_analysis(&jpg, 640).unwrap();
    assert_eq!((w, h, from_thumb), (320, 180, true));
    // The band of the fake sky is green, on the photo and on its thumbnail
    let band = &rgb[(58 * 320 + 100) * 3..][..3];
    assert!(band[1] > band[0] + 20 && band[1] > band[2] + 20, "{:?}", band);
    let px = full.get_pixel(1200, 700).0;
    assert!(px[1] > px[0] + 20 && px[1] > px[2] + 20, "{:?}", px);

    let mut dng = DngReader::open(&c.path("photo.dng")).unwrap();
    let i = dng.info().clone();
    assert_eq!((i.width, i.height, i.white_level), (3840, 2160, Some(4095)));
    assert_eq!(i.cfa_pattern, [0, 1, 1, 2]);
    assert!((i.black_level[0] - 200.0).abs() < 0.6, "niveau de noir {:?}", i.black_level);
    let mut row = vec![0; 3840];
    dng.read_rows(700, 1, &mut row).unwrap();
    assert!(row.iter().all(|&v| v < 4096));
    let binned = aurion::core::raw_bin::bin_raw(&mut dng, 8).unwrap();
    assert_eq!((binned.width, binned.height), (240, 135));

    let m = aurion::core::rpicam_metadata::read(&c.path("photo.json"));
    assert_eq!((m.exposure_time_us, m.sensor_temp_c), (Some(500_000), Some(-12.5)));
    assert!((m.analogue_gain.unwrap() - 8.0).abs() < 0.1);
    assert!(!c.path("photo.asi.raw").exists(), "fichier de travail effacé");
}

#[test]
fn small_focus_and_daylight_photos() {
    let c = Camera::new(&["usb2", "une-perdue"]);
    // One frame lost on the bus: taken again
    ok(&c.shoot("--shutter 100000 --gain 4.0 --mode 4056:3040:12:P --width 2028 --height 1520"));
    let size = |c: &Camera| image::open(c.path("photo.jpg")).unwrap().to_rgb8().dimensions();
    assert_eq!(size(&c), (1920, 1080));
    assert!(!c.path("photo.dng").exists());
    ok(&c.shoot("--shutter 100000 --gain 16.0 --roi 0.4,0.4,0.2,0.2 --width 812 --height 608"));
    assert_eq!(size(&c), (768, 432));
    // Out of range: clamped by the camera and reported
    ok(&c.shoot("--shutter 1 --gain 100000 --raw --thumb none"));
    let m = aurion::core::rpicam_metadata::read(&c.path("photo.json"));
    assert_eq!(m.exposure_time_us, Some(32));
    assert!((m.analogue_gain.unwrap() - 1000.0).abs() < 1.0);
}

#[test]
fn failures_say_what_to_do() {
    for (flag, words) in [("absente", "câble"), ("perdue", "câble"), ("refus", "ne s'ouvre pas"), ("mono", "monochrome")] {
        let c = Camera::new(&[flag]);
        let text = advice(&c.shoot("--shutter 1000 --gain 1"));
        assert!(text.contains(words), "{} : {}", flag, text);
        assert!(!c.path("photo.jpg").exists() && !c.path("photo.asi.raw").exists());
    }
    let c = Camera::new(&[]);
    for (var, value) in [("AURION_ASI", "/absent"), ("AURION_ASI_LIB", "/absent.so")] {
        let text = advice(&c.command("--shutter 1000 --gain 1").env(var, value).output().unwrap());
        assert!(text.contains("Logiciel de la caméra USB absent"), "{} : {}", var, text);
    }
}

/// Aurion kills a photo that takes too long: the program holding the camera
/// must not survive, even stuck inside the library.
#[test]
fn a_killed_photo_frees_the_camera() {
    let c = Camera::new(&["bloquee"]);
    let mut p = c.command("--shutter 1000 --gain 1").spawn().unwrap();
    let marker = c.path("photo.asi.raw").to_string_lossy().into_owned();
    let alive = || {
        std::fs::read_dir("/proc").unwrap().flatten().any(|d| {
            // A zombie has an empty command line
            std::fs::read(d.path().join("cmdline")).is_ok_and(|b| String::from_utf8_lossy(&b).contains(&marker))
        })
    };
    let wait = |want: bool| {
        let start = Instant::now();
        while alive() != want {
            assert!(start.elapsed() < Duration::from_secs(10), "programme de capture : {}", if want { "absent" } else { "toujours là" });
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    wait(true);
    p.kill().unwrap();
    p.wait().unwrap();
    wait(false);
}
