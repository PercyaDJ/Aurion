//! `aurion zwo-still`: `rpicam-still` for a ZWO ASI USB camera.
//!
//! Same options and same files (JPEG with its EXIF thumbnail, DNG next to
//! it, metadata), so that everything that takes a photo in Aurion works with
//! both cameras. The exposure itself is done by `asi/aurion-asi`; this
//! command develops what comes out of it.
//!
//! Options without a meaning here are accepted and ignored: `-t`,
//! `--immediate`, `--mode`, `--ev`, `--denoise` (work of the Raspberry Pi
//! image processor), `--metadata-format` (always JSON).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use serde::Deserialize;

use crate::camera::ZwoCamera;
use crate::core::{develop, dng, jpeg};

/// Age after which the black level is measured again (it follows the
/// temperature of the sensor).
const BLACK_MAX_AGE: Duration = Duration::from_secs(20 * 60);

#[derive(Debug, Default, PartialEq)]
struct Options {
    output: PathBuf,
    metadata: Option<PathBuf>,
    shutter_us: u64,
    gain: f64,
    awb: String,
    raw: bool,
    /// Width and height of the EXIF thumbnail.
    thumb: Option<(u32, u32)>,
    roi: Option<String>,
    width: u32,
    /// Photo already taken (`adapters::zwo_session`): its pixels and the
    /// report of `aurion-asi`.
    frame: Option<PathBuf>,
    report: Option<PathBuf>,
    /// Focal length of the lens, written in the DNG.
    focal_um: Option<u32>,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut o = Options { gain: 1.0, awb: "daylight".into(), thumb: Some((320, 240)), ..Default::default() };
        let mut it = args.iter();
        while let Some(a) = it.next() {
            if matches!(a.as_str(), "--nopreview" | "--immediate") {
                continue;
            }
            if a == "--raw" {
                o.raw = true;
                continue;
            }
            let v = it.next().ok_or_else(|| format!("asi: valeur manquante pour {}", a))?;
            let bad = || format!("asi: valeur refusée : {} {}", a, v);
            match a.as_str() {
                "-o" => o.output = v.into(),
                "--metadata" => o.metadata = Some(v.into()),
                "--shutter" => o.shutter_us = v.parse().map_err(|_| bad())?,
                "--gain" => o.gain = v.parse().ok().filter(|g: &f64| g.is_finite() && *g > 0.0).ok_or_else(bad)?,
                "--awb" => o.awb = v.clone(),
                "--frame" => o.frame = Some(v.into()),
                "--report" => o.report = Some(v.into()),
                "--focal-um" => o.focal_um = Some(v.parse().map_err(|_| bad())?),
                "--roi" => o.roi = Some(v.clone()),
                "--width" => o.width = v.parse().map_err(|_| bad())?,
                "--thumb" if v == "none" => o.thumb = None,
                "--thumb" => {
                    let mut n = v.split(':').map(|x| x.parse::<u32>().ok().filter(|n| (16..=1024).contains(n)));
                    o.thumb = Some((n.next().flatten().ok_or_else(bad)?, n.next().flatten().ok_or_else(bad)?));
                }
                "-t" | "--mode" | "--height" | "--ev" | "--denoise" | "--metadata-format" => {}
                _ => return Err(format!("asi: option inconnue : {}", a)),
            }
        }
        if o.output.as_os_str().is_empty() || o.shutter_us == 0 {
            return Err("asi: -o et --shutter sont obligatoires".into());
        }
        Ok(o)
    }
}

/// What `aurion-asi capture` reports. Means are in 16-bit values.
#[derive(Debug, Clone, Deserialize)]
struct Report {
    #[serde(flatten)]
    camera: ZwoCamera,
    width: usize,
    height: usize,
    exposure_us: u64,
    gain: u32,
    #[serde(default)]
    offset: i64,
    mean: f64,
    temp_c: Option<f64>,
    bias_us: Option<f64>,
    bias_mean: Option<f64>,
    /// Time between the end of the exposure and the answer.
    #[serde(default)]
    age_ms: f64,
    /// Exposures lost on the USB link, then taken again.
    #[serde(default)]
    retaken: u32,
}

/// Gain of the camera (0.1 dB) for a gain of `rpicam-still` (×1 = ISO 100).
pub fn zwo_gain(gain: f64) -> u32 {
    (200.0 * gain.max(1.0).log10()).round() as u32
}

/// Gain (×) for a gain of the camera (0.1 dB).
fn linear_gain(zwo: u32) -> f64 {
    10f64.powf(zwo as f64 / 200.0)
}

/// Black level from the shortest exposure. Outdoors, by day, that exposure
/// still sees light: the light is proportional to the time, so the two
/// exposures give the level at time zero.
fn black_level(bias_mean: f64, bias_us: f64, mean: f64, exposure_us: f64) -> f64 {
    if exposure_us < bias_us * 4.0 {
        return bias_mean;
    }
    ((bias_mean * exposure_us - mean * bias_us) / (exposure_us - bias_us)).clamp(0.0, bias_mean)
}

/// Bring the samples back to the bits of the converter. ZWO cameras return
/// them shifted to 16 bits; checked on the data, not assumed (a full 65535 is
/// a saturated star, it says nothing). Returns the divisor applied.
fn to_native_bits(px: &mut [u16], bits: u32) -> u32 {
    let shift = 16u32.saturating_sub(bits);
    let low = (1u32 << shift) as u16 - 1;
    if shift == 0 || shift > 8 || px.iter().filter(|&&p| p != u16::MAX).fold(0, |a, &p| a | p) & low != 0 {
        return 1;
    }
    px.iter_mut().for_each(|p| *p >>= shift);
    1 << shift
}

/// Level of the darkest places of a photo: mean of each colour over blocks of
/// 64 x 64 pixels, then the darkest hundredth. Light only adds to the black
/// level, so the real one cannot be above.
fn darkest_level(px: &[u16], width: usize) -> Option<f64> {
    const BLOCK: usize = 64;
    let mut means = Vec::new();
    for rows in px.chunks_exact(width * BLOCK) {
        for x in (0..(width / BLOCK) * BLOCK).step_by(BLOCK) {
            let mut sum = [0u64; 4];
            for (y, row) in rows.chunks_exact(width).enumerate() {
                for (i, &p) in row[x..x + BLOCK].iter().enumerate() {
                    sum[(y & 1) * 2 + (i & 1)] += p as u64;
                }
            }
            means.push(sum.into_iter().min().unwrap_or(0) as f64 / (BLOCK * BLOCK / 4) as f64);
        }
    }
    means.sort_unstable_by(f64::total_cmp);
    means.get(means.len() / 100).copied()
}

/// Colour pattern of the DNG for the `ASI_BAYER_PATTERN` of the library.
fn cfa(bayer: u8) -> [u8; 4] {
    match bayer {
        1 => [2, 1, 1, 0], // BG
        2 => [1, 0, 2, 1], // GR
        3 => [1, 2, 0, 1], // GB
        _ => [0, 1, 1, 2], // RG
    }
}

fn capture(o: &Options, raw_file: &Path, bias: bool) -> Result<Report, String> {
    let program = crate::camera::asi_program();
    let mut cmd = Command::new(&program);
    cmd.arg("capture")
        .args(["--exposure-us", &o.shutter_us.to_string(), "--gain", &zwo_gain(o.gain).to_string()])
        .arg("--out")
        .arg(raw_file)
        .stdin(Stdio::null());
    if let Some(roi) = &o.roi {
        cmd.args(["--roi", roi]);
    }
    if bias {
        cmd.arg("--bias");
    }
    let out = cmd.output().map_err(|e| format!("asi: program missing: {}: {}", program.display(), e))?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if text.is_empty() { format!("asi: library stopped: {}", out.status) } else { text });
    }
    parse_report(&out.stdout)
}

fn parse_report(json: &[u8]) -> Result<Report, String> {
    serde_json::from_slice(json).map_err(|e| format!("asi: unreadable report: {}", e))
}

/// File that keeps the black level of this gain, next to the photos.
fn black_file(dir: &Path, gain: f64) -> PathBuf {
    dir.join(format!("aurion_zwo_noir16_{}.txt", zwo_gain(gain)))
}

/// The black level must be measured (again) with this photo.
pub fn wants_black(dir: &Path, gain: f64) -> bool {
    known_black(&black_file(dir, gain)).is_none()
}

/// Last black level measured at this gain, in the 16 bits of the library: the
/// scale of the samples can change from one photo to the next.
fn known_black(file: &Path) -> Option<f64> {
    let age = SystemTime::now().duration_since(file.metadata().ok()?.modified().ok()?).ok()?;
    (age < BLACK_MAX_AGE).then(|| std::fs::read_to_string(file).ok()?.trim().parse().ok())?
}

/// Run the command.
pub fn run(args: &[String]) -> Result<(), String> {
    let o = Options::parse(args)?;
    let dir = o.output.parent().map(Path::to_path_buf).unwrap_or_default();
    let raw_file = o.output.with_extension("asi.raw");
    let black_file = black_file(&dir, o.gain);
    let known = known_black(&black_file);
    let raw_file = o.frame.clone().unwrap_or(raw_file);
    let result = match &o.report {
        Some(file) => std::fs::read(file).map_err(|e| format!("asi: unreadable report: {}", e)).and_then(|b| parse_report(&b)),
        None => capture(&o, &raw_file, known.is_none()),
    };
    let result = result.and_then(|r| Ok((r, std::fs::read(&raw_file).map_err(|e| format!("asi: image missing: {}", e))?)));
    let _ = std::fs::remove_file(&raw_file);
    let (r, bytes) = result?;

    let cam = &r.camera;
    if !cam.color {
        return Err(format!("asi: monochrome: {}", cam.name));
    }
    let mut px: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|&b| u16::from_le_bytes(b)).collect();
    drop(bytes);
    if r.width < 16 || r.height < 16 || px.len() != r.width * r.height {
        return Err(format!("asi: image size: {} pixels for {}x{}", px.len(), r.width, r.height));
    }
    let divisor = to_native_bits(&mut px, cam.bits);
    let white = if divisor > 1 { (1 << cam.bits) - 1 } else { 65_535 };
    let keep = |b16: f64| {
        let _ = std::fs::write(&black_file, format!("{:.2}", b16));
        b16 / divisor as f64
    };
    let measured = match (known, r.bias_mean, r.bias_us) {
        (Some(b), ..) => b / divisor as f64,
        (None, Some(m), Some(us)) => keep(black_level(m, us, r.mean, r.exposure_us as f64)),
        _ => 0.0,
    };
    // A black level above the photo itself would crush the shadows for good.
    // One step of 12 bits is left for the noise. The lower value is kept for
    // the next photos too, so that a timelapse does not flicker.
    let black = match darkest_level(&px, r.width) {
        Some(low) if measured > low + (white as f64 + 1.0) / 4096.0 => keep(low * divisor as f64),
        _ => measured,
    };

    let kelvin = develop::awb_kelvin(&o.awb);
    let raw = develop::RawFrame { pixels: &px, width: r.width, height: r.height, cfa: cfa(cam.bayer), black, white };
    let taken = crate::core::time::now_local() - Duration::from_millis(r.age_ms.clamp(0.0, 60_000.0) as u64);
    let now = taken.strftime("%Y:%m:%d %H:%M:%S").to_string();
    let gain = linear_gain(r.gain);
    let iso = (gain * 100.0).round() as u32;

    // A smaller photo asked for the whole sensor: half size, 4 times less work
    let half = o.roi.is_none() && o.width > 0 && o.width as usize * 4 <= r.width * 3;
    let (rgb, w, h) = if half {
        develop::develop_half(&raw, kelvin)
    } else {
        (develop::develop(&raw, kelvin), r.width, r.height)
    };
    let (w, h) = (w as u32, h as u32);
    let photo = encode(&rgb, w, h)?;
    let img = image::RgbImage::from_raw(w, h, rgb).ok_or("asi: image size")?;
    let thumb = match o.thumb {
        Some((tw, th)) => {
            // Inside the box, proportions kept
            let k = (tw as f64 / w as f64).min(th as f64 / h as f64).min(1.0);
            let size = |v: u32| ((v as f64 * k).round() as u32).max(1);
            let small = image::imageops::thumbnail(&img, size(w), size(h));
            Some(encode(small.as_raw(), small.width(), small.height())?)
        }
        None => None,
    };
    drop(img);
    let exif = jpeg::ExifPhoto { make: "ZWO".into(), model: cam.name.clone(), date_time: now.clone(), exposure_us: r.exposure_us, iso };
    let photo = jpeg::insert_segment(&photo, &jpeg::build_exif(&exif, thumb.as_deref()));

    if o.raw {
        let (color_matrix, neutral) = develop::dng_colour(kelvin);
        let camera = dng::DngCamera {
            make: "ZWO".into(),
            model: cam.name.clone(),
            date_time: now,
            utc_offset: taken.strftime("%:z").to_string(),
            exposure_us: r.exposure_us,
            iso,
            color_matrix,
            neutral,
            focal_mm: o.focal_um.map(|um| um as f64 / 1000.0),
            pixel_um: Some(cam.pixel_um),
        };
        let layout = dng::DngLayout {
            cfa_pattern: raw.cfa,
            black_level: [black; 4],
            white_level: white,
            rows_per_strip: r.height as u32,
            big_endian: false,
            compressed: true,
        };
        let path = o.output.with_extension("dng");
        std::fs::File::create(&path)
            .and_then(|f| {
                let mut f = std::io::BufWriter::with_capacity(1 << 20, f);
                dng::write_dng(&mut f, r.width as u32, r.height as u32, &px, &layout, Some(&camera))?;
                std::io::Write::flush(&mut f)
            })
            .map_err(|e| format!("asi: DNG not written: {}", e))?;
    }
    if let Some(m) = &o.metadata {
        let mut v = serde_json::json!({
            "ExposureTime": r.exposure_us, "AnalogueGain": gain, "DigitalGain": 1.0,
            "Model": cam.name, "Offset": r.offset, "BlackLevel": black, "BlackLevelMeasured": measured,
        });
        if let Some(t) = r.temp_c {
            v["SensorTemperature"] = t.into();
        }
        if r.retaken > 0 {
            v["Retaken"] = r.retaken.into();
        }
        std::fs::write(m, v.to_string()).map_err(|e| format!("asi: metadata not written: {}", e))?;
    }
    std::fs::write(&o.output, photo).map_err(|e| format!("asi: photo not written: {}", e))
}

fn encode(rgb: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    crate::core::orchestrator::encode_jpeg(rgb, w, h).ok_or_else(|| "asi: JPEG encoding".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn accepts_the_options_aurion_gives_to_rpicam_still() {
        let o = Options::parse(&args(
            "--nopreview -o /tmp/a.jpg --metadata /tmp/a.json --metadata-format json --shutter 4000000 --gain 8.0 \
             --awb cloudy --ev 0 --denoise cdn_hq --thumb 320:240:90 --raw -t 100 --immediate --focal-um 7500",
        ))
        .unwrap();
        assert_eq!((o.shutter_us, o.gain, o.awb.as_str(), o.raw, o.thumb), (4_000_000, 8.0, "cloudy", true, Some((320, 240))));
        assert_eq!(o.focal_um, Some(7_500));
        let focus = crate::core::focus::rpicam_args(crate::camera::sensor(), "/tmp/f.jpg", "daylight", 2_000_000, 16.0);
        assert_eq!(Options::parse(&focus).unwrap().roi.as_deref(), Some("0.4,0.4,0.2,0.2"));
        for bad in ["-o a.jpg", "--shutter 5", "-o a.jpg --shutter x", "-o a.jpg --shutter 5 --gain nan", "-o a.jpg --shutter 5 --zoom 2", "-o"] {
            assert!(Options::parse(&args(bad)).unwrap_err().starts_with("asi: "), "{}", bad);
        }
    }

    #[test]
    fn gains() {
        assert_eq!((zwo_gain(1.0), zwo_gain(10.0), zwo_gain(0.5)), (0, 200, 0));
        assert!((linear_gain(zwo_gain(8.0)) - 8.0).abs() < 0.05);
    }

    #[test]
    fn black_level_by_night_and_by_day() {
        // Black 3200, light 2 per µs then 0.001 per µs
        assert!((black_level(3200.0 + 64.0, 32.0, 3200.0 + 2000.0, 1000.0) - 3200.0).abs() < 1e-6);
        assert!((black_level(3200.032, 32.0, 3200.0 + 4000.0, 4e6) - 3200.0).abs() < 0.01);
        assert_eq!(black_level(3300.0, 32.0, 65_535.0, 40.0), 3300.0);
    }

    #[test]
    fn native_bits_only_when_the_data_say_so() {
        let mut px = [3200, 65_520, 16];
        assert_eq!((to_native_bits(&mut px, 12), px), (16, [200, 4095, 1]));
        let mut px = [3201, 16];
        assert_eq!((to_native_bits(&mut px, 12), px), (1, [3201, 16]));
        assert_eq!(to_native_bits(&mut [5], 16), 1);
        // A star saturated at the very top does not change the scale
        let mut px = [3200, 65_535];
        assert_eq!((to_native_bits(&mut px, 14), px), (4, [800, 16_383]));
    }

    #[test]
    fn the_darkest_places_bound_the_black_level() {
        // Black 200, a bright sky, and one dark corner
        let mut px = vec![500u16; 640 * 640];
        (0..128).for_each(|y| px[y * 640..][..128].fill(200));
        assert_eq!(darkest_level(&px, 640), Some(200.0));
        assert_eq!(darkest_level(&px[..640 * 10], 640), None, "too small to say");
    }
}
