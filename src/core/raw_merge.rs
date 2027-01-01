//! Less noisy RAW of an aurora: the photo merged with those taken just
//! before and after ("version propre"). The originals are only read.
//!
//! A plain average smears whatever moves. Here the chosen photo is the
//! reference, and every neighbour is accepted **place by place**, only where
//! it shows the same thing within the noise:
//! - the mean difference over squares of 3, 7 and 17 Bayer cells, the four
//!   colours together, must stay below a few times what noise alone gives:
//!   small ones see a thin bright ray, large ones a faint and wide one;
//! - the whole series is looked at too: a ray too faint to show between two
//!   photos shows over nine. Where something moves, a neighbour must agree
//!   much better to be used;
//! - a single pixel far from the reference (star that turned, satellite,
//!   cosmic ray) is refused.
//!
//! So nothing has to be aligned: landscape, quiet sky and slow glow are
//! averaged, stars and fast rays stay as they are in the reference. Following
//! the rays from one photo to the next was tried and left out: it softened
//! them. A computer that knows the focal length first turns the sky of the
//! neighbours onto the reference (`core::sky_align`), so that the stars are
//! averaged too.
//!
//! Nothing here is tied to one sensor: the noise is measured on the photos
//! themselves (difference of two of them, neighbouring pixels subtracted, so
//! that neither the scene nor its slow changes count), and the size, the levels
//! and the Bayer pattern are read from the DNG.
//!
//! Output: a DNG, copy of the reference with new pixel values, so a RAW
//! developer opens it with the same colours. The files are read by bands of
//! rows: memory does not depend on the number of photos. A computer loads them
//! whole instead, uses all its cores, and also removes the noise left where
//! nothing could be merged ([`Options::computer`], `core::raw_denoise`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::core::dng::{DngInfo, DngReader};
use crate::core::layout::{self, CLEAN_DIR, CLEAN_TAG, RAW_DIR};
use crate::core::models::SessionEvent;
use crate::core::raw_denoise::{self, box_mean, Noise, Planes};
use crate::core::sky_align::{self, SkyStats};

/// Neighbours merged at most, and how far in time (each side).
pub const MAX_NEIGHBOURS: usize = 8;
pub const MAX_GAP_SECS: i64 = 90;
/// ISO and exposure may differ by this ratio: closer settings have the same
/// noise and the same motion blur.
const MAX_SETTINGS_RATIO: f64 = 1.15;

/// Squares of the motion test: `2 × radius + 1` cells per side.
const RADII: [usize; 3] = [1, 3, 8];
/// Rows of cells the merge depends on, each side.
const RADIUS: usize = RADII[2];
/// Mean difference of a square (root of a chi-square over four colours):
/// full weight below, none above.
const PATCH_FULL: f32 = 3.0;
const PATCH_NONE: f32 = 4.5;
/// Same, where the series shows that something moves.
const MOVING_FULL: f32 = 2.0;
const MOVING_NONE: f32 = 2.6;
/// Spread of the series, in standard deviations above noise alone: quiet
/// below, moving above.
const SERIES_QUIET: f32 = 3.0;
const SERIES_MOVING: f32 = 7.0;
/// Single pixel, in standard deviations.
const PIXEL_NONE: f32 = 4.5;
/// Brightness difference always tolerated (gain steps, lamp flicker).
const LEVEL_TOLERANCE: f32 = 0.005;

/// A star keeps its merged values where the noise left (variance, share of
/// that of one photo) is below the first, none above the second.
const STAR_FULL: f32 = 0.2;
const STAR_NONE: f32 = 0.4;

/// How a merge runs.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub threads: usize,
    /// Share of the remaining noise removed afterwards (0 to 1), none: merge only.
    pub denoise: Option<f32>,
    /// Follow the stars from one photo to the next, when the focal length is
    /// known (photos in memory only).
    follow_stars: bool,
    /// Focal length of the lens (mm), otherwise the one written in the DNG.
    focal_mm: Option<f64>,
    /// Bayer cells (2 × 2 pixels) processed at a time by each thread.
    band_cells: usize,
}

impl Options {
    /// On the camera: little memory, merge only.
    pub fn camera() -> Self {
        Self { threads: 1, denoise: None, follow_stars: false, focal_mm: None, band_cells: 32 }
    }

    /// On a computer, the day after.
    pub fn computer(threads: usize, denoise: f32) -> Self {
        Self { threads: threads.max(1), denoise: Some(denoise.clamp(0.0, 1.0)), follow_stars: true, focal_mm: None, band_cells: 256 }
    }

    /// Focal length of the lens (mm), for photos that do not say it.
    pub fn with_focal(mut self, mm: Option<f64>) -> Self {
        self.focal_mm = mm;
        self
    }
}

/// One neighbour, with the factor that brings it to the exposure of the
/// reference.
#[derive(Debug, Clone, PartialEq)]
pub struct Neighbour {
    pub path: PathBuf,
    pub scale: f32,
    /// Time after the reference (negative: before).
    pub seconds: f64,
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
        .map(|&(_, i)| Neighbour { path: shots[i].path.clone(), scale: (light(r) / light(&shots[i])) as f32, seconds: (shots[i].at - r.at) as f64 })
        .collect()
}

/// Result of a merge.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct MergeStats {
    /// Photos read, the reference included.
    pub frames: usize,
    /// Noise divided by this much by the merge, averaged over the image (√N
    /// at best).
    pub gain: f64,
    /// Share of the image left as in the reference by the merge (%):
    /// movement, stars.
    pub kept_percent: f64,
    /// Factor applied to the thermal pattern of the master dark.
    pub dark_factor: Option<f32>,
    /// None: the sky was not aligned.
    pub sky: Option<SkyStats>,
}

/// Master dark of a photo: raw values, rows from the top.
#[derive(Clone, Copy)]
pub struct Dark<'a> {
    pub values: &'a [u16],
    /// Light of the photo / light of the dark (ISO × exposure), used when the
    /// photo itself cannot tell.
    pub expected: f32,
}

/// Dark ready to be subtracted: `black + factor × (value − black)`.
#[derive(Clone, Copy)]
struct ScaledDark<'a> {
    values: &'a [u16],
    factor: f32,
}

/// A photo in memory.
pub struct Frame {
    info: DngInfo,
    pixels: Vec<u16>,
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

impl Frame {
    fn load(path: &Path) -> Result<Self, String> {
        let fail = |e| format!("{} : {}", file_name(path), e);
        let mut r = DngReader::open(path).map_err(fail)?;
        let info = r.info().clone();
        let mut pixels = vec![0; info.width as usize * info.height as usize];
        r.read_rows(0, info.height, &mut pixels).map_err(fail)?;
        Ok(Self { info, pixels })
    }
}

/// Photos kept from one merge to the next: two photos of the same minute
/// share most of their neighbours, and a NAS is slow.
#[derive(Default)]
pub struct Cache {
    frames: Vec<(PathBuf, Arc<Frame>)>,
}

impl Cache {
    /// Only the photos of `paths` stay in memory.
    fn load(&mut self, paths: &[&Path]) -> Result<Vec<Arc<Frame>>, String> {
        self.frames.retain(|(p, _)| paths.contains(&p.as_path()));
        let missing: Vec<&Path> = paths.iter().copied().filter(|p| !self.frames.iter().any(|(q, _)| q == p)).collect();
        let loaded: Vec<Result<Frame, String>> = std::thread::scope(|s| {
            let jobs: Vec<_> = missing.iter().map(|p| s.spawn(move || Frame::load(p))).collect();
            jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| Err("lecture interrompue".into()))).collect()
        });
        for (p, f) in missing.iter().zip(loaded) {
            self.frames.push((p.to_path_buf(), Arc::new(f?)));
        }
        Ok(paths.iter().map(|p| self.frames.iter().find(|(q, _)| q == p).expect("just loaded").1.clone()).collect())
    }
}

enum Pixels {
    File(Box<DngReader<std::io::BufReader<std::fs::File>>>),
    Memory(Arc<Frame>),
}

struct Source {
    pixels: Pixels,
    info: DngInfo,
    black: [f32; 4],
    scale: f32,
    name: String,
    /// Whole photo, repaired then aligned: replaces what [`Source::cells`] reads.
    aligned: Option<Arc<Planes>>,
}

impl Source {
    fn open(path: &Path, scale: f32, frame: Option<Arc<Frame>>) -> Result<Self, String> {
        let name = file_name(path);
        let pixels = match frame {
            Some(f) => Pixels::Memory(f),
            None => Pixels::File(Box::new(DngReader::open(path).map_err(|e| format!("{} : {}", name, e))?)),
        };
        let info = match &pixels {
            Pixels::File(r) => r.info().clone(),
            Pixels::Memory(f) => f.info.clone(),
        };
        let black = black_levels(&info);
        Ok(Self { pixels, info, black, scale, name, aligned: None })
    }

    /// Pixel rows, as in the file.
    fn rows(&mut self, y0: usize, rows: usize) -> Result<Vec<u16>, String> {
        let w = self.info.width as usize;
        match &mut self.pixels {
            Pixels::File(r) => {
                let mut px = vec![0u16; rows * w];
                r.read_rows(y0 as u32, rows as u32, &mut px).map_err(|e| format!("{} : {}", self.name, e))?;
                Ok(px)
            }
            Pixels::Memory(f) => Ok(f.pixels[y0 * w..(y0 + rows) * w].to_vec()),
        }
    }

    /// Cell rows `from..to`, split in the four positions of the Bayer cell,
    /// black level and dark removed.
    fn cells(&mut self, from: usize, to: usize, dark: Option<ScaledDark>) -> Result<Planes, String> {
        let w = self.info.width as usize;
        if let Some(a) = &self.aligned {
            return Ok(std::array::from_fn(|p| a[p][from * (w / 2)..to * (w / 2)].to_vec()));
        }
        let px = self.rows(from * 2, (to - from) * 2)?;
        let cw = w / 2;
        Ok(std::array::from_fn(|p| {
            let (dy, dx) = (p / 2, p % 2);
            let mut out = Vec::with_capacity((to - from) * cw);
            for cy in 0..to - from {
                let row = (cy * 2 + dy) * w;
                for cx in 0..cw {
                    let i = row + cx * 2 + dx;
                    // A dark holds the black level too
                    let thermal = dark.map_or(0.0, |d| d.factor * (d.values[from * 2 * w + i] as f32 - self.black[p]));
                    out.push((px[i] as f32 - self.black[p] - thermal) * self.scale);
                }
            }
            out
        }))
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

fn median(v: &mut [f32]) -> f32 {
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, f32::total_cmp).1
}

/// Factor between the hot pixels of the photo and those of the dark. The
/// thermal signal doubles every few degrees: a dark taken at another
/// temperature has the right pattern but not the right strength, and the
/// photo itself tells which one.
fn dark_factor(photo: &mut Source, dark: Dark) -> Result<f32, String> {
    const MIN_PIXELS: usize = 200;
    let (w, h) = (photo.info.width as usize, photo.info.height as usize);
    let white = photo.info.white_level.unwrap_or(u16::MAX as u32) as f32;
    let (centre, mad, _) = crate::core::master_dark::hot_threshold(dark.values, 1.0);
    let hot = centre as f32 + 20.0 * (mad as f32).max(1.0);
    let mut ratios = Vec::new();
    for y in 0..h {
        let d = &dark.values[y * w..(y + 1) * w];
        if !d.iter().any(|&v| v as f32 > hot) {
            continue;
        }
        let px = photo.rows(y, 1)?;
        for x in 2..w.saturating_sub(2) {
            // Above the two neighbours of the same colour
            let above = |v: &[u16]| v[x] as f32 - (v[x - 2] as f32 + v[x + 2] as f32) / 2.0;
            if d[x] as f32 > hot && (d[x] as f32) < white * 0.9 && (px[x] as f32) < white * 0.9 && above(d) > (hot - centre as f32) / 2.0 {
                ratios.push(above(&px) / above(d));
            }
        }
    }
    Ok(if ratios.len() < MIN_PIXELS { dark.expected } else { median(&mut ratios) }.clamp(0.0, 4.0))
}

/// Noise of the difference `other − reference`, from blocks spread over the
/// image. Neighbouring pixels are subtracted first: what is left is noise,
/// even where an aurora moved. Without another photo, the reference alone
/// gives it, a little overestimated on a detailed scene.
fn measure_noise(reference: &mut Source, mut other: Option<&mut Source>, ch: usize, dark: Option<ScaledDark>) -> Result<Noise, String> {
    const BLOCK: usize = 16;
    const ROWS: usize = 96;
    const BINS: usize = 12;
    let mut blocks: Vec<(f32, f32)> = Vec::new(); // (signal, variance)
    let step = (ch / ROWS).max(1);
    let photos = if other.is_some() { 1.0 } else { 2.0 };
    for cy in (0..ch).step_by(step) {
        let r = reference.cells(cy, cy + 1, dark)?;
        let o = match &mut other {
            Some(o) => o.cells(cy, cy + 1, dark)?,
            None => std::array::from_fn(|p| vec![0.0; r[p].len()]),
        };
        for (rp, op) in r.iter().zip(&o) {
            for (rb, ob) in rp.as_chunks::<BLOCK>().0.iter().zip(op.as_chunks::<BLOCK>().0) {
                let d: Vec<f32> = rb.iter().zip(ob).map(|(a, b)| b - a).collect();
                let sq = d.windows(2).map(|p| (p[1] - p[0]).powi(2)).sum::<f32>() / (BLOCK - 1) as f32;
                blocks.push((rb.iter().sum::<f32>() / BLOCK as f32, sq / 2.0 * photos));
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

/// Start of `Software` in the photos cleaned on a computer. labo-photo reads
/// it too: such a photo is not to be cleaned again.
pub const CLEANED_BY: &str = "Aurion Studio";

fn signature(force: f32, photos: usize) -> String {
    format!("{CLEANED_BY} {}, force {}, {photos} photos", crate::VERSION, (force * 100.0).round())
}

/// Strength a photo was cleaned with on a computer, None for an original.
pub fn cleaned_force(path: &Path) -> Option<u8> {
    crate::core::dng::software(path)?.strip_prefix(CLEANED_BY)?.split(", ").find_map(|p| p.strip_prefix("force ")?.parse().ok())
}

/// What a white light gives in each position of the Bayer cell, 1 on average.
fn neutral(path: &Path, info: &DngInfo) -> [f32; 4] {
    let n = crate::core::dng::as_shot_neutral(path).unwrap_or([1.0; 3]);
    let v: [f64; 4] = std::array::from_fn(|p| info.cfa_pattern.get(p).and_then(|&c| n.get(c as usize)).copied().unwrap_or(1.0));
    let mean = v.iter().sum::<f64>() / 4.0;
    v.map(|v| (v / mean) as f32)
}

/// Defects of the sensor that the darks do not remove, on whole photos.
fn repair(photos: Vec<Planes>, w: usize, h: usize, threads: usize) -> Vec<Planes> {
    let mut photos = photos;
    for group in photos.chunks_mut(threads.max(1)) {
        std::thread::scope(|s| {
            for planes in group {
                s.spawn(move || {
                    for p in planes {
                        remove_hot_pixels(p, w, h);
                        remove_bands(p, w, h);
                    }
                });
            }
        });
    }
    photos
}

/// Isolated bright pixels: far above every neighbour of the same colour. A
/// star spreads on several of them, and is kept.
fn remove_hot_pixels(p: &mut [f32], w: usize, h: usize) {
    let src = p.to_vec();
    for y in 1..h.saturating_sub(1) {
        // Usual gap between neighbours on this row, as standard deviations
        let row = &src[y * w..(y + 1) * w];
        let mut gaps: Vec<f32> = row.windows(2).map(|n| (n[1] - n[0]).abs()).collect();
        let usual = (median(&mut gaps) * 1.05).max(0.5);
        for x in 1..w.saturating_sub(1) {
            let i = y * w + x;
            if src[i] < row[x - 1] + 4.0 * usual {
                continue;
            }
            let mut near = [src[i - w - 1], src[i - w], src[i - w + 1], src[i - 1], src[i + 1], src[i + w - 1], src[i + w], src[i + w + 1]];
            let max = near.iter().copied().fold(f32::MIN, f32::max);
            let level = median(&mut near);
            // The neighbours are at the level of the sky: not the heart of a star
            if src[i] > level + 8.0 * usual && max < level + 4.0 * usual {
                p[i] = level;
            }
        }
    }
}

/// Horizontal bands: offset of a whole row that the rows around do not have.
fn remove_bands(p: &mut [f32], w: usize, h: usize) {
    const REACH: usize = 15;
    let around = box_mean(p, w, h, REACH);
    for (row, near) in p.chunks_mut(w).zip(around.chunks(w)) {
        let gaps: Vec<f32> = row.iter().zip(near).map(|(v, a)| v - a).collect();
        let limit = 4.5 * median(&mut gaps.iter().map(|g| g.abs()).collect::<Vec<_>>());
        let (sum, count) = gaps.iter().filter(|g| g.abs() <= limit).fold((0.0, 0), |(s, n), g| (s + g, n + 1));
        let offset = if count > w / 2 { sum / count as f32 } else { 0.0 };
        // A band is far under the noise of a pixel: more is the scene (horizon)
        let noise = median(&mut row.windows(2).map(|n| (n[1] - n[0]).abs()).collect::<Vec<_>>());
        if offset.abs() > 0.3 * noise {
            continue;
        }
        row.iter_mut().for_each(|v| *v -= offset);
    }
}

fn ramp(v: f32, full: f32, none: f32) -> f32 {
    ((none - v) / (none - full)).clamp(0.0, 1.0)
}

/// Photos merged over a band.
struct Merged {
    planes: Planes,
    /// Sum of the weights and of their squares.
    weight: Vec<f32>,
    squares: Vec<f32>,
}

/// `noise`: that of the difference of two photos.
fn merge_band(base: Planes, others: &[Planes], w: usize, h: usize, noise: Noise) -> Merged {
    let n = w * h;
    let level: Planes = std::array::from_fn(|p| box_mean(&base[p], w, h, 3));
    let variance: Planes = std::array::from_fn(|p| level[p].iter().map(|&l| noise.variance(l)).collect());
    // Spread of the series, one sum per radius (the smallest is too noisy)
    let mut spread = [vec![0f32; n], vec![0f32; n]];
    let mut worst: Vec<Vec<f32>> = vec![vec![0f32; n]; others.len()];
    for (o, other) in others.iter().enumerate() {
        for p in 0..4 {
            for i in 0..n {
                let d = other[p][i] - base[p][i];
                if d * d > PIXEL_NONE * PIXEL_NONE * variance[p][i] {
                    worst[o][i] = f32::INFINITY;
                }
            }
        }
    }
    for (r, &radius) in RADII.iter().enumerate() {
        let patch = ((2 * radius + 1) * (2 * radius + 1)) as f32;
        let mut chi = vec![vec![0f32; n]; others.len()];
        for p in 0..4 {
            let (mut sum, mut square) = (vec![0f32; n], vec![0f32; n]);
            for (o, other) in others.iter().enumerate() {
                let diff: Vec<f32> = other[p].iter().zip(&base[p]).map(|(a, b)| a - b).collect();
                let mean = box_mean(&diff, w, h, radius);
                for i in 0..n {
                    let m = mean[i].signum() * (mean[i].abs() - LEVEL_TOLERANCE * level[p][i].max(0.0)).max(0.0);
                    chi[o][i] += m * m * patch / variance[p][i];
                    sum[i] += m;
                    square[i] += m * m;
                }
            }
            if r > 0 {
                // The reference counts too, with a difference of zero
                let k = others.len() as f32 + 1.0;
                for i in 0..n {
                    spread[r - 1][i] += (square[i] - sum[i] * sum[i] / k) * patch * 2.0 / variance[p][i];
                }
            }
        }
        for (w, c) in worst.iter_mut().zip(&chi) {
            for (w, c) in w.iter_mut().zip(c) {
                *w = w.max(c.sqrt());
            }
        }
    }
    let freedom = 4.0 * others.len() as f32;
    let mut out = Merged { planes: base, weight: vec![1.0; n], squares: vec![1.0; n] };
    for i in 0..n {
        let moved = (spread[0][i].max(spread[1][i]) - freedom) / (2.0 * freedom).sqrt();
        // One neighbour says nothing more than its own difference
        let quiet = if others.len() > 1 { ramp(moved, SERIES_QUIET, SERIES_MOVING) } else { 1.0 };
        for (o, other) in others.iter().enumerate() {
            let d = worst[o][i];
            let a = ramp(d, PATCH_FULL, PATCH_NONE).min(quiet.max(ramp(d, MOVING_FULL, MOVING_NONE)));
            if a > 0.0 {
                out.weight[i] += a;
                out.squares[i] += a * a;
                for (s, v) in out.planes.iter_mut().zip(other) {
                    s[i] += a * v[i];
                }
            }
        }
        for s in &mut out.planes {
            s[i] /= out.weight[i];
        }
    }
    out
}

/// Pixels of a band ready to be written, with the sums of the statistics.
struct Band {
    pixels: Vec<u16>,
    gain: f64,
    kept: u64,
}

/// Everything the bands share.
struct Job<'a> {
    noise: Noise,
    dark: Option<ScaledDark<'a>>,
    denoise: Option<f32>,
    white: f32,
    /// What a white light gives in each position of the Bayer cell.
    neutral: [f32; 4],
    /// The levels written are this much finer than those of the sensor.
    finer: f32,
    /// Per cell, 1 on a star found by the alignment: only merged, a faint one
    /// would be taken for noise.
    stars: Option<Vec<f32>>,
}

fn band(sources: &mut [Source], top: usize, bottom: usize, job: &Job) -> Result<Band, String> {
    let (w, ch) = (sources[0].info.width as usize, sources[0].info.height as usize / 2);
    let cw = w / 2;
    let margin = RADIUS + if job.denoise.is_some() { raw_denoise::MARGIN } else { 0 };
    let (from, to) = (top.saturating_sub(margin), (bottom + margin).min(ch));
    let rows = to - from;
    let base = sources[0].cells(from, to, job.dark)?;
    let others = sources[1..].iter_mut().map(|s| s.cells(from, to, job.dark)).collect::<Result<Vec<_>, _>>()?;
    let mut m = merge_band(base, &others, cw, rows, job.noise);
    drop(others);
    if let Some(share) = job.denoise.filter(|s| *s > 0.0) {
        let relative: Vec<f32> = m.weight.iter().zip(&m.squares).map(|(w, s)| s / (w * w)).collect();
        // Half of the variance of a difference
        let one = Noise { base: job.noise.base / 2.0, slope: job.noise.slope / 2.0 };
        let clean = raw_denoise::denoise(&m.planes, cw, rows, &relative, one, job.neutral);
        for (v, c) in m.planes.iter_mut().zip(&clean) {
            for (i, (v, c)) in v.iter_mut().zip(c).enumerate() {
                // Where the photos could not be merged, its noise is still there
                let star = job.stars.as_ref().map_or(0.0, |s| s[from * cw + i] * ramp(relative[i], STAR_FULL, STAR_NONE));
                *v += share * (1.0 - star) * (c - *v);
            }
        }
    }
    // Untouched pixels (odd last column) come from the reference
    let black = sources[0].black;
    let mut out = Band { pixels: sources[0].rows(top * 2, (bottom - top) * 2)?, gain: 0.0, kept: 0 };
    if job.finer > 1.0 {
        let max = (job.white * job.finer) as u32;
        out.pixels.iter_mut().for_each(|p| *p = (*p as u32 * job.finer as u32).min(max) as u16);
    }
    for cy in top..bottom {
        for cx in 0..cw {
            let i = (cy - from) * cw + cx;
            out.gain += (m.weight[i] as f64) / (m.squares[i] as f64).sqrt();
            out.kept += (m.weight[i] < 1.5) as u64;
            for (p, s) in m.planes.iter().enumerate() {
                let px = &mut out.pixels[((cy - top) * 2 + p / 2) * w + cx * 2 + p % 2];
                // A saturated pixel stays saturated, dark or not
                let max = job.white * job.finer;
                if (*px as f32) < max {
                    *px = ((s[i] + black[p]) * job.finer).round().clamp(0.0, max) as u16;
                }
            }
        }
    }
    Ok(out)
}

/// Merge `neighbours` into `reference` and write the result in `out`.
/// `cache`: keep the photos in memory (computer). Blocking (seconds per photo
/// on a PC, more on a Pi).
pub fn merge(
    reference: &Path,
    neighbours: &[Neighbour],
    dark: Option<Dark>,
    out: &Path,
    options: Options,
    cache: Option<&mut Cache>,
    mut progress: impl FnMut(u32, u32),
) -> Result<MergeStats, String> {
    if neighbours.is_empty() && options.denoise.is_none() {
        return Err("aucune photo voisine aux mêmes réglages".into());
    }
    let paths: Vec<&Path> = std::iter::once(reference).chain(neighbours.iter().map(|n| n.path.as_path())).collect();
    let frames = cache.map(|c| c.load(&paths)).transpose()?;
    let open = || -> Result<Vec<Source>, String> {
        (paths.iter().enumerate())
            .map(|(i, p)| Source::open(p, if i == 0 { 1.0 } else { neighbours[i - 1].scale }, frames.as_ref().map(|f| f[i].clone())))
            .collect()
    };
    let mut sources = open()?;
    let info = sources[0].info.clone();
    if info.bayer_pattern().is_none() {
        return Err("capteur sans matrice de Bayer 2 × 2".into());
    }
    let (w, h) = (info.width as usize, info.height as usize);
    if dark.is_some_and(|d| d.values.len() != w * h) {
        return Err("master dark d'une autre taille".into());
    }
    let (cw, ch) = (w / 2, h / 2);
    for s in &sources[1..] {
        if (s.info.width, s.info.height, &s.info.cfa_pattern) != (info.width, info.height, &info.cfa_pattern) {
            return Err(format!("{} : taille ou matrice de Bayer différente", s.name));
        }
    }
    let dark = match dark {
        Some(d) => Some(ScaledDark { values: d.values, factor: dark_factor(&mut sources[0], d)? }),
        None => None,
    };
    if frames.is_some() && options.denoise.is_some() {
        let whole = sources.iter_mut().map(|s| s.cells(0, ch, dark)).collect::<Result<Vec<_>, _>>()?;
        for (s, planes) in sources.iter_mut().zip(repair(whole, cw, ch, options.threads)) {
            s.aligned = Some(Arc::new(planes));
        }
    }
    let (first, rest) = sources.split_at_mut(1);
    let noise = measure_noise(&mut first[0], rest.first_mut(), ch, dark)?;
    let white = info.white_level.unwrap_or(u16::MAX as u32).min(u16::MAX as u32) as f32;
    let focal = sky_align::focal_px(reference, options.focal_mm).filter(|_| options.follow_stars && frames.is_some() && !neighbours.is_empty());
    let (mut aligned, mut sky, mut stars) = (Vec::new(), None, None);
    if let Some(focal) = focal {
        let base = sources[0].cells(0, ch, dark)?;
        let mut others = sources[1..].iter_mut().map(|s| s.cells(0, ch, dark)).collect::<Result<Vec<_>, _>>()?;
        let seconds: Vec<f64> = neighbours.iter().map(|n| n.seconds).collect();
        if let Some(a) = sky_align::align(&base, &mut others, &seconds, (cw, ch), focal, noise, options.threads) {
            (sky, stars) = (Some(a.stats), Some(a.stars));
            for (s, o) in sources[1..].iter_mut().zip(others) {
                s.aligned = Some(Arc::new(o));
            }
        }
    }
    aligned.extend(sources.iter().map(|s| s.aligned.clone()));
    let mut workers = vec![sources];
    while workers.len() < options.threads {
        workers.push(open()?);
    }
    for sources in &mut workers {
        sources.iter_mut().zip(&aligned).for_each(|(s, a)| s.aligned = a.clone());
    }

    // Same temporary name as the other files of a night: a power cut leaves
    // nothing visible (`layout::remove_partial_files`)
    let tmp = out.with_file_name(format!(".{}.part", file_name(out)));
    let written = (|| {
        // Where the rows go: not the same place as in a compressed reference
        let target = crate::core::dng::copy_editable(reference, &tmp).map_err(|e| e.to_string())?;
        let finer = if options.denoise.is_some() { crate::core::dng::finer_levels(&tmp).map_err(|e| e.to_string())? } else { 1 } as f32;
        if let Some(force) = options.denoise {
            crate::core::dng::set_software(&tmp, &signature(force, paths.len())).map_err(|e| e.to_string())?;
            // labo-photo sees a new version by its size only: each strength has
            // its own (bytes after the end of a TIFF are not read)
            let f = std::fs::OpenOptions::new().write(true).open(&tmp).map_err(|e| e.to_string())?;
            let size = f.metadata().map_err(|e| e.to_string())?.len();
            f.set_len(size + 16 * (force * 100.0).round() as u64).map_err(|e| e.to_string())?;
        }
        let job = Job { noise, dark, denoise: options.denoise, white, neutral: neutral(reference, &info), finer, stars };
        let mut file = std::fs::OpenOptions::new().write(true).open(&tmp).map_err(|e| e.to_string())?;
        let (mut gain, mut kept) = (0f64, 0u64);
        let mut top = 0;
        while top < ch {
            // One band per thread, written in order
            let bands: Vec<Result<Band, String>> = std::thread::scope(|s| {
                let running: Vec<_> = workers
                    .iter_mut()
                    .enumerate()
                    .map(|(i, sources)| (top + i * options.band_cells, sources))
                    .filter(|(t, _)| *t < ch)
                    .map(|(t, sources)| {
                        let (job, bottom) = (&job, (t + options.band_cells).min(ch));
                        s.spawn(move || band(sources, t, bottom, job))
                    })
                    .collect();
                running.into_iter().map(|b| b.join().unwrap_or_else(|_| Err("calcul interrompu".into()))).collect()
            });
            for b in bands {
                let b = b?;
                target.write_rows(&mut file, top as u32 * 2, &b.pixels).map_err(|e| e.to_string())?;
                gain += b.gain;
                kept += b.kept;
                top += b.pixels.len() / w / 2;
            }
            progress(top as u32, ch as u32);
        }
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&tmp, out).map_err(|e| e.to_string())?;
        let cells = (cw * ch) as f64;
        Ok(MergeStats { frames: neighbours.len() + 1, gain: gain / cells, kept_percent: kept as f64 / cells * 100.0, dark_factor: dark.map(|d| d.factor), sky })
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// A dark taken further than this from the temperature of the photo is not
/// used: its hot pixels are no longer the same ones (°C).
const MAX_DARK_TEMP_GAP: f64 = 10.0;
/// Same for the ISO and for the exposure (ratio): the factor measured on the
/// photo makes up for the rest.
const MAX_DARK_RATIO: f64 = 1.6;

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

/// ISO, exposure (s) and temperature of a master dark, from its name.
fn dark_settings(name: &str) -> Option<(f64, f64, f64)> {
    let mut parts = name.strip_prefix("master_dark_ISO")?.strip_suffix(".fits")?.split('_');
    let iso = parts.next()?.parse().ok()?;
    let secs = parts.next()?.strip_suffix('s')?.parse().ok()?;
    let temp = parts.next()?.strip_prefix('T')?.parse().ok()?;
    Some((iso, secs, temp))
}

/// The master dark closest to a photo, with the light of the photo compared
/// to it. None when every one is too different. A temperature unknown is not
/// compared: the factor measured on the photo makes up for it.
pub fn closest_dark(names: &[String], iso: u32, shutter_us: u64, temp: Option<f64>) -> Option<(String, f32)> {
    let secs = shutter_us as f64 / 1e6;
    let limit = MAX_DARK_RATIO.ln();
    names
        .iter()
        .filter_map(|n| dark_settings(n).map(|s| (n, s)))
        .filter(|(_, (i, s, _))| *i > 0.0 && *s > 0.0 && iso > 0 && secs > 0.0)
        .map(|(n, (i, s, t))| (n, (iso as f64 / i).ln(), (secs / s).ln(), temp.map_or(0.0, |temp| t - temp)))
        .filter(|(_, i, s, t)| i.abs() <= limit && s.abs() <= limit && t.abs() <= MAX_DARK_TEMP_GAP)
        // 5 °C weigh as much as a quarter more exposure
        .min_by(|a, b| {
            let far = |x: &(&String, f64, f64, f64)| x.1.abs() + x.2.abs() + x.3.abs() * 0.045;
            far(a).total_cmp(&far(b)).then(a.0.cmp(b.0))
        })
        .map(|(n, i, s, _)| (n.clone(), (i + s).exp() as f32))
}

/// Values of a master dark, kept for the next photo.
#[derive(Default)]
pub struct DarkShelf {
    last: Option<(PathBuf, Vec<u16>)>,
}

impl DarkShelf {
    fn values(&mut self, path: PathBuf) -> Option<&[u16]> {
        if self.last.as_ref().is_none_or(|(p, _)| *p != path) {
            let file = std::io::BufReader::new(std::fs::File::open(&path).ok()?);
            let (_, _, values) = crate::core::fits::read_u16_bottom_up(file).ok()?;
            self.last = Some((path, values));
        }
        self.last.as_ref().map(|(_, v)| v.as_slice())
    }
}

/// Settings that tell which master dark fits a photo.
#[derive(Debug, Clone, Copy)]
struct DarkKey {
    iso: u32,
    shutter_us: u64,
    temp_c: Option<f64>,
}

/// Log of the night, next to the RAW files or one folder above.
fn night_log(raw_dir: &Path) -> std::collections::HashMap<u64, SessionEvent> {
    [raw_dir.join("event.jsonl"), raw_dir.join("../event.jsonl")]
        .iter()
        .find_map(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<SessionEvent>(l).ok())
        .filter_map(|e| Some((e.frame_number?, e)))
        .collect()
}

/// RAW files of some folders; one present twice counts where it is first.
fn raws_of(dirs: &[&Path]) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    dirs.iter().flat_map(|d| names_in(d).into_iter().filter(|f| layout::is_raw(f)).map(|f| d.join(f))).filter(|p| seen.insert(file_name(p))).collect()
}

/// A photo, then those of `files` taken around it.
/// The settings come from the log of the night, or from the DNG itself when
/// the photos were copied without it.
fn around(photo: &Path, files: &[PathBuf]) -> (Vec<Shot>, DarkKey) {
    let name = file_name(photo);
    let seconds = |file: &str| layout::parse_image_timestamp(file).map(|t| t.duration_since(crate::core::time::CivilDateTime::MIN).as_secs());
    let at = seconds(&name);
    let near: Vec<(&PathBuf, i64)> = (files.iter())
        .filter(|f| file_name(f) != name)
        .filter_map(|f| Some((f, seconds(&file_name(f)).filter(|t| (t - at.unwrap_or(i64::MIN / 2)).abs() <= MAX_GAP_SECS)?)))
        .collect();
    let dir = |p: &Path| p.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
    let dirs: std::collections::BTreeSet<PathBuf> = near.iter().map(|(f, _)| dir(f)).chain([dir(photo)]).collect();
    let log: std::collections::HashMap<_, _> = dirs.iter().flat_map(|d| night_log(d)).collect();
    let settings = |file: &Path| -> Option<(u32, u64, DarkKey)> {
        if let Some(ev) = layout::parse_frame_number(&file_name(file)).and_then(|n| log.get(&n)) {
            // Really applied, when the camera says it
            let iso = ev.analogue_gain.map_or(ev.iso, |g| (g * 100.0).round() as u32);
            let key = DarkKey { iso: ev.iso, shutter_us: ev.exposure_us, temp_c: ev.sensor_temp_c };
            return Some((iso, ev.exposure_applied_us.unwrap_or(ev.exposure_us), key));
        }
        let (iso, shutter_us) = crate::core::dng::exposure_settings(file)?;
        Some((iso, shutter_us, DarkKey { iso, shutter_us, temp_c: None }))
    };
    let (iso, shutter_us, dark) = settings(photo).unwrap_or((0, 0, DarkKey { iso: 0, shutter_us: 0, temp_c: None }));
    // Without a time in its name, a photo stands alone
    let mut shots = vec![Shot { path: photo.to_path_buf(), at: at.unwrap_or(0), iso, shutter_us }];
    shots.extend(near.into_iter().filter_map(|(f, at)| settings(f).map(|(iso, shutter_us, _)| Shot { path: f.clone(), at, iso, shutter_us })));
    (shots, dark)
}

/// Clean one photo on a computer, with the help of those of `files` taken
/// around it, and write it in `out`. Returns the dark used. Blocking.
pub fn clean_to(photo: &Path, files: &[PathBuf], master_dir: Option<&Path>, out: &Path, options: Options, shelf: &mut DarkShelf, cache: &mut Cache) -> Result<(Option<String>, MergeStats), String> {
    let (shots, key) = around(photo, files);
    let mut near = neighbours(&shots, 0);
    let first = merge_with_dark(photo, &near, &key, master_dir, out, options, shelf, Some(cache), |_, _| {});
    if first.is_ok() {
        return first;
    }
    // One unreadable neighbour (key pulled out too early) must not lose the photo
    let before = near.len();
    near.retain(|n| Frame::load(&n.path).is_ok());
    if near.len() == before {
        return first;
    }
    merge_with_dark(photo, &near, &key, master_dir, out, options, shelf, Some(cache), |_, _| {})
}

#[allow(clippy::too_many_arguments)]
fn merge_with_dark(photo: &Path, near: &[Neighbour], key: &DarkKey, master_dir: Option<&Path>, out: &Path, options: Options, shelf: &mut DarkShelf, cache: Option<&mut Cache>, progress: impl FnMut(u32, u32)) -> Result<(Option<String>, MergeStats), String> {
    let size = DngReader::open(photo).map(|r| r.info().width as usize * r.info().height as usize).unwrap_or(0);
    let chosen = master_dir.and_then(|dir| closest_dark(&names_in(dir), key.iso, key.shutter_us, key.temp_c).map(|(name, expected)| (dir, name, expected)));
    let dark = chosen.as_ref().and_then(|(dir, name, expected)| {
        let values = shelf.values(dir.join(name)).filter(|v| v.len() == size)?;
        Some(Dark { values, expected: *expected })
    });
    let used = dark.is_some();
    let stats = merge(photo, near, dark, out, options, cache, progress)?;
    Ok((chosen.filter(|_| used).map(|d| d.1), stats))
}

/// Where the other photos and the darks are, and where the result goes.
pub struct Places<'a> {
    /// Other folder that holds photos of the same night.
    pub also: Option<&'a Path>,
    pub master_dir: &'a Path,
    pub out_dir: &'a Path,
    /// In the name of the result, followed by the number of photos.
    pub tag: &'a str,
    /// Replace a result already there.
    pub redo: bool,
}

/// Merge one RAW with those taken around it. Blocking.
pub fn clean_raw(photo: &Path, places: &Places, options: Options, shelf: &mut DarkShelf, cache: Option<&mut Cache>, progress: impl FnMut(u32, u32)) -> Result<CleanPhoto, String> {
    let start = format!("{}{}", photo.file_stem().unwrap_or_default().to_string_lossy(), places.tag);
    if let Some(f) = names_in(places.out_dir).into_iter().find(|f| !places.redo && f.starts_with(&start) && layout::is_raw(f)) {
        return Ok(CleanPhoto { filename: f, dark: None, stats: None });
    }
    let dir = photo.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let dirs: Vec<&Path> = std::iter::once(dir).chain(places.also).collect();
    let (shots, key) = around(photo, &raws_of(&dirs));
    let near = neighbours(&shots, 0);
    if near.is_empty() && options.denoise.is_none() {
        return Err("aucun autre RAW aux mêmes réglages dans les 90 secondes autour".into());
    }
    let filename = format!("{}{}.dng", start, near.len() + 1);
    std::fs::create_dir_all(places.out_dir).map_err(|e| e.to_string())?;
    let (dark, stats) = merge_with_dark(photo, &near, &key, Some(places.master_dir), &places.out_dir.join(&filename), options, shelf, cache, progress)?;
    Ok(CleanPhoto { filename, dark, stats: Some(stats) })
}

/// Merge a photo of `night_dir` (JPG or DNG name) with its neighbours, into
/// `PROPRE/`, on the camera. Blocking.
pub fn clean_photo(night_dir: &Path, name: &str, progress: impl FnMut(u32, u32)) -> Result<CleanPhoto, String> {
    let number = layout::parse_frame_number(name).ok_or("nom de photo inconnu")?;
    let raw_dir = night_dir.join(RAW_DIR);
    let raw = names_in(&raw_dir).into_iter().find(|f| layout::is_raw(f) && layout::parse_frame_number(f) == Some(number)).ok_or("pas de RAW pour cette photo")?;
    let places = Places { also: None, master_dir: &night_dir.join("../../darks/master"), out_dir: &night_dir.join(CLEAN_DIR), tag: CLEAN_TAG, redo: false };
    clean_raw(&raw_dir.join(raw), &places, Options::camera(), &mut DarkShelf::default(), None, progress)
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
                Neighbour { path, scale: 1.0, seconds: t as f64 * 10.0 }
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
            let stats = merge(&n.shots[0].path, &n.shots[1..], None, &out, Options::camera(), None, |_, _| {}).unwrap();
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
        merge(&n.shots[0].path, &n.shots[1..], None, &out, Options::camera(), None, |_, _| {}).unwrap();
        let without = error(&pixels(&out), 256.0, still);
        merge(&n.shots[0].path, &n.shots[1..], Some(Dark { values: &dark, expected: 1.0 }), &out, Options::camera(), None, |_, _| {}).unwrap();
        let with = error(&pixels(&out), 256.0, still);
        assert!(with < without / 2.0, "{:.2} -> {:.2}", without, with);
        assert!(merge(&n.shots[0].path, &n.shots[1..], Some(Dark { values: &dark[1..], expected: 1.0 }), &out, Options::camera(), None, |_, _| {}).is_err(), "dark of another size");
    }

    #[test]
    fn the_original_is_untouched_and_the_copy_keeps_its_structure() {
        let n = night(3, &DngLayout::default(), 10.0, 0.0);
        let before = std::fs::read(&n.shots[0].path).unwrap();
        let out = n.dir.path().join("out.dng");
        let mut last = (0, 0);
        merge(&n.shots[0].path, &n.shots[1..], None, &out, Options::camera(), None, |a, b| last = (a, b)).unwrap();
        assert_eq!(last, (H / 2, H / 2));
        assert_eq!(std::fs::read(&n.shots[0].path).unwrap(), before);
        let info = |p: &Path| DngReader::open(p).unwrap().info().clone();
        assert_eq!(info(&out), info(&n.shots[0].path));
        assert_eq!(std::fs::metadata(&out).unwrap().len(), before.len() as u64);
        // Nothing to merge, or a broken neighbour: an error and no file
        std::fs::remove_file(&out).unwrap();
        assert!(merge(&n.shots[0].path, &[], None, &out, Options::camera(), None, |_, _| {}).is_err());
        std::fs::write(&n.shots[2].path, b"II*\0broken").unwrap();
        assert!(merge(&n.shots[0].path, &n.shots[1..], None, &out, Options::camera(), None, |_, _| {}).is_err());
        assert!(!out.exists() && !n.dir.path().join(".out.dng.part").exists());
    }

    #[test]
    fn a_dark_of_another_strength_is_adjusted_to_the_photo() {
        // Taken 10 % longer and warmer: hot pixels twice as strong
        let opt = DngLayout::default();
        let n = night(5, &opt, 6.0, 200.0);
        let dark: Vec<u16> = (0..W * H).map(|i| (256.0 + fixed(i, 400.0)) as u16).collect();
        let out = n.dir.path().join("out.dng");
        let stats = merge(&n.shots[0].path, &n.shots[1..], Some(Dark { values: &dark, expected: 0.9 }), &out, Options::camera(), None, |_, _| {}).unwrap();
        assert!((stats.dark_factor.unwrap() - 0.5).abs() < 0.02, "{:?}", stats);
        // Too few hot pixels to tell: the settings decide
        let plain = vec![256u16; (W * H) as usize];
        let stats = merge(&n.shots[0].path, &n.shots[1..], Some(Dark { values: &plain, expected: 0.9 }), &out, Options::camera(), None, |_, _| {}).unwrap();
        assert_eq!(stats.dark_factor, Some(0.9));
    }

    #[test]
    fn the_closest_dark_is_chosen() {
        let names: Vec<String> = ["ISO800_4.0s_T5", "ISO800_5.0s_T5", "ISO800_4.0s_T-5", "ISO1600_4.0s_T5"].iter().map(|n| format!("master_dark_{n}.fits")).collect();
        let pick = |iso, secs: f64, t| closest_dark(&names, iso, (secs * 1e6) as u64, t).map(|(n, f)| (n["master_dark_".len()..].trim_end_matches(".fits").to_string(), f));
        assert_eq!(pick(800, 4.0, Some(4.0)), Some(("ISO800_4.0s_T5".into(), 1.0)));
        assert_eq!(pick(800, 4.0, Some(-6.0)), Some(("ISO800_4.0s_T-5".into(), 1.0)));
        let (n, f) = pick(800, 5.5, Some(5.0)).unwrap();
        assert!(n == "ISO800_5.0s_T5" && (f - 1.1).abs() < 1e-3);
        assert_eq!(pick(800, 12.0, Some(5.0)), None);
        assert_eq!(pick(800, 4.0, Some(30.0)), None);
        assert_eq!(pick(1600, 4.0, None).unwrap().0, "ISO1600_4.0s_T5");
    }

    #[test]
    fn a_computer_gives_the_same_image_with_any_number_of_threads_and_removes_more_noise() {
        let n = night(5, &DngLayout::default(), 12.0, 0.0);
        assert_eq!(DngLayout::default().white_level, 4095);
        let run = |threads, neighbours: &[Neighbour], denoise| {
            let out = n.dir.path().join("pc.dng");
            merge(&n.shots[0].path, neighbours, None, &out, Options { band_cells: 32, ..Options::computer(threads, denoise) }, Some(&mut Cache::default()), |_, _| {}).unwrap();
            // 12 bits: levels written 16 times finer, and the file is signed
            let info = DngReader::open(&out).unwrap().info().clone();
            assert_eq!((info.white_level, info.black_level_mean()), (Some(65520), 4096.0));
            assert_eq!(cleaned_force(&out), Some((denoise * 100.0) as u8));
            pixels(&out).into_iter().map(|v| (v as f32 / 16.0).round() as u16).collect::<Vec<u16>>()
        };
        assert_eq!(cleaned_force(&n.shots[0].path), None);
        let all = &n.shots[1..];
        let (one, four) = (run(1, all, 1.0), run(4, all, 1.0));
        assert!(one.iter().zip(&four).all(|(a, b)| a.abs_diff(*b) <= 1));
        let ray = |x: u32, y: u32| (100..156).contains(&x) && y < 134;
        let before = error(&pixels(&n.shots[0].path), 256.0, ray);
        assert!(error(&run(2, all, 0.0), 256.0, ray) > before / 1.5, "merge alone: the ray moved");
        assert!(error(&one, 256.0, ray) < before / 1.8, "{:.2} -> {:.2}", before, error(&one, 256.0, ray));
        assert!(error(&run(2, &[], 1.0), 256.0, ray) < before / 1.8, "a photo alone");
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
