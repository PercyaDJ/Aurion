//! Less noisy RAW of an aurora: the photo merged with those taken just
//! before and after ("version propre"). The originals are only read.
//!
//! A plain average smears whatever moves. Here the chosen photo is the
//! reference, and every neighbour is accepted **place by place**, only where
//! it shows the same thing within the noise:
//! - the mean difference over a [`2 × RADIUS + 1`]² patch of each colour must
//!   stay below a few times what noise alone gives. A ray that moved, a cloud
//!   or a car light fails: that place keeps the reference, noise included;
//! - a single pixel far from the reference (star that turned, satellite,
//!   cosmic ray) is refused too.
//!
//! So nothing needs aligning: landscape, quiet sky and slow glow are averaged,
//! stars and fast rays stay as they are in the reference.
//!
//! Nothing here is tied to one sensor: the noise is measured on the photos
//! themselves (difference of two of them, neighbouring pixels subtracted, so
//! that neither the scene nor its slow changes count), and the size, the levels
//! and the Bayer pattern are read from the DNG.
//!
//! Output: a DNG, copy of the reference with new pixel values, so a RAW
//! developer opens it with the same colours. The files are read by bands of
//! rows: memory does not depend on the number of photos.

use std::path::{Path, PathBuf};

use crate::core::dng::{DngInfo, DngReader};
use crate::core::layout::{self, CLEAN_DIR, CLEAN_TAG, RAW_DIR};
use crate::core::models::SessionEvent;
use crate::core::siril_script::{choose_master, DarkChoice};

/// Neighbours merged at most, and how far in time (each side).
pub const MAX_NEIGHBOURS: usize = 8;
pub const MAX_GAP_SECS: i64 = 90;
/// ISO and exposure may differ by this ratio: closer settings have the same
/// noise and the same motion blur.
const MAX_SETTINGS_RATIO: f64 = 1.15;

/// Patch of the motion test: `2 × RADIUS + 1` pixels of one colour per side.
const RADIUS: usize = 3;
/// Mean difference of a patch, in standard deviations: full weight below,
/// none above.
const PATCH_FULL: f32 = 2.5;
const PATCH_NONE: f32 = 5.0;
/// Single pixel, in standard deviations.
const PIXEL_NONE: f32 = 4.5;
/// Brightness difference always tolerated (gain steps, lamp flicker).
const LEVEL_TOLERANCE: f32 = 0.005;
/// Bayer cells (2 × 2 pixels) processed at a time.
const BAND_CELLS: usize = 32;

/// One neighbour, with the factor that brings it to the exposure of the
/// reference.
#[derive(Debug, Clone, PartialEq)]
pub struct Neighbour {
    pub path: PathBuf,
    pub scale: f32,
}

/// What is known of a RAW of the night, from `event.jsonl`.
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    pub path: PathBuf,
    /// Seconds, any origin.
    pub at: i64,
    pub iso: u32,
    pub shutter_us: u64,
}

/// Neighbours of `shots[index]`: the closest in time taken with nearly the
/// same settings.
pub fn neighbours(shots: &[Shot], index: usize) -> Vec<Neighbour> {
    let r = &shots[index];
    let close = |a: f64, b: f64| a > 0.0 && b > 0.0 && (a / b).max(b / a) <= MAX_SETTINGS_RATIO;
    let mut near: Vec<(i64, usize)> = shots
        .iter()
        .enumerate()
        .filter(|(i, s)| *i != index && close(s.iso as f64, r.iso as f64) && close(s.shutter_us as f64, r.shutter_us as f64))
        .map(|(i, s)| ((s.at - r.at).abs(), i))
        .filter(|(gap, _)| *gap <= MAX_GAP_SECS)
        .collect();
    near.sort();
    let light = |s: &Shot| s.iso as f64 * s.shutter_us as f64;
    near.iter()
        .take(MAX_NEIGHBOURS)
        .map(|&(_, i)| Neighbour { path: shots[i].path.clone(), scale: (light(r) / light(&shots[i])) as f32 })
        .collect()
}

/// Result of a merge.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct MergeStats {
    /// Photos read, the reference included.
    pub frames: usize,
    /// Noise divided by this much, averaged over the image (√N at best).
    pub gain: f64,
    /// Share of the image left as in the reference (%): movement, stars.
    pub kept_percent: f64,
}

/// Variance of the difference of two photos: `base + slope × signal`.
#[derive(Debug, Clone, Copy)]
struct Noise {
    base: f32,
    slope: f32,
}

impl Noise {
    fn variance(&self, signal: f32) -> f32 {
        self.base + self.slope * signal.max(0.0)
    }
}

/// Rows of cells of one photo, split in the four positions of the Bayer cell,
/// black level removed.
struct Cells {
    planes: [Vec<f32>; 4],
}

struct Source {
    reader: DngReader<std::io::BufReader<std::fs::File>>,
    black: [f32; 4],
    scale: f32,
    name: String,
}

impl Source {
    fn open(path: &Path, scale: f32) -> Result<Self, String> {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let reader = DngReader::open(path).map_err(|e| format!("{} : {}", name, e))?;
        let black = black_levels(reader.info());
        Ok(Self { reader, black, scale, name })
    }

    /// Cell rows `from..to`. `dark` is the master dark (raw values).
    fn cells(&mut self, from: usize, to: usize, dark: Option<&[u16]>) -> Result<Cells, String> {
        let w = self.reader.info().width as usize;
        let rows = (to - from) * 2;
        let mut px = vec![0u16; rows * w];
        self.reader.read_rows(from as u32 * 2, rows as u32, &mut px).map_err(|e| format!("{} : {}", self.name, e))?;
        let cw = w / 2;
        let planes = std::array::from_fn(|p| {
            let (dy, dx) = (p / 2, p % 2);
            let mut out = Vec::with_capacity((to - from) * cw);
            for cy in 0..to - from {
                let row = (cy * 2 + dy) * w;
                for cx in 0..cw {
                    let i = row + cx * 2 + dx;
                    // A dark holds the black level too
                    let zero = dark.map_or(self.black[p], |d| d[from * 2 * w + i] as f32);
                    out.push((px[i] as f32 - zero) * self.scale);
                }
            }
            out
        });
        Ok(Cells { planes })
    }
}

/// Black level of each position of the Bayer cell.
fn black_levels(info: &DngInfo) -> [f32; 4] {
    let (rh, rw) = (info.black_level_repeat.0.max(1) as usize, info.black_level_repeat.1.max(1) as usize);
    std::array::from_fn(|p| {
        let i = (p / 2 % rh) * rw + p % 2 % rw;
        info.black_level.get(i).copied().unwrap_or_else(|| info.black_level_mean()) as f32
    })
}

/// Mean over a square of `2 × RADIUS + 1`, cut at the borders.
fn box_mean(src: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut sum = vec![0f64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut line = 0.0;
        for x in 0..w {
            line += src[y * w + x] as f64;
            sum[(y + 1) * (w + 1) + x + 1] = sum[y * (w + 1) + x + 1] + line;
        }
    }
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(RADIUS), (y + RADIUS + 1).min(h));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(RADIUS), (x + RADIUS + 1).min(w));
            let s = sum[y1 * (w + 1) + x1] - sum[y0 * (w + 1) + x1] - sum[y1 * (w + 1) + x0] + sum[y0 * (w + 1) + x0];
            out.push((s / ((y1 - y0) * (x1 - x0)) as f64) as f32);
        }
    }
    out
}

fn median(v: &mut [f32]) -> f32 {
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, f32::total_cmp).1
}

/// Noise of the difference `other − reference`, from blocks spread over the
/// image. Neighbouring pixels are subtracted first: what is left is noise,
/// even where an aurora moved.
fn measure_noise(reference: &mut Source, other: &mut Source, ch: usize, dark: Option<&[u16]>) -> Result<Noise, String> {
    const BLOCK: usize = 16;
    const ROWS: usize = 96;
    const BINS: usize = 12;
    let mut blocks: Vec<(f32, f32)> = Vec::new(); // (signal, variance)
    let step = (ch / ROWS).max(1);
    for cy in (0..ch).step_by(step) {
        let (r, o) = (reference.cells(cy, cy + 1, dark)?, other.cells(cy, cy + 1, dark)?);
        for (rp, op) in r.planes.iter().zip(&o.planes) {
            for (rb, ob) in rp.as_chunks::<BLOCK>().0.iter().zip(op.as_chunks::<BLOCK>().0) {
                let d: Vec<f32> = rb.iter().zip(ob).map(|(a, b)| b - a).collect();
                let sq = d.windows(2).map(|p| (p[1] - p[0]).powi(2)).sum::<f32>() / (BLOCK - 1) as f32;
                blocks.push((rb.iter().sum::<f32>() / BLOCK as f32, sq / 2.0));
            }
        }
    }
    if blocks.is_empty() {
        return Err("image trop petite".into());
    }
    blocks.sort_by(|a, b| a.0.total_cmp(&b.0));
    let points: Vec<(f64, f64)> = blocks
        .chunks(blocks.len().div_ceil(BINS))
        .map(|c| {
            let mid = |f: fn(&(f32, f32)) -> f32| median(&mut c.iter().map(f).collect::<Vec<_>>()) as f64;
            (mid(|b| b.0), mid(|b| b.1))
        })
        .collect();
    let n = points.len() as f64;
    let (mx, my) = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
    let sxx = points.iter().map(|p| (p.0 - mx).powi(2)).sum::<f64>();
    let sxy = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f64>();
    let slope = if sxx > 1.0 { (sxy / sxx).max(0.0) } else { 0.0 };
    // 0.2: rounding of two values to whole numbers
    Ok(Noise { base: (my - slope * mx.max(0.0)).max(0.2) as f32, slope: slope as f32 })
}

/// Merge `neighbours` into `reference` and write the result in `out`.
/// `dark`: raw values of the master dark at the same settings, same size, rows
/// from the top. Blocking (about a second per photo on a PC, more on a Pi).
pub fn merge(reference: &Path, neighbours: &[Neighbour], dark: Option<&[u16]>, out: &Path, mut progress: impl FnMut(u32, u32)) -> Result<MergeStats, String> {
    if neighbours.is_empty() {
        return Err("aucune photo voisine aux mêmes réglages".into());
    }
    let mut r = Source::open(reference, 1.0)?;
    let info = r.reader.info().clone();
    if info.bayer_pattern().is_none() {
        return Err("capteur sans matrice de Bayer 2 × 2".into());
    }
    let (w, h) = (info.width as usize, info.height as usize);
    if dark.is_some_and(|d| d.len() != w * h) {
        return Err("master dark d'une autre taille".into());
    }
    let (cw, ch) = (w / 2, h / 2);
    let mut others = Vec::with_capacity(neighbours.len());
    for n in neighbours {
        let s = Source::open(&n.path, n.scale)?;
        let i = s.reader.info();
        if (i.width, i.height, &i.cfa_pattern) != (info.width, info.height, &info.cfa_pattern) {
            return Err(format!("{} : taille ou matrice de Bayer différente", s.name));
        }
        others.push(s);
    }
    let noise = measure_noise(&mut r, &mut others[0], ch, dark)?;

    // Same temporary name as the other files of a night: a power cut leaves
    // nothing visible (`layout::remove_partial_files`)
    let tmp = out.with_file_name(format!(".{}.part", out.file_name().unwrap_or_default().to_string_lossy()));
    let written = (|| {
        // Where the rows go: not the same place as in a compressed reference
        let target = crate::core::dng::copy_editable(reference, &tmp).map_err(|e| e.to_string())?;
        let mut file = std::fs::OpenOptions::new().write(true).open(&tmp).map_err(|e| e.to_string())?;
        let (mut gain, mut kept) = (0f64, 0u64);
        let white = info.white_level.unwrap_or(u16::MAX as u32).min(u16::MAX as u32) as f32;
        let mut top = 0;
        while top < ch {
            let bottom = (top + BAND_CELLS).min(ch);
            let (from, to) = (top.saturating_sub(RADIUS), (bottom + RADIUS).min(ch));
            let rows = to - from;
            let base = r.cells(from, to, dark)?;
            // Expected variance of a difference, per pixel
            let level: [Vec<f32>; 4] = std::array::from_fn(|p| box_mean(&base.planes[p], cw, rows));
            let mut sum = base.planes.clone();
            let mut weight = vec![1f32; cw * rows];
            let mut squares = vec![1f32; cw * rows];
            let patch = ((2 * RADIUS + 1) * (2 * RADIUS + 1)) as f32;
            for o in &mut others {
                let other = o.cells(from, to, dark)?;
                let mut accept = vec![1f32; cw * rows];
                for p in 0..4 {
                    let diff: Vec<f32> = other.planes[p].iter().zip(&base.planes[p]).map(|(a, b)| a - b).collect();
                    let mean = box_mean(&diff, cw, rows);
                    for i in 0..cw * rows {
                        let sd = noise.variance(level[p][i]).sqrt();
                        let drift = (mean[i].abs() - LEVEL_TOLERANCE * level[p][i].max(0.0)).max(0.0) / (sd / patch.sqrt());
                        let ok = ((PATCH_NONE - drift) / (PATCH_NONE - PATCH_FULL)).clamp(0.0, 1.0);
                        let ok = if diff[i].abs() > PIXEL_NONE * sd { 0.0 } else { ok };
                        accept[i] = accept[i].min(ok);
                    }
                }
                for i in 0..cw * rows {
                    let a = accept[i];
                    weight[i] += a;
                    squares[i] += a * a;
                }
                for (s, v) in sum.iter_mut().zip(&other.planes) {
                    for i in 0..cw * rows {
                        s[i] += accept[i] * v[i];
                    }
                }
            }
            // Untouched pixels (odd last column) come from the reference
            let mut px = vec![0u16; (bottom - top) * 2 * w];
            r.reader.read_rows(top as u32 * 2, ((bottom - top) * 2) as u32, &mut px).map_err(|e| e.to_string())?;
            for cy in top..bottom {
                for cx in 0..cw {
                    let i = (cy - from) * cw + cx;
                    gain += (weight[i] as f64) / (squares[i] as f64).sqrt();
                    kept += (weight[i] < 1.5) as u64;
                    for (p, s) in sum.iter().enumerate() {
                        let at = ((cy - top) * 2 + p / 2) * w + cx * 2 + p % 2;
                        // A saturated pixel stays saturated, dark or not
                        if (px[at] as f32) < white {
                            px[at] = (s[i] / weight[i] + r.black[p]).round().clamp(0.0, white) as u16;
                        }
                    }
                }
            }
            target.write_rows(&mut file, top as u32 * 2, &px).map_err(|e| e.to_string())?;
            top = bottom;
            progress(top as u32, ch as u32);
        }
        file.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, out).map_err(|e| e.to_string())?;
        let cells = (cw * ch) as f64;
        Ok(MergeStats { frames: neighbours.len() + 1, gain: gain / cells, kept_percent: kept as f64 / cells * 100.0 })
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// A dark taken further than this from the temperature of the photo would add
/// a wrong pattern: none is used (°C).
const MAX_DARK_TEMP_GAP: f64 = 10.0;

/// "Version propre" of one photo of a night.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct CleanPhoto {
    pub filename: String,
    /// Name of the master dark subtracted.
    pub dark: Option<String>,
    /// `None`: the file existed already.
    pub stats: Option<MergeStats>,
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with('.')).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Master dark for these settings, when there is one near this temperature.
fn matching_dark(master_dir: &Path, ev: &SessionEvent) -> Option<(String, Vec<u16>)> {
    let temp = ev.sensor_temp_c?;
    let name = match choose_master(&names_in(master_dir), ev.iso, ev.exposure_us, Some(temp)) {
        DarkChoice::Exact(n) | DarkChoice::Closest(n) => n,
        DarkChoice::Missing(_) => return None,
    };
    let dark_temp: f64 = name.strip_suffix(".fits")?.rsplit_once("_T")?.1.parse().ok()?;
    if (dark_temp - temp).abs() > MAX_DARK_TEMP_GAP {
        return None;
    }
    let file = std::io::BufReader::new(std::fs::File::open(master_dir.join(&name)).ok()?);
    let (_, _, values) = crate::core::fits::read_u16_bottom_up(file).ok()?;
    Some((name, values))
}

/// Merge a photo of `night_dir` (JPG or DNG name) with its neighbours, into
/// `PROPRE/`. Blocking.
pub fn clean_photo(night_dir: &Path, name: &str, progress: impl FnMut(u32, u32)) -> Result<CleanPhoto, String> {
    let number = layout::parse_frame_number(name).ok_or("nom de photo inconnu")?;
    let done = names_in(&night_dir.join(CLEAN_DIR));
    if let Some(f) = done.into_iter().find(|f| layout::parse_frame_number(f) == Some(number)) {
        return Ok(CleanPhoto { filename: f, dark: None, stats: None });
    }
    let log = std::fs::read_to_string(night_dir.join("event.jsonl")).map_err(|_| "journal de la nuit absent")?;
    let events: std::collections::HashMap<u64, SessionEvent> = log
        .lines()
        .filter_map(|l| serde_json::from_str::<SessionEvent>(l).ok())
        .filter_map(|e| Some((e.frame_number?, e)))
        .collect();
    let raw_dir = night_dir.join(RAW_DIR);
    let mut index = None;
    let mut shots = Vec::new();
    for file in names_in(&raw_dir) {
        let (Some(n), Some(at)) = (layout::parse_frame_number(&file), layout::parse_image_timestamp(&file)) else { continue };
        let Some(ev) = events.get(&n).filter(|_| layout::is_raw(&file)) else { continue };
        if n == number {
            index = Some(shots.len());
        }
        shots.push(Shot {
            at: at.duration_since(crate::core::time::CivilDateTime::MIN).as_secs(),
            // Really applied, when the camera says it
            iso: ev.analogue_gain.map_or(ev.iso, |g| (g * 100.0).round() as u32),
            shutter_us: ev.exposure_applied_us.unwrap_or(ev.exposure_us),
            path: raw_dir.join(file),
        });
    }
    let index = index.ok_or("pas de RAW pour cette photo")?;
    let near = neighbours(&shots, index);
    if near.is_empty() {
        return Err("aucun autre RAW aux mêmes réglages dans les 90 secondes autour".into());
    }
    let reference = &shots[index].path;
    let master_dir = night_dir.join("../../darks/master");
    let size = DngReader::open(reference).map(|r| r.info().width as usize * r.info().height as usize).unwrap_or(0);
    let dark = matching_dark(&master_dir, &events[&number]).filter(|(_, v)| v.len() == size);

    let stem = reference.file_stem().unwrap_or_default().to_string_lossy();
    let filename = format!("{}{}{}.dng", stem, CLEAN_TAG, near.len() + 1);
    let dir = night_dir.join(CLEAN_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stats = merge(reference, &near, dark.as_ref().map(|d| d.1.as_slice()), &dir.join(&filename), progress)?;
    Ok(CleanPhoto { filename, dark: dark.map(|d| d.0), stats: Some(stats) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::denoise::XorShift;
    use crate::core::dng::{test_dng_bytes, DngLayout};

    const W: u32 = 256;
    const H: u32 = 192;

    /// Clean scene at frame `t`: dark landscape, sky, a green ray that moves
    /// 6 pixels per frame, a star that turns by 3 pixels per frame.
    fn scene(t: i32, x: u32, y: u32) -> f64 {
        let green = (x % 2) != (y % 2);
        if y > 140 {
            return 12.0 + (x / 32 % 2) as f64 * 30.0;
        }
        let ray = (-((x as f64 - 128.0 - 6.0 * t as f64) / 5.0).powi(2)).exp() * if green { 500.0 } else { 90.0 };
        let (dx, dy) = (x as i32 - 40 - 3 * t, y as i32 - 40);
        let star = if dx.abs() <= 1 && dy.abs() <= 1 { 900.0 } else { 0.0 };
        60.0 + ray + star
    }

    struct Night {
        dir: tempfile::TempDir,
        shots: Vec<Neighbour>,
    }

    /// `opt`: levels and Bayer pattern of the sensor, `hot`: fixed pattern.
    fn night(n: i32, opt: &DngLayout, read_noise: f64, hot: f64) -> Night {
        let dir = tempfile::tempdir().unwrap();
        let mut rng = XorShift::new(7);
        let shots = (0..n)
            .map(|k| {
                let t = if k % 2 == 0 { k / 2 } else { -(k + 1) / 2 }; // 0, -1, 1, -2...
                let px: Vec<u16> = (0..W * H)
                    .map(|i| {
                        let s = scene(t, i % W, i / W);
                        let v = opt.black_level[0] + s + fixed(i, hot) + (read_noise.powi(2) + 1.5 * s).sqrt() * rng.gaussian();
                        v.round().clamp(0.0, opt.white_level as f64) as u16
                    })
                    .collect();
                let path = dir.path().join(format!("{}.dng", k));
                std::fs::write(&path, test_dng_bytes(W, H, &px, opt)).unwrap();
                Neighbour { path, scale: 1.0 }
            })
            .collect();
        Night { dir, shots }
    }

    fn fixed(i: u32, hot: f64) -> f64 {
        if i.is_multiple_of(97) { hot } else { 0.0 }
    }

    fn pixels(path: &Path) -> Vec<u16> {
        let mut r = DngReader::open(path).unwrap();
        let mut px = vec![0; (W * H) as usize];
        r.read_rows(0, H, &mut px).unwrap();
        px
    }

    /// RMS error against the clean reference scene where `keep(x, y)`.
    fn error(px: &[u16], black: f64, keep: impl Fn(u32, u32) -> bool) -> f64 {
        let e: Vec<f64> = (0..W * H)
            .filter(|i| keep(i % W, i / W))
            .map(|i| (px[i as usize] as f64 - black - scene(0, i % W, i / W)).powi(2))
            .collect();
        (e.iter().sum::<f64>() / e.len() as f64).sqrt()
    }

    #[test]
    fn noise_goes_down_and_moving_rays_stay_sharp() {
        // HQ Camera, then another sensor: 14 bits, other levels and colours
        let other = DngLayout { cfa_pattern: [2, 1, 1, 0], black_level: [512.0; 4], white_level: 16383, rows_per_strip: 7, big_endian: true, compressed: false };
        for (opt, read) in [(DngLayout::default(), 12.0), (other, 5.0)] {
            let n = night(9, &opt, read, 0.0);
            let out = n.dir.path().join("out.dng");
            let stats = merge(&n.shots[0].path, &n.shots[1..], None, &out, |_, _| {}).unwrap();
            let (before, after) = (pixels(&n.shots[0].path), pixels(&out));
            let black = opt.black_level[0];
            let still = |x: u32, y: u32| y > 146 || (x > 190 && y < 134);
            let (a, b) = (error(&before, black, still), error(&after, black, still));
            assert!(b < a / 2.5, "quiet sky and landscape: {:.2} -> {:.2}", a, b);
            let ray = |x: u32, y: u32| (100..156).contains(&x) && y < 134;
            let (a, b) = (error(&before, black, ray), error(&after, black, ray));
            assert!(b < a * 1.02, "the ray is never worse than in the reference: {:.2} -> {:.2}", a, b);
            let star = |x: u32, y: u32| (24..58).contains(&x) && (37..44).contains(&y);
            let (a, b) = (error(&before, black, star), error(&after, black, star));
            assert!(b < a * 1.02, "one star, not a trail: {:.2} -> {:.2}", a, b);
            assert!(stats.gain > 1.8 && stats.gain <= 3.0 && stats.kept_percent > 5.0, "{:?}", stats);

            // A plain average ruins the ray: the test scene is a fair one
            let all: Vec<Vec<u16>> = n.shots.iter().map(|s| pixels(&s.path)).collect();
            let mean: Vec<u16> = (0..before.len()).map(|i| (all.iter().map(|p| p[i] as u32).sum::<u32>() / 9) as u16).collect();
            assert!(error(&mean, black, ray) > 3.0 * a);
        }
    }

    #[test]
    fn the_master_dark_removes_the_fixed_pattern() {
        let opt = DngLayout::default();
        let n = night(5, &opt, 6.0, 200.0);
        let dark: Vec<u16> = (0..W * H).map(|i| (256.0 + fixed(i, 200.0)) as u16).collect();
        let out = n.dir.path().join("out.dng");
        let still = |x: u32, y: u32| x > 190 && y < 134;
        merge(&n.shots[0].path, &n.shots[1..], None, &out, |_, _| {}).unwrap();
        let without = error(&pixels(&out), 256.0, still);
        merge(&n.shots[0].path, &n.shots[1..], Some(&dark), &out, |_, _| {}).unwrap();
        let with = error(&pixels(&out), 256.0, still);
        assert!(with < without / 2.0, "{:.2} -> {:.2}", without, with);
        assert!(merge(&n.shots[0].path, &n.shots[1..], Some(&dark[1..]), &out, |_, _| {}).is_err(), "dark of another size");
    }

    #[test]
    fn the_original_is_untouched_and_the_copy_keeps_its_structure() {
        let n = night(3, &DngLayout::default(), 10.0, 0.0);
        let before = std::fs::read(&n.shots[0].path).unwrap();
        let out = n.dir.path().join("out.dng");
        let mut last = (0, 0);
        merge(&n.shots[0].path, &n.shots[1..], None, &out, |a, b| last = (a, b)).unwrap();
        assert_eq!(last, (H / 2, H / 2));
        assert_eq!(std::fs::read(&n.shots[0].path).unwrap(), before);
        let info = |p: &Path| DngReader::open(p).unwrap().info().clone();
        assert_eq!(info(&out), info(&n.shots[0].path));
        assert_eq!(std::fs::metadata(&out).unwrap().len(), before.len() as u64);
        // Nothing to merge, or a broken neighbour: an error and no file
        std::fs::remove_file(&out).unwrap();
        assert!(merge(&n.shots[0].path, &[], None, &out, |_, _| {}).is_err());
        std::fs::write(&n.shots[2].path, b"II*\0broken").unwrap();
        assert!(merge(&n.shots[0].path, &n.shots[1..], None, &out, |_, _| {}).is_err());
        assert!(!out.exists() && !n.dir.path().join(".out.dng.part").exists());
    }

    #[test]
    fn neighbours_are_close_in_time_and_settings() {
        let shot = |at: i64, iso: u32, secs: u64| Shot { path: format!("{}", at).into(), at, iso, shutter_us: secs * 1_000_000 };
        let shots = [shot(0, 2200, 9), shot(12, 2200, 4), shot(24, 2200, 4), shot(36, 2000, 4), shot(48, 1100, 4), shot(200, 2200, 4)];
        let n = neighbours(&shots, 2);
        let names: Vec<_> = n.iter().map(|n| n.path.to_str().unwrap()).collect();
        assert_eq!(names, ["12", "36"], "neither the 9 s one, nor half the ISO, nor 3 minutes later");
        assert_eq!(n[0].scale, 1.0);
        assert!((n[1].scale - 1.1).abs() < 1e-6, "brought to the same brightness");
    }
}
