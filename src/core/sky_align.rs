//! Photos of one night brought onto the stars of the chosen one, for
//! `core::raw_merge` on a computer.
//!
//! The camera stands still and the sky turns: 0.4° in 90 s. Through a very
//! wide lens this is neither a shift nor a rotation of the image: stars near
//! an edge do not move like those of the centre, and the best rigid motion
//! leaves 5 to 16 pixels there. But on the sphere it is one plain rotation, at
//! a known speed. So the photos are aligned there: pixel → direction through
//! the projection of the lens, rotation around the pole, direction → pixel.
//!
//! What is unknown is found on the stars of the photos themselves: where the
//! pole is, and small corrections of the focal length, of the distortion, of
//! the optical centre and of the times. The focal length must be known within
//! about 10 %. The speed of the sky is what tells stars from lamps and hot
//! pixels, which do not turn. Too few stars, or stars that do not fall in
//! place: nothing is aligned.
//!
//! The ground does not turn, nor do the glow of the sky, the vignetting and
//! often the aurora. Two answers:
//! - only details finer than [`TILE`] cells follow the stars, the level under
//!   them stays where it was;
//! - each part of the image keeps the version, turned or not, that looks more
//!   like the chosen photo.
//!
//! The merge then compares each place with the chosen photo as before: an
//! error here costs noise reduction, not sharpness.

use std::path::Path;

use crate::core::raw_denoise::{box_mean, Noise, Planes};

/// Turn of the sky (rad/s): one turn per sidereal day.
const SKY_RATE: f64 = 7.292_115e-5;
/// Cells per side of a tile: background, choice between sky and ground.
const TILE: usize = 16;
/// Stars kept per photo, spread over the image.
const STARS_ACROSS: usize = 10;
const STARS_PER_PART: usize = 6;
/// Fewer stars found again than this in a photo: it is not aligned.
const MIN_STARS: usize = 12;
/// Same, when they do not fall in place (pixels, root mean square).
const MAX_RESIDUAL_PX: f64 = 1.0;
/// How well things are known before looking at the stars: focal length and
/// distortion in the corner (ratio), centre (share of the width), times (s).
const FOCAL_SIGMA: f64 = 0.05;
const DISTORTION_SIGMA: f64 = 0.04;
const CENTRE_SIGMA: f64 = 0.01;
const TIME_SIGMA: f64 = 0.6;

type Vec3 = [f64; 3];

/// How a lens draws an angle: straight lines kept, or fisheye.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Projection {
    Rectilinear,
    Fisheye,
}

/// Lens in front of a sensor, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lens {
    projection: Projection,
    focal: f64,
    /// Radial distortion in the corner (−0.02: corners drawn 2 % closer).
    distortion: f64,
    centre: (f64, f64),
    /// Distance from the centre of the image to a corner.
    corner: f64,
}

impl Lens {
    fn new(projection: Projection, focal: f64, w: usize, h: usize) -> Self {
        let centre = ((w as f64 - 1.0) / 2.0, (h as f64 - 1.0) / 2.0);
        Self { projection, focal, distortion: 0.0, centre, corner: (w as f64).hypot(h as f64) / 2.0 }
    }

    fn direction(&self, x: f64, y: f64) -> Vec3 {
        let (x, y) = (x - self.centre.0, y - self.centre.1);
        let r = x.hypot(y);
        if r < 1e-9 {
            return [0.0, 0.0, 1.0];
        }
        // Distance without distortion, by successive corrections
        let mut plain = r;
        for _ in 0..6 {
            let q = self.distortion * (plain / self.corner).powi(2);
            plain -= (plain * (1.0 + q) - r) / (1.0 + 3.0 * q).max(0.2);
        }
        let angle = match self.projection {
            Projection::Rectilinear => (plain / self.focal).atan(),
            Projection::Fisheye => plain / self.focal,
        };
        let s = angle.sin() / r;
        [x * s, y * s, angle.cos()]
    }

    /// None behind the lens.
    fn pixel(&self, d: Vec3) -> Option<(f64, f64)> {
        let side = d[0].hypot(d[1]);
        let plain = match self.projection {
            Projection::Rectilinear if d[2] < 0.05 => return None,
            Projection::Rectilinear => self.focal * side / d[2],
            Projection::Fisheye => self.focal * side.atan2(d[2]),
        };
        if side < 1e-12 {
            return Some(self.centre);
        }
        let k = plain * (1.0 + self.distortion * (plain / self.corner).powi(2)) / side;
        Some((self.centre.0 + d[0] * k, self.centre.1 + d[1] * k))
    }
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(a: Vec3) -> Vec3 {
    let n = dot(a, a).sqrt();
    a.map(|v| v / n)
}

/// `d` turned by `angle` around `axis`.
fn turn(d: Vec3, axis: Vec3, angle: f64) -> Vec3 {
    let (s, c) = angle.sin_cos();
    let (x, k) = (cross(axis, d), dot(axis, d) * (1.0 - c));
    std::array::from_fn(|i| d[i] * c + x[i] * s + axis[i] * k)
}

/// Lens and pole that explain the stars, with the time of each photo.
#[derive(Debug, Clone, PartialEq)]
struct Sky {
    lens: Lens,
    pole: Vec3,
    /// Seconds from the reference.
    times: Vec<f64>,
}

impl Sky {
    /// Where a star of the reference is in photo `n`.
    fn moved(&self, n: usize, x: f64, y: f64) -> Option<(f64, f64)> {
        self.lens.pixel(turn(self.lens.direction(x, y), self.pole, SKY_RATE * self.times[n]))
    }

    /// Small changes: pole (2), focal length, distortion, centre (2), times.
    fn nudged(&self, p: &[f64], width: f64) -> Self {
        let a = if self.pole[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
        let u = unit(cross(self.pole, a));
        let v = cross(self.pole, u);
        let mut s = self.clone();
        s.pole = unit(std::array::from_fn(|i| self.pole[i] + p[0] * u[i] + p[1] * v[i]));
        s.lens.focal *= (p[2] * FOCAL_SIGMA).exp();
        s.lens.distortion += p[3] * DISTORTION_SIGMA;
        s.lens.centre.0 += p[4] * CENTRE_SIGMA * width;
        s.lens.centre.1 += p[5] * CENTRE_SIGMA * width;
        s.times.iter_mut().zip(&p[6..]).for_each(|(t, d)| *t += d * TIME_SIGMA);
        s
    }
}

/// Stars of a photo, sorted by place for a quick search.
struct Stars {
    list: Vec<(f64, f64)>,
    bins: Vec<Vec<u32>>,
    across: usize,
}

const BIN: f64 = 32.0;

impl Stars {
    fn new(list: Vec<(f64, f64)>, w: usize, h: usize) -> Self {
        let (across, down) = (w / BIN as usize + 1, h / BIN as usize + 1);
        let mut bins = vec![Vec::new(); across * down];
        for (i, s) in list.iter().enumerate() {
            bins[(s.1.max(0.0) / BIN) as usize * across + (s.0.max(0.0) / BIN) as usize].push(i as u32);
        }
        Self { list, bins, across }
    }

    /// Closest star, not further than `radius` (< [`BIN`]).
    fn near(&self, (x, y): (f64, f64), radius: f64) -> Option<(f64, f64)> {
        let (bx, by) = ((x / BIN).floor() as i64, (y / BIN).floor() as i64);
        let down = (self.bins.len() / self.across) as i64;
        let mut best = (radius * radius, None);
        for cy in (by - 1).max(0)..(by + 2).min(down) {
            for cx in (bx - 1).max(0)..(bx + 2).min(self.across as i64) {
                for &i in &self.bins[cy as usize * self.across + cx as usize] {
                    let s = self.list[i as usize];
                    let d = (s.0 - x).powi(2) + (s.1 - y).powi(2);
                    if d < best.0 {
                        best = (d, Some(s));
                    }
                }
            }
        }
        best.1
    }
}

/// Solve `a × x = b` (symmetric, positive), in place.
fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for i in 0..n {
        let p = (i..n).max_by(|&x, &y| a[x][i].abs().total_cmp(&a[y][i].abs()))?;
        a.swap(i, p);
        b.swap(i, p);
        if a[i][i].abs() < 1e-12 {
            return None;
        }
        for r in i + 1..n {
            let k = a[r][i] / a[i][i];
            let (top, below) = a.split_at_mut(r);
            for (v, p) in below[0][i..].iter_mut().zip(&top[i][i..]) {
                *v -= k * p;
            }
            b[r] -= k * b[i];
        }
    }
    for i in (0..n).rev() {
        let s: f64 = (i + 1..n).map(|c| a[i][c] * b[c]).sum();
        b[i] = (b[i] - s) / a[i][i];
    }
    Some(b)
}

/// Star of the reference found again in photo `photo`.
struct Pair {
    photo: usize,
    from: (f64, f64),
    to: (f64, f64),
}

fn pairs(sky: &Sky, reference: &Stars, others: &[Stars], radius: f64) -> Vec<Pair> {
    let mut v = Vec::new();
    for (photo, other) in others.iter().enumerate() {
        for &from in &reference.list {
            if let Some(to) = sky.moved(photo, from.0, from.1).and_then(|p| other.near(p, radius)) {
                v.push(Pair { photo, from, to });
            }
        }
    }
    v
}

/// Best sky for these pairs. `start` holds what was known beforehand: the
/// result stays close to it unless the stars say otherwise.
fn refine(start: &Sky, now: &Sky, pairs: &[Pair], width: f64) -> Option<Sky> {
    /// Accuracy of a star, and distance from which it counts less (pixels).
    const STAR_SIGMA: f64 = 0.3;
    const DOUBT: f64 = 0.6;
    const STEP: f64 = 1e-3;
    let n = 6 + now.times.len();
    let miss = |s: &Sky| -> Vec<(f64, f64)> {
        pairs.iter().map(|p| s.moved(p.photo, p.from.0, p.from.1).map_or((0.0, 0.0), |m| (m.0 - p.to.0, m.1 - p.to.1))).collect()
    };
    // Distance from what was known, in the units of `nudged`
    let known: Vec<f64> = {
        let (a, b) = (&now.lens, &start.lens);
        let mut v = vec![0.0, 0.0, (a.focal / b.focal).ln() / FOCAL_SIGMA, (a.distortion - b.distortion) / DISTORTION_SIGMA];
        v.extend([(a.centre.0 - b.centre.0) / (CENTRE_SIGMA * width), (a.centre.1 - b.centre.1) / (CENTRE_SIGMA * width)]);
        v.extend(now.times.iter().zip(&start.times).map(|(a, b)| (a - b) / TIME_SIGMA));
        v
    };
    let base = miss(now);
    let slopes: Vec<Vec<(f64, f64)>> = (0..n)
        .map(|i| {
            let mut p = vec![0.0; n];
            p[i] = STEP;
            miss(&now.nudged(&p, width)).iter().zip(&base).map(|(a, b)| ((a.0 - b.0) / STEP, (a.1 - b.1) / STEP)).collect()
        })
        .collect();
    let weight: Vec<f64> = base.iter().map(|m| 1.0 / (m.0.hypot(m.1) / DOUBT).max(1.0) / (STAR_SIGMA * STAR_SIGMA)).collect();
    let sum = |f: &dyn Fn(usize) -> f64| -> f64 { (0..pairs.len()).map(|i| weight[i] * f(i)).sum() };
    let mut a = vec![vec![0.0; n]; n];
    let mut b = vec![0.0; n];
    for i in 0..n {
        for j in 0..=i {
            a[i][j] = sum(&|k| slopes[i][k].0 * slopes[j][k].0 + slopes[i][k].1 * slopes[j][k].1);
            a[j][i] = a[i][j];
        }
        b[i] = -sum(&|k| slopes[i][k].0 * base[k].0 + slopes[i][k].1 * base[k].1);
        // The pole can be anywhere
        a[i][i] += if i < 2 { 1e-6 } else { 1.0 };
        b[i] -= known[i];
    }
    let step: Vec<f64> = solve(a, b)?.iter().map(|v| v.clamp(-2.0, 2.0)).collect();
    Some(now.nudged(&step, width))
}

/// Find the sky that explains the stars of all the photos.
fn find_sky(reference: &Stars, others: &[Stars], times: &[f64], focal: f64, w: usize, h: usize) -> Option<Sky> {
    /// Directions tried for the pole: one every 7° or so.
    const POLES: usize = 900;
    if reference.list.len() < MIN_STARS {
        return None;
    }
    let mut best: Option<(f64, Sky)> = None;
    for projection in [Projection::Rectilinear, Projection::Fisheye] {
        let lens = Lens::new(projection, focal, w, h);
        let mut tries: Vec<(usize, Sky)> = (0..POLES)
            .map(|i| {
                // Points evenly spread on a sphere
                let z = 1.0 - (2 * i + 1) as f64 / POLES as f64;
                let (s, c) = (i as f64 * 2.399_963_229_728_653).sin_cos();
                let r = (1.0 - z * z).sqrt();
                let sky = Sky { lens, pole: [r * c, r * s, z], times: times.to_vec() };
                (pairs(&sky, reference, others, 4.0).len(), sky)
            })
            .collect();
        tries.sort_by_key(|t| std::cmp::Reverse(t.0));
        for (_, start) in tries.into_iter().take(4) {
            let mut sky = start.clone();
            for radius in [4.0, 4.0, 3.0, 2.5, 2.0, 1.5, 1.5, 1.5] {
                let p = pairs(&sky, reference, others, radius);
                match refine(&start, &sky, &p, w as f64) {
                    Some(s) if p.len() >= MIN_STARS => sky = s,
                    _ => break,
                }
            }
            // Every star missed costs as much as one at the limit
            let cost: f64 = -pairs(&sky, reference, others, 1.5)
                .iter()
                .map(|p| sky.moved(p.photo, p.from.0, p.from.1).map_or(0.0, |m| 2.25 - (m.0 - p.to.0).powi(2) - (m.1 - p.to.1).powi(2)))
                .sum::<f64>();
            if best.as_ref().is_none_or(|b| cost < b.0) {
                best = Some((cost, sky));
            }
        }
    }
    best.map(|b| b.1)
}

/// Stars found again in one photo, and how far from their place (pixels, rms).
fn check(sky: &Sky, reference: &Stars, others: &[Stars], n: usize) -> (usize, f64) {
    let d: Vec<f64> = reference
        .list
        .iter()
        .filter_map(|s| {
            let m = sky.moved(n, s.0, s.1)?;
            others[n].near(m, 2.0).map(|t| (t.0 - m.0).powi(2) + (t.1 - m.1).powi(2))
        })
        .collect();
    (d.len(), (d.iter().sum::<f64>() / d.len().max(1) as f64).sqrt())
}

/// Level of the image without its details: median of each tile, one map per
/// position of the Bayer cell.
struct Level {
    maps: [Vec<f32>; 4],
    across: usize,
    down: usize,
}

impl Level {
    fn new(planes: &Planes, cw: usize, ch: usize) -> Self {
        let (across, down) = (cw.div_ceil(TILE), ch.div_ceil(TILE));
        let maps = std::array::from_fn(|p| {
            let mut v = Vec::with_capacity(TILE * TILE);
            (0..across * down)
                .map(|t| {
                    v.clear();
                    let (x, y) = (t % across * TILE, t / across * TILE);
                    for cy in y..(y + TILE).min(ch) {
                        v.extend_from_slice(&planes[p][cy * cw + x..cy * cw + (x + TILE).min(cw)]);
                    }
                    let mid = v.len() / 2;
                    *v.select_nth_unstable_by(mid, f32::total_cmp).1
                })
                .collect()
        });
        Self { maps, across, down }
    }

    fn row(&self, p: usize, cy: f32, cells: impl Iterator<Item = f32>) -> Vec<f32> {
        smooth_row(&self.maps[p], self.across, self.down, cy, cells)
    }
}

/// Values between the centres of the tiles of a map, along a row of cells.
fn smooth_row(map: &[f32], across: usize, down: usize, cy: f32, cells: impl Iterator<Item = f32>) -> Vec<f32> {
    let place = |c: f32, n: usize| {
        let t = ((c + 0.5) / TILE as f32 - 0.5).clamp(0.0, (n - 1) as f32);
        let i = (t as usize).min(n.saturating_sub(2));
        (i, (i + 1).min(n - 1), t - i as f32)
    };
    let (y0, y1, fy) = place(cy, down);
    cells
        .map(|cx| {
            let (x0, x1, fx) = place(cx, across);
            let at = |y: usize| map[y * across + x0] * (1.0 - fx) + map[y * across + x1] * fx;
            at(y0) * (1.0 - fy) + at(y1) * fy
        })
        .collect()
}

/// A photo ready to be aligned.
struct Photo {
    planes: Planes,
    level: Level,
    stars: Stars,
}

fn add_level(mut planes: Planes, level: &Level, cw: usize, times: f32) -> Planes {
    for (p, plane) in planes.iter_mut().enumerate() {
        for (cy, row) in plane.chunks_exact_mut(cw).enumerate() {
            let l = level.row(p, cy as f32, (0..cw).map(|x| x as f32));
            row.iter_mut().zip(&l).for_each(|(v, l)| *v += times * l);
        }
    }
    planes
}

/// Details of each plane: the photo without its level.
fn details(planes: &Planes, level: &Level, cw: usize) -> Planes {
    add_level(planes.clone(), level, cw, -1.0)
}

fn with_level(details: Planes, level: &Level, cw: usize) -> Planes {
    add_level(details, level, cw, 1.0)
}

/// Lonely pixels far above everything around, in one colour only: hot
/// pixels. Interpolated, one would spread over 6 x 6 cells.
fn without_hot_pixels(details: &mut Planes, sigma: &[f32; 4], cw: usize, ch: usize) {
    let mut found = Vec::new();
    for p in 0..4 {
        let v = &details[p];
        for cy in 1..ch.saturating_sub(1) {
            for i in cy * cw + 1..(cy + 1) * cw - 1 {
                let x = v[i];
                if x < 6.0 * sigma[p] || (0..4).any(|q| q != p && details[q][i] > 0.3 * x) {
                    continue;
                }
                let around = [i - cw - 1, i - cw, i - cw + 1, i - 1, i + 1, i + cw - 1, i + cw, i + cw + 1].map(|j| v[j]);
                if around.iter().all(|&a| a < 0.3 * x) {
                    found.push((p, i, around.iter().sum::<f32>() / 8.0));
                }
            }
        }
    }
    for (p, i, v) in found {
        details[p][i] = v;
    }
}

/// A small bright point.
#[derive(Debug, Clone, Copy)]
struct Point {
    peak: f32,
    /// Brightest cell.
    cell: usize,
    /// Centre, in pixels.
    at: (f64, f64),
}

/// Small bright points, `clear` times above the noise, seen by several
/// colours, with darker sky all around.
fn points(details: &Planes, sigma: &[f32; 4], clear: f32, cw: usize, ch: usize) -> Vec<Point> {
    const RING: i64 = 4;
    let sum: Vec<f32> = (0..cw * ch).map(|i| details.iter().map(|p| p[i]).sum()).collect();
    let noise = sigma.iter().map(|s| s * s).sum::<f32>().sqrt();
    let mut found = Vec::new();
    let edge = RING as usize + 1;
    for cy in edge..ch.saturating_sub(edge) {
        for cx in edge..cw - edge {
            let i = cy * cw + cx;
            let peak = sum[i];
            if peak < clear * noise {
                continue;
            }
            let at = |dx: i64, dy: i64| sum[(i as i64 + dy * cw as i64 + dx) as usize];
            let highest = (-1..=1).all(|dy| (-1..=1).all(|dx| at(dx, dy) < peak || (dx, dy) <= (0, 0) && at(dx, dy) <= peak));
            let best = (0..4).map(|p| details[p][i]).fold(0f32, f32::max);
            // The colour that sees it best is not the only one
            if !highest || peak - best < 3.0 * noise {
                continue;
            }
            let ring = [(RING, 0), (-RING, 0), (0, RING), (0, -RING), (3, 3), (-3, 3), (3, -3), (-3, -3)].map(|(x, y)| at(x, y));
            let sky = ring.iter().sum::<f32>() / 8.0;
            if ring.iter().any(|&r| r > peak * 0.4) {
                continue;
            }
            let (mut m, mut mx, mut my) = (0f64, 0f64, 0f64);
            for dy in -2i64..=2 {
                for dx in -2i64..=2 {
                    for (p, d) in details.iter().enumerate() {
                        let v = (d[(i as i64 + dy * cw as i64 + dx) as usize] - sky / 4.0).max(0.0) as f64;
                        m += v;
                        mx += v * (2 * dx + (p % 2) as i64) as f64;
                        my += v * (2 * dy + (p / 2) as i64) as f64;
                    }
                }
            }
            found.push(Point { peak, cell: i, at: (2.0 * cx as f64 + mx / m, 2.0 * cy as f64 + my / m) });
        }
    }
    found
}

/// The brightest stars of each part of the image, so that they cover it.
fn stars(details: &Planes, sigma: &[f32; 4], cw: usize, ch: usize) -> Stars {
    let down = (STARS_ACROSS * ch).div_ceil(cw).max(1);
    let mut parts: Vec<Vec<Point>> = vec![Vec::new(); STARS_ACROSS * down];
    for p in points(details, sigma, 6.0, cw, ch) {
        parts[(p.cell / cw * down / ch) * STARS_ACROSS + p.cell % cw * STARS_ACROSS / cw].push(p);
    }
    let list = parts
        .into_iter()
        .flat_map(|mut p| {
            p.sort_by(|a, b| b.peak.total_cmp(&a.peak));
            p.truncate(STARS_PER_PART);
            p
        })
        .map(|p| p.at)
        .collect();
    Stars::new(list, cw * 2, ch * 2)
}

/// Weights of a Lanczos interpolation over six samples, for 256 positions
/// between two of them.
fn lanczos() -> Vec<[f32; 6]> {
    (0..=256)
        .map(|i| {
            let f = i as f64 / 256.0;
            let w: [f64; 6] = std::array::from_fn(|k| {
                let x = (k as f64 - 2.0 - f) * std::f64::consts::PI;
                if x.abs() < 1e-9 { 1.0 } else { 3.0 * x.sin() * (x / 3.0).sin() / (x * x) }
            });
            let s: f64 = w.iter().sum();
            w.map(|v| (v / s) as f32)
        })
        .collect()
}

/// Photo `n` turned onto the reference: its details follow the stars, its
/// level does not. Outside of the photo: as it was.
fn turned(photo: &Photo, details: &Planes, sky: &Sky, n: usize, cw: usize, ch: usize) -> Planes {
    /// The motion is computed every so many cells, and is smooth in between.
    const GRID: usize = 16;
    let table = lanczos();
    let gw = cw / GRID + 2;
    let motion = |cy: usize| -> Vec<Option<(f64, f64)>> {
        (0..gw).map(|g| sky.moved(n, (g * GRID * 2) as f64, (cy * 2) as f64).map(|m| (m.0 - (g * GRID * 2) as f64, m.1 - (cy * 2) as f64))).collect()
    };
    let mut out = photo.planes.clone();
    let mut above = motion(0);
    for top in (0..ch).step_by(GRID) {
        let below = motion(top + GRID);
        for cy in top..(top + GRID).min(ch) {
            let fy = (cy - top) as f64 / GRID as f64;
            let shift: Vec<Option<(f64, f64)>> = (0..gw)
                .map(|g| Some((above[g]?.0 * (1.0 - fy) + below[g]?.0 * fy, above[g]?.1 * (1.0 - fy) + below[g]?.1 * fy)))
                .collect();
            for p in 0..4 {
                let level = photo.level.row(p, cy as f32, (0..cw).map(|x| x as f32));
                let row = &mut out[p][cy * cw..(cy + 1) * cw];
                for (cx, v) in row.iter_mut().enumerate() {
                    let (g, fx) = (cx / GRID, (cx % GRID) as f64 / GRID as f64);
                    let (Some(a), Some(b)) = (shift[g], shift[g + 1]) else { continue };
                    // Two pixels per cell, whatever the colour
                    let x = cx as f64 + (a.0 * (1.0 - fx) + b.0 * fx) / 2.0;
                    let y = cy as f64 + (a.1 * (1.0 - fx) + b.1 * fx) / 2.0;
                    if x < 2.0 || y < 2.0 || x >= (cw - 3) as f64 || y >= (ch - 3) as f64 {
                        continue;
                    }
                    let (ix, iy) = (x as usize, y as usize);
                    let (kx, ky) = (&table[((x - ix as f64) * 256.0).round() as usize], &table[((y - iy as f64) * 256.0).round() as usize]);
                    let mut s = 0f32;
                    for (j, wy) in ky.iter().enumerate() {
                        let from = (iy + j - 2) * cw + ix - 2;
                        let line: f32 = details[p][from..from + 6].iter().zip(kx).map(|(v, w)| v * w).sum();
                        s += wy * line;
                    }
                    *v = level[cx] + s;
                }
            }
        }
        above = below;
    }
    out
}

/// Mean of several photos, without its level, a little smoothed: a faint star
/// covers several cells.
fn mean_details(photos: &[&Planes], cw: usize, ch: usize) -> Planes {
    let mean: Planes = std::array::from_fn(|p| {
        let mut v = vec![0f32; cw * ch];
        photos.iter().for_each(|o| v.iter_mut().zip(&o[p]).for_each(|(v, o)| *v += o / photos.len() as f32));
        v
    });
    let level = Level::new(&mean, cw, ch);
    details(&mean, &level, cw).map(|v| {
        let mut out = vec![0f32; v.len()];
        for cy in 1..ch - 1 {
            for cx in 1..cw - 1 {
                let i = cy * cw + cx;
                let row = |i: usize| v[i - 1] + 2.0 * v[i] + v[i + 1];
                out[i] = (row(i - cw) + 2.0 * row(i) + row(i + cw)) / 16.0;
            }
        }
        out
    })
}
/// Noise left by this smoothing.
const SMOOTHED: f32 = 0.375;

/// Stars too faint for one photo, found in all of them together once turned.
/// A lamp or a hot pixel is brighter in the photos as they are.
fn faint_stars(turned: &[&Planes], still: &[&Planes], sigma: &[f32; 4], cw: usize, ch: usize) -> Vec<usize> {
    let sigma = sigma.map(|s| s * SMOOTHED / (turned.len() as f32).sqrt());
    let (moved, fixed) = (mean_details(turned, cw, ch), mean_details(still, cw, ch));
    let sum = |d: &Planes, i: usize| d.iter().map(|p| p[i]).sum::<f32>();
    points(&moved, &sigma, 5.0, cw, ch).into_iter().filter(|p| p.peak > 1.3 * sum(&fixed, p.cell)).map(|p| p.cell).collect()
}

/// 1 within `full` cells of the points, 0 further than `none`.
fn around_points(cells: &[usize], full: f32, none: f32, cw: usize, ch: usize) -> Vec<f32> {
    let mut out = vec![0f32; cw * ch];
    let r = none.ceil() as i64;
    for &i in cells {
        let (x, y) = ((i % cw) as i64, (i / cw) as i64);
        for cy in (y - r).max(0)..(y + r + 1).min(ch as i64) {
            for cx in (x - r).max(0)..(x + r + 1).min(cw as i64) {
                let d = ((cx - x) as f32).hypot((cy - y) as f32);
                let o = &mut out[cy as usize * cw + cx as usize];
                *o = o.max(((none - d) / (none - full)).clamp(0.0, 1.0));
            }
        }
    }
    out
}

/// Difference with the reference over squares of 3 x 3 cells, one sum per
/// tile (1 per cell when there is only noise). Strong differences are capped:
/// one bright star must not decide for a whole tile.
fn difference(reference: &Planes, other: &Planes, variance: &Planes, cw: usize, ch: usize) -> Vec<f32> {
    const CAP: f32 = 9.0;
    let across = cw.div_ceil(TILE);
    let mut chi = vec![0f32; cw * ch];
    for p in 0..4 {
        let d: Vec<f32> = other[p].iter().zip(&reference[p]).map(|(a, b)| a - b).collect();
        for ((c, m), v) in chi.iter_mut().zip(box_mean(&d, cw, ch, 1)).zip(&variance[p]) {
            *c += m * m * 9.0 / v / 4.0;
        }
    }
    let mut out = vec![0f32; across * ch.div_ceil(TILE)];
    for (i, c) in chi.iter().enumerate() {
        out[i / cw / TILE * across + i % cw / TILE] += c.min(CAP);
    }
    out
}

/// Share of the noise of a difference left by the interpolation, over the
/// squares of [`difference`]: without it, blur would look like a better match.
fn interpolated_noise() -> f32 {
    let table = lanczos();
    let one: f32 = table[..256]
        .iter()
        .map(|w| {
            // Three neighbouring interpolated samples, added
            let mut s = [0f32; 8];
            for k in 0..3 {
                w.iter().enumerate().for_each(|(i, v)| s[i + k] += v);
            }
            s.iter().map(|v| v * v).sum::<f32>() / 3.0
        })
        .sum::<f32>()
        / 256.0;
    (1.0 + one * one) / 2.0
}

/// Share of the turned version to use in each tile. `gain`: how much more it
/// looks like the reference (sum per tile), `noise`: what chance gives. A tile
/// that says nothing asks those around it, further and further.
fn choice(gain: &[f32], noise: f32, across: usize) -> Vec<f32> {
    let down = gain.len() / across;
    let mut out = vec![f32::NAN; gain.len()];
    for radius in [0usize, 1, 2, 4, 8, 16] {
        // Mean, brought back to a sum over the tiles really there
        let mean = box_mean(gain, across, down, radius);
        for (i, o) in out.iter_mut().enumerate().filter(|(_, o)| o.is_nan()) {
            let (x, y) = (i % across, i / across);
            let side = |c: usize, n: usize| (c + radius).min(n - 1) + 1 - c.saturating_sub(radius);
            let tiles = (side(x, across) * side(y, down)) as f32;
            let z = mean[i] * tiles.sqrt() / noise;
            if z.abs() > 5.0 {
                *o = (z > 0.0) as u8 as f32;
            }
        }
    }
    // Nothing to see anywhere near: no difference either
    out.iter_mut().filter(|o| o.is_nan()).for_each(|o| *o = 1.0);
    box_mean(&out, across, down, 1)
}

/// What the alignment did, for the person and for other programs.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct SkyStats {
    /// Photos turned onto the stars of the reference.
    pub photos: usize,
    /// Stars found again, on average per photo.
    pub stars: usize,
    /// How far they fall from their place (pixels).
    pub residual_px: f64,
    pub projection: Projection,
    /// Largest motion undone (pixels).
    pub motion_px: f64,
    /// Share of the image where the turned photos were used (%), besides the
    /// stars themselves.
    pub sky_percent: f64,
    /// Stars seen by all the photos together, faint ones included.
    pub faint_stars: usize,
}

/// Result of [`align`].
pub struct Aligned {
    pub stats: SkyStats,
    /// Per cell, 1 on a star: measured there by all the photos, it is not
    /// noise, whatever it looks like in the end.
    pub stars: Vec<f32>,
}

fn in_parallel<T: Send, R: Send>(jobs: Vec<T>, threads: usize, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    let mut jobs = jobs.into_iter();
    let mut out = Vec::new();
    loop {
        let group: Vec<T> = jobs.by_ref().take(threads.max(1)).collect();
        if group.is_empty() {
            return out;
        }
        std::thread::scope(|s| {
            let running: Vec<_> = group.into_iter().map(|j| s.spawn(|| f(j))).collect();
            out.extend(running.into_iter().map(|r| r.join().expect("alignment thread")));
        });
    }
}

/// Bring `others` (photo, seconds from the reference) onto the stars of
/// `reference`, in place. Size in cells. `focal`: in pixels, within 10 %. `noise`: that of the
/// difference of two photos. None, and nothing changed, when the stars do not
/// allow it.
pub fn align(reference: &Planes, others: &mut [Planes], seconds: &[f64], (cw, ch): (usize, usize), focal: f64, noise: Noise, threads: usize) -> Option<Aligned> {
    let (w, h) = (cw * 2, ch * 2);
    if cw < 4 * TILE || ch < 4 * TILE || others.is_empty() || !(focal.is_finite() && focal > 0.0) {
        return None;
    }
    // Noise of one photo in the middle of its levels
    let sigma_at = |level: &Level| -> [f32; 4] {
        std::array::from_fn(|p| {
            let mut m = level.maps[p].clone();
            let mid = m.len() / 2;
            (noise.variance(*m.select_nth_unstable_by(mid, f32::total_cmp).1) / 2.0).sqrt()
        })
    };
    let prepare = |planes: Planes| -> (Photo, Planes) {
        let level = Level::new(&planes, cw, ch);
        let sigma = sigma_at(&level);
        let mut d = details(&planes, &level, cw);
        without_hot_pixels(&mut d, &sigma, cw, ch);
        let stars = stars(&d, &sigma, cw, ch);
        (Photo { planes, level, stars }, d)
    };
    let (first, plain) = prepare(reference.clone());
    if first.stars.list.len() < MIN_STARS {
        return None;
    }
    let photos = in_parallel(others.iter().collect(), threads, |p: &Planes| prepare(p.clone()));
    let (photos, details): (Vec<Photo>, Vec<Planes>) = photos.into_iter().unzip();
    let (mut found, photos): (Vec<Stars>, Vec<Photo>) = photos.into_iter().map(|mut p| (std::mem::replace(&mut p.stars, Stars::new(Vec::new(), w, h)), p)).unzip();
    let sky = find_sky(&first.stars, &found, seconds, focal, w, h)?;
    let checks: Vec<(usize, f64)> = (0..others.len()).map(|n| check(&sky, &first.stars, &found, n)).collect();
    found.clear();
    // Most of the stars must be there again, not a few by chance
    let good: Vec<usize> = (0..others.len())
        .filter(|&n| checks[n].0 >= MIN_STARS.max(first.stars.list.len() / 5) && checks[n].1 <= MAX_RESIDUAL_PX)
        .collect();
    if good.is_empty() {
        return None;
    }
    // Hot pixels stay in place: they would always speak for the ground
    let plain = with_level(plain, &first.level, cw);
    let variance: Planes = std::array::from_fn(|p| box_mean(&reference[p], cw, ch, 3).iter().map(|&l| noise.variance(l)).collect());
    let blur = interpolated_noise();
    let work = in_parallel(good.clone(), threads, |n| {
        let t = turned(&photos[n], &details[n], &sky, n, cw, ch);
        let still = difference(&plain, &with_level(details[n].clone(), &photos[n].level, cw), &variance, cw, ch);
        let moved = difference(&plain, &t, &variance, cw, ch);
        let gain: Vec<f32> = still.iter().zip(&moved).map(|(s, m)| s - m / blur).collect();
        (t, gain)
    });
    let across = cw.div_ceil(TILE);
    let (turned, gains): (Vec<Planes>, Vec<Vec<f32>>) = work.into_iter().unzip();
    let gain: Vec<f32> = (0..gains[0].len()).map(|i| gains.iter().map(|g| g[i]).sum()).collect();
    // Independent squares: a ninth of the cells, four colours. The photos
    // share the reference: their differences go together
    let cells = (TILE * TILE) as f32;
    let chance = cells * (2.0 / (cells / 9.0 * 4.0)).sqrt() * good.len() as f32;
    let share = choice(&gain, chance, across);
    let down = share.len() / across;
    let faint = faint_stars(&turned.iter().collect::<Vec<_>>(), &good.iter().map(|&n| &photos[n].planes).collect::<Vec<_>>(), &sigma_at(&first.level), cw, ch);
    // A star in front of an aurora, which does not turn, still turns
    let near = around_points(&faint, 3.5, 6.0, cw, ch);
    for (&n, t) in good.iter().zip(&turned) {
        for (own, t) in others[n].iter_mut().zip(t) {
            for (cy, (own, t)) in own.chunks_exact_mut(cw).zip(t.chunks_exact(cw)).enumerate() {
                let s = smooth_row(&share, across, down, cy as f32, (0..cw).map(|x| x as f32));
                for (((o, t), s), n) in own.iter_mut().zip(t).zip(&s).zip(&near[cy * cw..]) {
                    *o += s.max(*n) * (t - *o);
                }
            }
        }
    }
    let farthest = |n: usize| {
        let points = [(0.0, 0.0), (w as f64, 0.0), (0.0, h as f64), (w as f64, h as f64), (w as f64 / 2.0, h as f64 / 2.0)];
        points.iter().filter_map(|&(x, y)| sky.moved(n, x, y).map(|m| (m.0 - x).hypot(m.1 - y))).fold(0.0, f64::max)
    };
    let count = good.len() as f64;
    let round = |v: f64| (v * 100.0).round() / 100.0;
    let stats = SkyStats {
        photos: good.len(),
        stars: (good.iter().map(|&n| checks[n].0).sum::<usize>() as f64 / count).round() as usize,
        residual_px: round(good.iter().map(|&n| checks[n].1).sum::<f64>() / count),
        projection: sky.lens.projection,
        motion_px: round(good.iter().map(|&n| farthest(n)).fold(0.0, f64::max)),
        sky_percent: round(share.iter().sum::<f32>() as f64 / share.len() as f64 * 100.0),
        faint_stars: faint.len(),
    };
    Some(Aligned { stats, stars: around_points(&faint, 2.0, 4.0, cw, ch) })
}

/// Pixel size (µm) of a camera from the name in its files.
fn known_pixel_um(model: &str) -> Option<f64> {
    // ZWO: size given by the maker, for files that do not say it
    if model.to_ascii_lowercase().contains("asi294") {
        return Some(4.63);
    }
    crate::camera::known_sensor(model).map(|s| s.pixel_um)
}

/// Focal length of a photo in pixels: `focal_mm` when given, otherwise as
/// written in the DNG. None when one of the two sizes is unknown.
pub fn focal_px(photo: &Path, focal_mm: Option<f64>) -> Option<f64> {
    let lens = crate::core::dng::lens_settings(photo)?;
    let pixel_um = lens.pixel_um.or_else(|| known_pixel_um(&lens.model))?;
    Some(focal_mm.or(lens.focal_mm)? * 1000.0 / pixel_um)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::denoise::XorShift;

    /// ZWO ASI294MC.
    const W: usize = 4144;
    const H: usize = 2822;

    fn real_lens(projection: Projection, focal: f64, distortion: f64) -> Lens {
        let mut l = Lens { distortion, ..Lens::new(projection, focal, W, H) };
        l.centre.0 += 12.0;
        l.centre.1 -= 8.0;
        l
    }

    fn uniform(rng: &mut XorShift) -> f64 {
        rng.next_u32() as f64 / u32::MAX as f64
    }

    const TIMES: [f64; 8] = [-11.2, 11.6, -23.3, 22.8, -34.1, 34.9, -46.2, 45.7];

    #[test]
    fn a_lens_goes_both_ways() {
        for l in [real_lens(Projection::Rectilinear, 1620.0, -0.025), real_lens(Projection::Fisheye, 1700.0, 0.03)] {
            for (x, y) in [(0.0, 0.0), (2000.0, 1400.0), (4143.0, 2821.0), (100.0, 2500.0)] {
                let p = l.pixel(l.direction(x, y)).unwrap();
                assert!((p.0 - x).hypot(p.1 - y) < 1e-3, "{:?} -> {:?}", (x, y), p);
            }
        }
        // Edge of the field of the 7.5 mm lens: 52° from the centre
        let l = Lens::new(Projection::Rectilinear, 7500.0 / 4.63, W, H);
        assert!((l.direction(0.0, l.centre.1)[2].acos().to_degrees() - 52.0).abs() < 0.1);
    }

    /// Stars of the reference and of the others, `error` pixels of doubt.
    fn seen(sky: &Sky, n: usize, error: f64, rng: &mut XorShift) -> (Stars, Vec<Stars>) {
        let list: Vec<(f64, f64)> = (0..n).map(|_| (uniform(rng) * W as f64, uniform(rng) * H as f64)).collect();
        let doubt = |p: (f64, f64), rng: &mut XorShift| (p.0 + error * rng.gaussian(), p.1 + error * rng.gaussian());
        let inside = |p: &(f64, f64)| p.0 > 0.0 && p.1 > 0.0 && p.0 < W as f64 && p.1 < H as f64;
        let others = (0..sky.times.len())
            .map(|k| Stars::new(list.iter().filter_map(|s| sky.moved(k, s.0, s.1)).map(|p| doubt(p, rng)).filter(inside).collect(), W, H))
            .collect();
        (Stars::new(list.iter().map(|&s| doubt(s, rng)).filter(inside).collect(), W, H), others)
    }

    #[test]
    fn the_sky_is_found_up_to_the_corners() {
        // The lens is not quite the one announced, the times are rounded
        let announced = 1620.0;
        for (projection, focal, distortion) in [(Projection::Rectilinear, 1669.0, -0.025), (Projection::Fisheye, 1590.0, -0.02)] {
            let truth = Sky { lens: real_lens(projection, focal, distortion), pole: unit([0.5, -0.6, 0.3]), times: TIMES.to_vec() };
            let (reference, others) = seen(&truth, 200, 0.3, &mut XorShift::new(3));
            let times = TIMES.map(f64::round);
            let sky = find_sky(&reference, &others, &times, announced, W, H).unwrap();
            assert_eq!(sky.lens.projection, projection);
            for n in 0..TIMES.len() {
                let (stars, rms) = check(&sky, &reference, &others, n);
                assert!(stars > 170 && rms < 0.7, "{} stars, {:.2} px", stars, rms);
                for (x, y) in [(0.0, 0.0), (4100.0, 0.0), (4100.0, 2800.0), (0.0, 2800.0), (2000.0, 1400.0)] {
                    let (a, b) = (sky.moved(n, x, y).unwrap(), truth.moved(n, x, y).unwrap());
                    assert!((a.0 - b.0).hypot(a.1 - b.1) < 0.5, "{:?}: {:?} instead of {:?}", (x, y), a, b);
                }
            }
        }
    }

    /// Photos in cells: stars that turn, lamps, a hot pixel and a striped
    /// ground that do not.
    fn night(sky: &Sky, cw: usize, ch: usize, stars: &[(f64, f64, f64)], rng: &mut XorShift, n: Option<usize>) -> Planes {
        let mut v: Planes = std::array::from_fn(|_| vec![0f32; cw * ch]);
        let ground = ch * 3 / 4;
        for (p, plane) in v.iter_mut().enumerate() {
            for (i, c) in plane.iter_mut().enumerate() {
                let (x, y) = (i % cw, i / cw);
                *c = if y >= ground { 20.0 + (x / 3 % 2) as f32 * 40.0 } else { 80.0 };
                *c += 5.0 * rng.gaussian() as f32;
                *c += if p == 0 && i % 4999 == 7 { 400.0 } else { 0.0 };
            }
        }
        for &(x, y, light) in stars {
            let Some((x, y)) = n.map_or(Some((x, y)), |n| sky.moved(n, x, y)) else { continue };
            for dy in -8i64..=8 {
                for dx in -8i64..=8 {
                    let (px, py) = (x.round() as i64 + dx, y.round() as i64 + dy);
                    if px >= 0 && py >= 0 && px < 2 * cw as i64 && py < 2 * ground as i64 {
                        let d = (px as f64 - x).powi(2) + (py as f64 - y).powi(2);
                        let p = (py % 2 * 2 + px % 2) as usize;
                        v[p][(py / 2) as usize * cw + (px / 2) as usize] += (light * (-d / (2.0 * 1.3 * 1.3)).exp()) as f32;
                    }
                }
            }
        }
        v
    }

    #[test]
    fn stars_are_brought_together_and_the_ground_stays() {
        let (cw, ch, focal) = (384, 288, 1500.0);
        let truth = Sky { lens: Lens::new(Projection::Rectilinear, focal * 1.02, cw * 2, ch * 2), pole: unit([0.3, -0.9, 0.2]), times: TIMES.to_vec() };
        let mut rng = XorShift::new(11);
        // Bright ones to align, faint ones lost in the noise of one photo
        let stars: Vec<(f64, f64, f64)> = (0..110).map(|i| (uniform(&mut rng) * 760.0, uniform(&mut rng) * 420.0, if i < 60 { 150.0 } else { 9.0 })).collect();
        let reference = night(&truth, cw, ch, &stars, &mut rng, None);
        let before: Vec<Planes> = (0..TIMES.len()).map(|n| night(&truth, cw, ch, &stars, &mut rng, Some(n))).collect();
        let noise = Noise { base: 50.0, slope: 0.0 };
        let mut after = before.clone();
        let a = align(&reference, &mut after, &TIMES.map(f64::round), (cw, ch), focal, noise, 2).expect("enough stars");
        assert!(a.stats.photos == 8 && a.stats.residual_px < 0.6 && a.stats.motion_px > 3.0, "{:?}", a.stats);
        // Far from the neighbours of another star
        let alone = |s: &(f64, f64, f64)| s.0 > 40.0 && s.0 < 720.0 && s.1 > 40.0 && s.1 < 380.0 && stars.iter().all(|o| o == s || (o.0 - s.0).hypot(o.1 - s.1) > 14.0);
        let light = |photos: &[Planes], s: &(f64, f64, f64)| -> f32 {
            let i = (s.1 / 2.0).round() as usize * cw + (s.0 / 2.0).round() as usize;
            photos.iter().flat_map(|v| v.iter().map(|p| p[i] - 80.0)).sum::<f32>() / 4.0 / photos.len() as f32
        };
        let mean = |photos: &[Planes], faint: bool| -> f32 {
            let v: Vec<f32> = stars.iter().filter(|s| (s.2 < 100.0) == faint && alone(s)).map(|s| light(photos, s)).collect();
            assert!(v.len() > 10);
            v.iter().sum::<f32>() / v.len() as f32
        };
        for faint in [false, true] {
            let (b, a) = (mean(&before, faint), mean(&after, faint));
            assert!(a > 1.5 * b, "faint: {}, {:.1} -> {:.1}", faint, b, a);
        }
        assert!(a.stats.faint_stars > 60, "{:?}", a.stats);
        // The stripes of the ground
        let stripes = |v: &Planes| (ch * 7 / 8 * cw..ch * cw - 6).step_by(6).map(|i| v[1][i / cw * cw + i % cw / 6 * 6 + 4] - v[1][i / cw * cw + i % cw / 6 * 6 + 1]).sum::<f32>();
        for (b, a) in before.iter().zip(&after) {
            assert!((stripes(a) / stripes(b) - 1.0).abs() < 0.03);
        }

        // Nothing in common with the reference, or no stars at all: no change
        let mut wrong = before.clone();
        let elsewhere: Vec<_> = stars.iter().map(|s| (760.0 - s.0, s.1, s.2)).collect();
        assert!(align(&night(&truth, cw, ch, &elsewhere, &mut rng, None), &mut wrong, &TIMES, (cw, ch), focal, noise, 2).is_none());
        assert!(align(&night(&truth, cw, ch, &[], &mut rng, None), &mut wrong, &TIMES, (cw, ch), focal, noise, 2).is_none());
        assert!(wrong == before);
    }

    #[test]
    fn a_silent_tile_follows_those_around_it() {
        let mut gain = vec![0f32; 20 * 10];
        gain[3 * 20 + 4] = 100.0; // sky above
        gain[8 * 20..].iter_mut().for_each(|g| *g = -100.0); // ground below
        let c = choice(&gain, 5.0, 20);
        assert!(c[2 * 20 + 4] > 0.5 && c[9 * 20 + 10] == 0.0);
        assert!(choice(&[0.0; 200], 5.0, 20).iter().all(|v| *v == 1.0));
    }
}
