//! Whole path on synthetic nights: same file structure as rpicam-apps.

use aurion_studio::{clean, dng::Dng, night};
use std::path::{Path, PathBuf};

const W: usize = 512;
const H: usize = 384;
const GAIN: f64 = 3.4;

/// Reproducible noise.
struct Rng(u64);
impl Rng {
    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn normal(&mut self) -> f64 {
        (-2.0 * self.uniform().max(1e-300).ln()).sqrt() * (std::f64::consts::TAU * self.uniform()).cos()
    }
}

/// Light (electrons) of the scene at a pixel of the sensor; `t`: number of the photo.
fn scene(x: f64, y: f64, t: f64) -> f64 {
    let sky = 8.0 + 10.0 * x / W as f64;
    // Aurora: a narrow ray that jumps 60 pixels between two photos
    let ray = 50.0 * (-((x - 150.0 - 60.0 * t) / 12.0).powi(2)).exp() * if y > 190.0 { 1.0 } else { 0.0 };
    sky + ray + star(x, y)
}

fn star(x: f64, y: f64) -> f64 {
    40.0 * (-((x - 400.0).powi(2) + (y - 90.0).powi(2)) / 4.0).exp()
}

/// A DNG of the scene. `big`: byte order.
fn photo(t: f64, seed: u64, big: bool) -> Vec<u8> {
    let mut r = Rng(seed * 7919 + 1);
    let px: Vec<u16> = (0..W * H)
        .map(|i| {
            let e = scene((i % W) as f64, (i / W) as f64, t);
            (256.0 + GAIN * (e + e.sqrt() * r.normal() + 1.9 * r.normal())).round().clamp(0.0, 4095.0) as u16
        })
        .collect();
    dng(&px, big)
}

fn dng(px: &[u16], big: bool) -> Vec<u8> {
    let p16 = |v: u16| if big { v.to_be_bytes() } else { v.to_le_bytes() };
    let p32 = |v: u32| if big { v.to_be_bytes() } else { v.to_le_bytes() };
    let mut f = if big { b"MM\0*".to_vec() } else { b"II*\0".to_vec() };
    let raw = 8u32;
    let values = raw + (W * H * 2) as u32;
    // Black levels (4 RATIONAL), then exposure (RATIONAL), then the directories
    let (exposure, main) = (values + 32, values + 40);
    let (sub, exif) = (main + 2 + 2 * 12 + 4, main + 2 * (2 + 4) + (2 + 10) * 12);
    f.extend(p32(main));
    px.iter().for_each(|&v| f.extend(p16(v)));
    (0..4).for_each(|_| f.extend([p32(256_000), p32(1000)].concat()));
    f.extend([p32(10), p32(1)].concat());
    let long = |v: u32| p32(v).to_vec();
    let short = |v: u16| [p16(v), [0, 0]].concat();
    let mut dir = |fields: &[(u16, u16, u32, Vec<u8>)]| {
        f.extend(p16(fields.len() as u16));
        for (tag, kind, n, v) in fields {
            f.extend([&p16(*tag)[..], &p16(*kind), &p32(*n), v].concat());
        }
        f.extend(p32(0));
    };
    dir(&[(330, 4, 1, long(sub)), (34665, 4, 1, long(exif))]);
    dir(&[
        (256, 4, 1, long(W as u32)),
        (257, 4, 1, long(H as u32)),
        (258, 3, 1, short(16)),
        (262, 3, 1, short(32803)),
        (273, 4, 1, long(raw)),
        (279, 4, 1, long((W * H * 2) as u32)),
        (33422, 1, 4, vec![2, 1, 1, 0]),
        (50714, 5, 4, long(values)),
        (50717, 4, 1, long(4095)),
        (259, 3, 1, short(1)),
    ]);
    dir(&[(33434, 5, 1, long(exposure)), (34855, 3, 1, short(800))]);
    f
}

fn night_of(n: usize, dir: &Path) -> Vec<PathBuf> {
    (0..n)
        .map(|i| {
            let p = dir.join(format!("aurora_20260306_23{:02}00_{:05}.dng", i, i));
            std::fs::write(&p, photo(i as f64, i as u64 + 1, false)).unwrap();
            p
        })
        .collect()
}

/// Root mean square gap with the noiseless scene, in electrons, and mean gap.
fn error(d: &Dng, t: f64, xs: std::ops::Range<usize>, ys: std::ops::Range<usize>) -> (f64, f64) {
    let px = d.pixels();
    let k = (d.white as f64 - d.black[0] as f64) / 3839.0 * GAIN;
    let (mut s, mut m, mut n) = (0.0, 0.0, 0.0);
    for y in ys {
        for x in xs.clone() {
            let e = (px[y * W + x] as f64 - d.black[0] as f64) / k - scene(x as f64, y as f64, t);
            (s, m, n) = (s + e * e, m + e, n + 1.0);
        }
    }
    ((s / n).sqrt(), m / n)
}

fn open(p: &Path) -> Dng {
    Dng::parse(std::fs::read(p).unwrap()).unwrap()
}

#[test]
fn cleans_a_night_without_ghosts_and_keeps_the_originals() {
    let dir = tempfile::tempdir().unwrap();
    let photos = night_of(5, dir.path());
    let before: Vec<_> = photos.iter().map(|p| std::fs::read(p).unwrap()).collect();
    let s = night::process(&photos, &night::Options::default(), |_, r| assert_eq!(r, Ok(true)));
    assert_eq!(s, night::Summary { done: 5, already: 0, failed: 0 });
    for (p, b) in photos.iter().zip(&before) {
        assert!(std::fs::read(p).unwrap() == *b, "original modifié");
    }

    let (a, b) = (open(&photos[2]), open(&night::output_of(&photos[2])));
    assert_eq!((b.width, b.height, b.cfa, b.light), (W, H, a.cfa, a.light));
    assert_eq!((b.white, b.black), (65_520, [4096.0; 4]));
    // Calm sky: noise divided by 4 at least, same brightness
    let (raw, clean) = (error(&a, 2.0, 20..350, 20..170), error(&b, 2.0, 20..350, 20..170));
    assert!(clean.0 < raw.0 / 4.0, "ciel : {:?} puis {:?}", raw, clean);
    assert!(clean.1.abs() < 0.5, "luminosité : {:?}", clean);
    // The ray of this photo (x = 270) is there, those of the others (210, 330) are not
    let (raw, ray) = (error(&a, 2.0, 255..285, 210..370), error(&b, 2.0, 255..285, 210..370));
    assert!(ray.0 < raw.0 / 2.0 && ray.1.abs() < 1.5, "rayon : {:?} puis {:?}", raw, ray);
    for ghost in [205..215, 325..335] {
        let g = error(&b, 2.0, ghost, 210..370);
        assert!(g.1.abs() < 1.0, "fantôme : {:?}", g);
    }
}

#[test]
fn keeps_the_stars() {
    let dir = tempfile::tempdir().unwrap();
    let photos = night_of(3, dir.path());
    night::process(&photos, &night::Options::default(), |_, _| ());
    let d = open(&night::output_of(&photos[1]));
    let px = d.pixels();
    let (mut seen, mut real) = (0.0, 0.0);
    for y in 86..95 {
        for x in 396..405 {
            let sky = 8.0 + 10.0 * x as f64 / W as f64;
            seen += (px[y * W + x] as f64 - 4096.0) / 16.0 / GAIN - sky;
            real += star(x as f64, y as f64);
        }
    }
    assert!((0.75..1.25).contains(&(seen / real)), "éclat gardé : {}", seen / real);
}

#[test]
fn second_run_only_does_what_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let photos = night_of(3, dir.path());
    night::process(&photos, &night::Options::default(), |_, _| ());
    std::fs::remove_file(night::output_of(&photos[1])).unwrap();
    let s = night::process(&photos, &night::Options::default(), |_, _| ());
    assert_eq!(s, night::Summary { done: 1, already: 2, failed: 0 });
    // The results are not taken for photos
    let found = night::find(dir.path()).unwrap();
    assert_eq!(found.values().map(Vec::len).collect::<Vec<_>>(), [3]);
}

#[test]
fn a_damaged_file_does_not_stop_the_night() {
    let dir = tempfile::tempdir().unwrap();
    let photos = night_of(3, dir.path());
    let whole = std::fs::read(&photos[1]).unwrap();
    std::fs::write(&photos[1], &whole[..whole.len() / 2]).unwrap();
    let s = night::process(&photos, &night::Options::default(), |_, _| ());
    assert_eq!(s, night::Summary { done: 2, already: 0, failed: 1 });
    assert!(!night::output_of(&photos[1]).exists());
}

#[test]
fn any_damage_is_an_error_not_a_crash() {
    let whole = photo(0.0, 3, false);
    let tail = whole.len() - 400;
    for cut in (0..200).chain(tail..whole.len()) {
        let _ = Dng::parse(whole[..cut].to_vec());
    }
    let mut r = Rng(5);
    for _ in 0..3000 {
        let mut bad = whole[tail..].to_vec();
        for _ in 0..3 {
            let i = (r.uniform() * bad.len() as f64) as usize;
            bad[i] = (r.uniform() * 256.0) as u8;
        }
        // Small file: header, then the directories moved after it would not be
        // read, so the damage is put back in place
        let mut f = whole.clone();
        f[tail..].copy_from_slice(&bad);
        if let Ok(d) = Dng::parse(f) {
            assert_eq!(d.pixels().len(), d.width * d.height);
        }
    }
}

#[test]
fn measures_the_noise_in_both_byte_orders() {
    for big in [false, true] {
        let p = clean::Photo::new(&Dng::parse(photo(0.0, 9, big)).unwrap());
        assert!((p.noise.gain as f64 - GAIN).abs() < 0.9, "{:?}", p.noise);
        // Variance at 13 electrons: what the noise reduction relies on
        let var = p.noise.gain as f64 * 13.0 * GAIN + p.noise.read as f64;
        let real = GAIN * GAIN * (13.0 + 1.9 * 1.9);
        assert!((var / real - 1.0).abs() < 0.1, "{} au lieu de {}", var, real);
    }
}

#[test]
fn same_version_as_aurion() {
    let root = include_str!("../../Cargo.toml");
    assert!(root.contains(&format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))), "versions différentes");
}
