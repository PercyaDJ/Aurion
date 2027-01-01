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

    // Same maker and model in both files: photos are sorted by camera name
    let raw = std::fs::read(c.path("photo.dng")).unwrap();
    for file in [&jpg, &raw] {
        assert!(file.windows(4).any(|w| w == b"ZWO\0") && file.windows(12).any(|w| w == b"ZWO ASI585MC"));
    }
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

/// ASI676MC: square sensor, for the whole sky.
#[test]
fn square_sensor() {
    let c = Camera::new(&["carree"]);
    ok(&c.shoot("--shutter 100000 --gain 8.0 --raw --thumb 320:240:90"));
    let jpg = std::fs::read(c.path("photo.jpg")).unwrap();
    let (_, w, h, from_thumb) = aurion::core::jpeg::decode_for_analysis(&jpg, 640).unwrap();
    assert_eq!((w, h, from_thumb), (240, 240, true));
    let i = DngReader::open(&c.path("photo.dng")).unwrap().info().clone();
    assert_eq!((i.width, i.height), (3552, 3552));
}

/// ASI294MC: 4/3" sensor, 14 bits. Nothing of the finer converter is lost.
#[test]
fn four_thirds_14_bit_sensor() {
    let c = Camera::new(&["imx294"]);
    // ISO 400 is exactly the gain that turns the low noise mode on (ZWO manual: 120)
    ok(&c.shoot("--shutter 500000 --gain 4.0 --raw --thumb 320:240:90"));
    let jpg = std::fs::read(c.path("photo.jpg")).unwrap();
    assert_eq!(image::load_from_memory(&jpg).unwrap().to_rgb8().dimensions(), (4144, 2822));
    let m = aurion::core::rpicam_metadata::read(&c.path("photo.json"));
    assert!((m.analogue_gain.unwrap() - 10f64.powf(120.0 / 200.0)).abs() < 1e-3);

    let mut dng = DngReader::open(&c.path("photo.dng")).unwrap();
    let i = dng.info().clone();
    assert_eq!((i.width, i.height, i.white_level), (4144, 2822, Some(16_383)));
    assert!((i.black_level[0] - 800.0).abs() < 1.0, "niveau de noir {:?}", i.black_level);
    let mut row = vec![0; 4144];
    dng.read_rows(700, 1, &mut row).unwrap();
    assert!(row.iter().all(|&v| v < 16_384) && row.iter().any(|v| v % 4 != 0), "14 bits utiles");
    // Compressed without loss (the fake sky has little noise: a real one takes more).
    // The size announced before the first photo is the uncompressed one: the worst case
    let size = std::fs::metadata(c.path("photo.dng")).unwrap().len();
    assert!(size < 4144 * 2822 * 2 * 2 / 3, "{} octets", size);

    // Night (RAW only: half size JPEG) and focus
    ok(&c.shoot("--shutter 100000 --gain 8.0 --raw --width 1920 --height 1440"));
    let size = |c: &Camera| image::open(c.path("photo.jpg")).unwrap().to_rgb8().dimensions();
    assert_eq!(size(&c), (2072, 1411));
    ok(&c.shoot("--shutter 100000 --gain 16.0 --roi 0.4,0.4,0.2,0.2 --width 812 --height 608"));
    assert_eq!(size(&c), (824, 564));
}

/// A black level written too high makes a night of black photos in Lightroom.
#[test]
fn the_black_level_is_never_above_the_photo() {
    let black = |c: &Camera| {
        let i = DngReader::open(&c.path("photo.dng")).unwrap().info().clone();
        (i.black_level[0], i.white_level)
    };
    // The short exposure says 1000, the night photo is at 800: the photo wins,
    // and the next ones keep the same value
    let c = Camera::new(&["imx294", "noir-court"]);
    for shutter in ["20000", "20000", "500000"] {
        ok(&c.shoot(&format!("--shutter {shutter} --gain 4.0 --raw")));
        let (b, white) = black(&c);
        assert!((798.0..812.0).contains(&b), "{b}");
        assert_eq!(white, Some(16_383));
    }
    // A saturated star comes and goes: same scale for the photo and its black
    let c = Camera::new(&["imx294"]);
    for full in [false, true, false] {
        if full { std::fs::write(c.path("faux").join("sature"), "").unwrap() } else { let _ = std::fs::remove_file(c.path("faux").join("sature")); }
        ok(&c.shoot("--shutter 1000000 --gain 8.0 --raw"));
        let (b, white) = black(&c);
        assert!((b - 800.0).abs() < 4.0, "{b}");
        assert_eq!(white, Some(16_383));
    }
}

#[test]
fn a_reset_that_fails_says_so() {
    let o = Command::new(native().join("aurion-asi")).args(["reset", "999", "999"]).output().unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).starts_with("asi: reset refused"));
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

/// Photos back to back: the exposure runs while Aurion works on the photo
/// before. The library and its folder come from the environment, set once.
#[tokio::test(flavor = "multi_thread")]
async fn exposures_run_while_the_photo_before_is_developed() {
    use aurion::adapters::zwo_session::{Request, ZwoSession};
    let c = Camera::new(&[]);
    std::env::set_var("AURION_ASI", native().join("aurion-asi"));
    std::env::set_var("AURION_FAUX_ASI", c.path("faux"));
    let frame = c.path("ahead.raw");
    let mut session = ZwoSession::default();
    let mut shoot = async |ms: u64, gain: f64, bias: bool, max_age: Duration| {
        let start = Instant::now();
        let request = Request { exposure_us: ms * 1000, gain, out: &frame, bias, max_age };
        let r = session.shoot(&request, Duration::from_secs(20)).await?;
        Ok::<_, String>((serde_json::from_str::<serde_json::Value>(&r).unwrap(), start.elapsed(), r))
    };
    let fresh = Duration::from_secs(10);

    let (r, spent, text) = shoot(1500, 8.0, true, fresh).await.unwrap();
    assert!(r["chained"] == false && spent >= Duration::from_millis(1500), "{:?} {}", spent, r);
    assert!((r["bias_mean"].as_f64().unwrap() / 16.0 - 200.0).abs() < 1.0);

    // Developed by `zwo-still` from the files, like a photo of its own
    std::fs::write(c.path("report.json"), text).unwrap();
    let options = format!("--shutter 1500000 --gain 8.0 --raw --width 1920 --frame {} --report {}", frame.display(), c.path("report.json").display());
    ok(&c.shoot(&options));
    assert_eq!(image::open(c.path("photo.jpg")).unwrap().to_rgb8().dimensions(), (1920, 1080));
    assert_eq!(DngReader::open(&c.path("photo.dng")).unwrap().info().width, 3840);
    assert!(!frame.exists());

    // Slightly different settings: the photo taken ahead serves, with its own
    tokio::time::sleep(Duration::from_millis(1600)).await;
    let (r, spent, _) = shoot(1600, 8.2, false, fresh).await.unwrap();
    assert!(r["chained"] == true && r["exposure_us"] == 1_500_000, "{}", r);
    assert!(spent < Duration::from_millis(1200), "attente {:?}", spent);
    // Very different settings, then a photo too old: taken again
    let (r, ..) = shoot(300, 8.0, false, fresh).await.unwrap();
    assert!(r["chained"] == false && r["exposure_us"] == 300_000, "{}", r);
    tokio::time::sleep(Duration::from_millis(600)).await;
    let (r, ..) = shoot(300, 8.0, false, Duration::from_millis(100)).await.unwrap();
    assert_eq!(r["chained"], false, "{}", r);

    // One exposure lost on the USB link: taken again at once, and said
    assert!(r.get("retaken").is_none(), "{}", r);
    std::fs::write(c.path("faux/une-perdue"), "").unwrap();
    let (r, _, text) = shoot(700, 8.0, false, fresh).await.unwrap();
    assert_eq!(r["retaken"], 1, "{}", r);
    std::fs::write(c.path("report.json"), text).unwrap();
    ok(&c.shoot(&format!("--shutter 700000 --gain 8.0 --frame {} --report {}", frame.display(), c.path("report.json").display())));
    assert_eq!(aurion::core::rpicam_metadata::read(&c.path("photo.json")).retaken, Some(1));
    // A dead link loses everything until the camera is opened again
    std::fs::write(c.path("faux/perdue"), "").unwrap();
    assert!(shoot(300, 8.0, false, fresh).await.unwrap_err().starts_with("asi: exposure failed"));
    std::fs::remove_file(c.path("faux/perdue")).unwrap();
    let (r, ..) = shoot(300, 8.0, false, fresh).await.unwrap();
    assert!(r["chained"] == false && r.get("retaken").is_none(), "new program: {}", r);

    // Unplugged, then plugged back in: a new program each time
    std::fs::write(c.path("faux/absente"), "").unwrap();
    let e = shoot(300, 8.0, false, fresh).await.unwrap_err();
    assert!(e.starts_with("asi: camera lost"), "{}", e);
    let e = shoot(300, 8.0, false, fresh).await.unwrap_err();
    assert!(e.starts_with("asi: no camera"), "{}", e);
    std::fs::remove_file(c.path("faux/absente")).unwrap();
    shoot(300, 8.0, false, fresh).await.unwrap();
    let start = Instant::now();
    session.close().await;
    assert!(start.elapsed() < Duration::from_secs(1), "caméra libérée proprement");
}
