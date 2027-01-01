//! What a photo says of its own noise, and the repair of the defects of the
//! sensor.

use crate::dng::Dng;
use crate::planes::{median, rows, Plane};

/// Variance of the noise of a sample: `gain × signal + read`, signal in raw
/// levels above the black.
#[derive(Debug, Clone, Copy)]
pub struct Noise {
    pub gain: f32,
    pub read: f32,
}

/// A photo ready to be merged: the four colours of the Bayer pattern, black
/// level removed, defects repaired.
pub struct Photo {
    pub planes: [Plane; 4],
    /// Mean of the four planes.
    pub grey: Plane,
    pub noise: Noise,
    pub light: f64,
}

impl Photo {
    pub fn new(dng: &Dng) -> Self {
        let px = dng.pixels();
        let (w, h) = (dng.width / 2, dng.height / 2);
        let mut planes = [0, 1, 2, 3].map(|c| {
            Plane::from_rows(w, h, |y, out| {
                let row = &px[(y * 2 + c / 2) * dng.width..][..dng.width];
                out.iter_mut().enumerate().for_each(|(x, o)| *o = row[x * 2 + c % 2] as f32 - dng.black[c]);
            })
        });
        let noise = measure_noise(&planes);
        for p in &mut planes {
            remove_hot_pixels(p, noise);
            remove_bands(p);
        }
        Self { grey: mean(&planes), planes, noise, light: dng.light }
    }
}

pub fn mean(p: &[Plane; 4]) -> Plane {
    Plane::from_rows(p[0].w, p[0].h, |y, out| {
        let r = [0, 1, 2, 3].map(|c| p[c].row(y));
        out.iter_mut().enumerate().for_each(|(x, o)| *o = (r[0][x] + r[1][x] + r[2][x] + r[3][x]) / 4.0);
    })
}

/// Noise against brightness, on blocks of the photo: the differences between
/// neighbours are noise, apart from stars and edges (robust spread). A line
/// through the medians of groups of blocks gives the gain and the read noise.
pub fn measure_noise(planes: &[Plane; 4]) -> Noise {
    const SIDE: usize = 32;
    let mut blocks: Vec<(f32, f32)> = Vec::new();
    for p in planes {
        for y in (0..(p.h + 1).saturating_sub(SIDE)).step_by(SIDE) {
            for x in (0..(p.w + 1).saturating_sub(SIDE)).step_by(SIDE) {
                let (mut sum, mut d) = (0.0, Vec::with_capacity(SIDE * SIDE));
                for r in y..y + SIDE {
                    let row = &p.row(r)[x..x + SIDE];
                    sum += row.iter().sum::<f32>();
                    d.extend(row.windows(2).map(|n| n[1] - n[0]));
                }
                // Mean square without the 2 % largest differences: the levels
                // are whole numbers, a median of them would jump
                d.sort_unstable_by(|a, b| a.abs().total_cmp(&b.abs()));
                let keep = d.len() * 98 / 100;
                let var = d[..keep].iter().map(|v| v * v).sum::<f32>() / keep as f32 / 2.0 / 0.8735;
                blocks.push((sum / (SIDE * SIDE) as f32, var));
            }
        }
    }
    blocks.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    // The brightest blocks are left out: lamps, Moon, saturation
    let kept = blocks.len() * 95 / 100;
    let group = (kept / 24).max(1);
    let points: Vec<(f64, f64)> = blocks[..kept]
        .chunks(group)
        .map(|g| {
            let m = g[g.len() / 2].0;
            let mut v: Vec<f32> = g.iter().map(|b| b.1).collect();
            (m as f64, median(&mut v) as f64)
        })
        .collect();
    let n = points.len().max(1) as f64;
    let (mx, my) = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
    let sxx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let sxy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    // A sky of a single brightness gives no slope: all the noise is then
    // put on the photons, which is the case of an exposure of some seconds
    let gain = if sxx > 1.0 && sxy > 0.0 { sxy / sxx } else { my / mx.max(1.0) };
    let gain = gain.max(0.01);
    Noise { gain: gain as f32, read: (my - gain * mx).max(0.05) as f32 }
}

/// Isolated bright pixels: far above every neighbour of the same colour. A
/// star spreads on several of them, and is kept.
fn remove_hot_pixels(p: &mut Plane, n: Noise) {
    let src = p.clone();
    rows(&mut p.v, src.w, |y, out| {
        if y == 0 || y + 1 >= src.h {
            return;
        }
        let (a, b, c) = (src.row(y - 1), src.row(y), src.row(y + 1));
        for x in 1..src.w - 1 {
            let mut near = [a[x - 1], a[x], a[x + 1], b[x - 1], b[x + 1], c[x - 1], c[x], c[x + 1]];
            let max = near.iter().copied().fold(f32::MIN, f32::max);
            let level = median(&mut near);
            let noise = (n.gain * level.max(0.0) + n.read).sqrt();
            // The neighbours are at the level of the sky: not the heart of a star
            if b[x] > level + 8.0 * noise && max < level + 4.0 * noise {
                out[x] = level;
            }
        }
    });
}

/// Horizontal bands: offset of a whole row that the rows around do not have.
fn remove_bands(p: &mut Plane) {
    const REACH: usize = 15;
    let (w, h) = (p.w, p.h);
    // Mean of each column over the rows around, then robust mean of the gaps
    let mut offsets = vec![0f32; h];
    let src = &*p;
    rows(&mut offsets, 1, |y, out| {
        let (y0, y1) = (y.saturating_sub(REACH), (y + REACH + 1).min(h));
        let mut around = vec![0f32; w];
        (y0..y1).for_each(|r| around.iter_mut().zip(src.row(r)).for_each(|(a, v)| *a += v));
        let n = (y1 - y0) as f32;
        let gaps: Vec<f32> = src.row(y).iter().zip(&around).map(|(v, a)| v - a / n).collect();
        let mut sizes: Vec<f32> = gaps.iter().map(|g| g.abs()).collect();
        let limit = 4.5 * median(&mut sizes);
        let (sum, count) = gaps.iter().filter(|g| g.abs() <= limit).fold((0.0, 0), |(s, n), g| (s + g, n + 1));
        out[0] = if count > w / 2 { sum / count as f32 } else { 0.0 };
    });
    rows(&mut p.v, w, |y, out| out.iter_mut().for_each(|v| *v -= offsets[y]));
}
