//! Noise left in a RAW after the merge of its neighbours (`core::raw_merge`):
//! where an aurora moves nothing can be merged, and only the neighbouring
//! pixels can help. Meant for a computer, the day after.
//!
//! No learned model: nothing here knows what an aurora looks like, so nothing
//! can be drawn that the photo does not hold.
//! 1. Non-local means (Buades, Coll and Morel, 2005): each pixel becomes the
//!    mean of the pixels around it whose neighbourhoods look alike. On two
//!    sizes, first the large blotches of colour, then the grain.
//! 2. What was removed is searched for what noise cannot make ([`stars`],
//!    [`lines`]), which is put back.
//!
//! It runs on values whose noise is the same everywhere (generalised
//! Anscombe transform).

/// Half width of the patches compared and of the area searched.
const PATCH: usize = 2;
const SEARCH: usize = 7;
/// Side of the blocks of the first size.
const COARSE: usize = 4;
/// Rows of cells a result depends on, each side: the search on the blocks,
/// then between their centres, then on the cells, then the lines.
pub const MARGIN: usize = 64;

/// Four colour planes of `w` × `h` Bayer cells, black level removed.
pub type Planes = [Vec<f32>; 4];

/// Noise of one photo: `base + slope × signal` (variance).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Noise {
    pub base: f32,
    pub slope: f32,
}

impl Noise {
    pub fn variance(&self, signal: f32) -> f32 {
        self.base + self.slope * signal.max(0.0)
    }
}

/// Mean over a square of `2 × radius + 1`, cut at the borders.
pub fn box_mean(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    // Running sums: columns of the current rows, then along the row
    let mut col = vec![0f64; w];
    for y in 0..radius.min(h) {
        for (c, &v) in col.iter_mut().zip(&src[y * w..]) {
            *c += v as f64;
        }
    }
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        if y + radius < h {
            for (c, &v) in col.iter_mut().zip(&src[(y + radius) * w..]) {
                *c += v as f64;
            }
        }
        if y > radius {
            for (c, &v) in col.iter_mut().zip(&src[(y - radius - 1) * w..]) {
                *c -= v as f64;
            }
        }
        let rows = (y + radius + 1).min(h) - y.saturating_sub(radius);
        let mut sum: f64 = col[..radius.min(w)].iter().sum();
        for x in 0..w {
            if x + radius < w {
                sum += col[x + radius];
            }
            if x > radius {
                sum -= col[x - radius - 1];
            }
            let cols = (x + radius + 1).min(w) - x.saturating_sub(radius);
            out.push((sum / (rows * cols) as f64) as f32);
        }
    }
    out
}

/// One grey image.
#[derive(Clone)]
struct Plane {
    w: usize,
    h: usize,
    v: Vec<f32>,
}

impl Plane {
    fn row(&self, y: usize) -> &[f32] {
        &self.v[y * self.w..(y + 1) * self.w]
    }

    fn map(&self, f: impl Fn(usize, f32) -> f32) -> Self {
        Self { v: self.v.iter().enumerate().map(|(i, &v)| f(i, v)).collect(), ..*self }
    }

    /// Gaussian blur, edges repeated.
    fn blur(&self, sigma: f32) -> Self {
        let r = (sigma * 3.0).ceil() as isize;
        let mut k: Vec<f32> = (-r..=r).map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp()).collect();
        let sum: f32 = k.iter().sum();
        k.iter_mut().for_each(|v| *v /= sum);
        let mut across = Vec::with_capacity(self.v.len());
        let mut wide = Vec::new();
        for y in 0..self.h {
            let src = self.row(y);
            wide.clear();
            wide.extend((-r..self.w as isize + r).map(|x| src[x.clamp(0, self.w as isize - 1) as usize]));
            across.extend(wide.windows(k.len()).map(|near| near.iter().zip(&k).map(|(a, b)| a * b).sum::<f32>()));
        }
        let mut out = vec![0f32; self.v.len()];
        for (y, out) in out.chunks_mut(self.w).enumerate() {
            for (i, &c) in k.iter().enumerate() {
                let y = (y as isize + i as isize - r).clamp(0, self.h as isize - 1) as usize;
                out.iter_mut().zip(&across[y * self.w..]).for_each(|(o, s)| *o += c * s);
            }
        }
        Self { v: out, ..*self }
    }

    /// Mean of blocks of `COARSE` × `COARSE` (smaller at the far edges).
    fn shrink(&self) -> Self {
        let (w, h) = (self.w.div_ceil(COARSE), self.h.div_ceil(COARSE));
        let mut v = Vec::with_capacity(w * h);
        for y in 0..h {
            let ys = y * COARSE..((y + 1) * COARSE).min(self.h);
            for x in 0..w {
                let xs = x * COARSE..((x + 1) * COARSE).min(self.w);
                let sum: f32 = ys.clone().map(|y| self.row(y)[xs.clone()].iter().sum::<f32>()).sum();
                v.push(sum / (xs.len() * ys.len()) as f32);
            }
        }
        Self { w, h, v }
    }

    /// Back to `w` × `h`, between the centres of the blocks of [`Self::shrink`].
    fn enlarge(&self, w: usize, h: usize) -> Self {
        let at = |i: usize, len: usize| {
            let p = ((i as f32 + 0.5) / COARSE as f32 - 0.5).clamp(0.0, (len - 1) as f32);
            let a = p as usize;
            (a, (a + 1).min(len - 1), p - a as f32)
        };
        let columns: Vec<_> = (0..w).map(|x| at(x, self.w)).collect();
        let mut v = Vec::with_capacity(w * h);
        for y in 0..h {
            let (y0, y1, ty) = at(y, self.h);
            let (r0, r1) = (self.row(y0), self.row(y1));
            v.extend(columns.iter().map(|&(x0, x1, tx)| {
                let (a, b) = (r0[x0] + (r0[x1] - r0[x0]) * tx, r1[x0] + (r1[x1] - r1[x0]) * tx);
                a + (b - a) * ty
            }));
        }
        Self { w, h, v }
    }
}

fn mean(p: &[Plane; 4]) -> Plane {
    p[0].map(|i, v| (v + p[1].v[i] + p[2].v[i] + p[3].v[i]) / 4.0)
}

/// Stars among what was removed: 1 there, 0 elsewhere. Second plane: 1 where
/// the star is clear enough to trust its colour.
fn stars(lost: &Plane, variance: &Plane) -> (Plane, Plane) {
    const SIGMA: f32 = 0.8;
    const LIMIT: f32 = 4.5;
    let cut = 1.0 / (4.0 * std::f32::consts::PI * SIGMA * SIGMA);
    let level = lost.blur(SIGMA).map(|i, l| l / (variance.v[i] * cut).sqrt());
    // A single cell found covers a disc of about two cells of radius
    let spread = |f: fn(f32) -> f32| level.map(|_, z| f(z)).blur(1.0).map(|_, v| (v * 9.0).min(1.0));
    (spread(|z| if z > LIMIT { 1.0 } else { 0.0 }), spread(|z| ((z - 6.0) / 6.0).clamp(0.0, 1.0)))
}

/// Thin lines among what was removed (branch, edge, ray): too faint to show
/// on one cell, clear once followed over `2 × REACH + 1` of them. Returns
/// the line itself, smoothed along its length.
fn lines(lost: &Plane, variance: &Plane) -> Plane {
    const SIGMA: f32 = 0.7;
    const REACH: isize = 5;
    const ANGLES: usize = 12;
    // Noise left by the blur, then by the mean along the line (its samples
    // are not independent)
    const LEFT: f32 = 0.162 * 0.225;
    // No single cell may pass for a line
    let src = lost.map(|i, l| l.clamp(-4.0 * variance.v[i].sqrt(), 4.0 * variance.v[i].sqrt())).blur(SIGMA);
    let (w, h) = (src.w, src.h);
    let mut best = src.map(|_, _| 0.0);
    let mut sum = vec![0f32; w];
    for a in 0..ANGLES {
        let (sin, cos) = (a as f32 * std::f32::consts::PI / ANGLES as f32).sin_cos();
        let steps: Vec<(isize, isize)> = (-REACH..=REACH).map(|t| ((t as f32 * cos).round() as isize, (t as f32 * sin).round() as isize)).collect();
        for y in 0..h {
            sum.fill(0.0);
            for &(dx, dy) in &steps {
                let row = src.row((y as isize + dy).clamp(0, h as isize - 1) as usize);
                let (x0, x1) = ((-dx).max(0) as usize, w.saturating_sub(dx.max(0) as usize));
                for x in x0..x1 {
                    sum[x] += row[(x as isize + dx) as usize];
                }
            }
            for (b, s) in best.v[y * w..].iter_mut().zip(&sum) {
                let m = s / steps.len() as f32;
                if m.abs() > b.abs() {
                    *b = m;
                }
            }
        }
    }
    best.map(|i, m| m * ((m.abs() / (variance.v[i] * LEFT).sqrt() - 4.0) / 2.0).clamp(0.0, 1.0))
}

/// `guides`: images compared, whose noise has this `variance`.
fn nlm(src: &[Plane; 4], guides: &[&Plane], variance: &Plane) -> [Plane; 4] {
    let (w, h) = (variance.w, variance.h);
    let side = 2 * PATCH + 1;
    let scale = 1.0 / (side * side * guides.len()) as f32;
    let mut out = src.each_ref().map(|p| p.map(|_, _| 0.0));
    let (mut total, mut best) = (vec![0f32; w * h], vec![0f32; w * h]);
    let mut gaps = vec![0f32; w * (h + 2 * PATCH)];
    let (mut column, mut sums) = (vec![0f32; w], vec![0f32; w + side]);
    let clamp = |y: isize| y.clamp(0, h as isize - 1) as usize;
    let reach = SEARCH as isize;
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            // Columns whose match exists
            let (x0, x1) = ((-dx).max(0) as usize, (w as isize - dx.max(0)).max(0) as usize);
            if (dx, dy) == (0, 0) || x0 >= x1 {
                continue;
            }
            let (from, to) = ((x0 as isize + dx) as usize, (x1 as isize + dx) as usize);
            gaps.fill(0.0);
            for (j, g) in gaps.chunks_mut(w).enumerate() {
                let y = j as isize - PATCH as isize;
                for guide in guides {
                    let (a, b) = (&guide.row(clamp(y))[x0..x1], &guide.row(clamp(y + dy))[from..to]);
                    g[x0..x1].iter_mut().zip(a).zip(b).for_each(|((g, a), b)| *g += (a - b) * (a - b));
                }
            }
            column.fill(0.0);
            for g in gaps.chunks(w).take(side - 1) {
                column.iter_mut().zip(g).for_each(|(c, g)| *c += g);
            }
            for y in 0..h {
                column.iter_mut().zip(&gaps[(y + side - 1) * w..]).for_each(|(c, g)| *c += g);
                let other = y as isize + dy;
                if (0..h as isize).contains(&other) {
                    // Sum along the row, by differences of running sums
                    for x in 0..w + 2 * PATCH {
                        sums[x + 1] = sums[x] + column[x.saturating_sub(PATCH).min(w - 1)];
                    }
                    let noise = variance.row(y);
                    let (t, b) = (&mut total[y * w..][..w], &mut best[y * w..][..w]);
                    let from4 = src.each_ref().map(|p| p.row(other as usize));
                    let [l0, l1, l2, l3] = out.each_mut().map(|p| &mut p.v[y * w..][..w]);
                    for x in x0..x1 {
                        let d = (sums[x + side] - sums[x]) * scale;
                        // Two noisy copies of the same thing differ by twice the variance
                        let e = (d / (2.0 * noise[x]) - 1.0).max(0.0) * 2.5;
                        if e > 12.0 {
                            continue;
                        }
                        let k = (-e).exp();
                        let o = (x as isize + dx) as usize;
                        t[x] += k;
                        b[x] = b[x].max(k);
                        l0[x] += from4[0][o] * k;
                        l1[x] += from4[1][o] * k;
                        l2[x] += from4[2][o] * k;
                        l3[x] += from4[3][o] * k;
                    }
                }
                column.iter_mut().zip(&gaps[y * w..]).for_each(|(c, g)| *c -= g);
            }
        }
    }
    // The pixel itself counts as much as its best match
    for (o, s) in out.iter_mut().zip(src) {
        for (i, (o, own)) in o.v.iter_mut().zip(&s.v).enumerate() {
            let k = best[i].max(1e-3);
            *o = (*o + own * k) / (total[i] + k);
        }
    }
    out
}

/// Denoise `w` × `h` cells. `relative`: variance left by the merge, 1 for a
/// single photo. `noise`: that of a single photo. `neutral`: what a white
/// light gives in each plane, 1 on average. A band of a photo gives the
/// same result as the whole one, [`MARGIN`] away from its ends, if it starts
/// at a multiple of 4.
pub fn denoise(img: &Planes, w: usize, h: usize, relative: &[f32], noise: Noise, neutral: [f32; 4]) -> Planes {
    // Without photon noise, one is assumed, small against the rest
    let gain = noise.slope.max(0.05 * noise.base.sqrt()).max(1e-3);
    let offset = 0.375 + noise.base / (gain * gain);
    let flat: [Plane; 4] = std::array::from_fn(|p| Plane { w, h, v: img[p].iter().map(|v| 2.0 * (v / gain + offset).max(0.0).sqrt()).collect() });
    let relative = Plane { w, h, v: relative.to_vec() };

    // Blotches: means of blocks, compared in colour
    let small = flat.each_ref().map(Plane::shrink);
    let left = relative.shrink().map(|_, r| r / (COARSE * COARSE) as f32);
    let smooth = nlm(&small, &small.each_ref(), &left);
    let fixed: [Plane; 4] = std::array::from_fn(|c| {
        let add = smooth[c].map(|i, v| v - small[c].v[i]).enlarge(w, h);
        flat[c].map(|i, v| v + add.v[i])
    });

    // Grain: compared on the mean of the four colours, less noisy
    let quarter = relative.map(|_, r| r / 4.0);
    let fine = nlm(&fixed, &[&mean(&fixed)], &quarter);

    // Faint lines and stars come back in white: their colour is under the noise
    let (before, after) = (mean(&flat), mean(&fine));
    let lost = before.map(|i, b| b - after.v[i]);
    let (keep, colour) = stars(&lost, &quarter);
    let line = lines(&lost.map(|i, l| l * (1.0 - keep.v[i])), &quarter);
    // In photons; the mean of square roots is below the root of the mean
    let light = |v: f32| v * v / 4.0 - offset;
    let mut out: Planes = std::array::from_fn(|_| Vec::with_capacity(w * h));
    for i in 0..w * h {
        let star = keep.v[i];
        let clean = fine.each_ref().map(|p| light(p.v[i]) + 0.25 * relative.v[i]);
        let level = (clean.iter().sum::<f32>() / 4.0).max(0.5);
        let back = line.v[i] * (1.0 - star) + lost.v[i] * star;
        let more = light(after.v[i] + back) - light(after.v[i]);
        for (c, out) in out.iter_mut().enumerate() {
            // A star adds white light, a branch hides what is behind it
            let v = if more > 0.0 { clean[c] + more * neutral[c] } else { clean[c] * (1.0 + more / level).max(0.0) };
            let own = star * colour.v[i];
            out.push((v + (light(flat[c].v[i]) - v) * own) * gain);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::denoise::XorShift;

    const W: usize = 96;
    const H: usize = 80;
    const NOISE: Noise = Noise { base: 16.0, slope: 1.0 };

    fn planes(f: impl Fn(usize, usize, usize) -> f32) -> Planes {
        std::array::from_fn(|p| (0..W * H).map(|i| f(p, i % W, i / W)).collect())
    }

    fn noisy(clean: &Planes, seed: u64) -> Planes {
        let mut r = XorShift::new(seed);
        std::array::from_fn(|p| clean[p].iter().map(|&v| v + NOISE.variance(v).sqrt() * r.gaussian() as f32).collect())
    }

    fn rms(a: &Planes, b: &Planes, keep: impl Fn(usize, usize) -> bool) -> f64 {
        let e: Vec<f64> = (0..4).flat_map(|p| (0..W * H).map(move |i| (p, i))).filter(|(_, i)| keep(i % W, i / W)).map(|(p, i)| (a[p][i] as f64 - b[p][i] as f64).powi(2)).collect();
        (e.iter().sum::<f64>() / e.len() as f64).sqrt()
    }

    #[test]
    fn box_mean_is_a_mean() {
        let src: Vec<f32> = (0..35).map(|v| (v * v % 17) as f32).collect();
        for r in [0usize, 1, 3, 9] {
            let got = box_mean(&src, 7, 5, r);
            for y in 0..5usize {
                for x in 0..7usize {
                    let (mut s, mut n) = (0.0, 0);
                    for yy in y.saturating_sub(r)..(y + r + 1).min(5) {
                        for xx in x.saturating_sub(r)..(x + r + 1).min(7) {
                            s += src[yy * 7 + xx];
                            n += 1;
                        }
                    }
                    assert!((got[y * 7 + x] - s / n as f32).abs() < 1e-4);
                }
            }
        }
    }

    #[test]
    fn a_ray_and_a_star_survive_and_a_plain_sky_stays_plain() {
        // Thin green ray, one star, sky
        let clean = planes(|p, x, y| {
            let ray = 60.0 * (-((x as f32 - 40.0) / 1.5).powi(2)).exp() * if p == 1 || p == 2 { 1.0 } else { 0.2 };
            let star = if (x, y) == (75, 40) { 150.0 } else { 0.0 };
            20.0 + ray + star
        });
        let img = noisy(&clean, 3);
        let out = denoise(&img, W, H, &vec![1.0; W * H], NOISE, [1.0; 4]);
        let sky = |x: usize, y: usize| !(32..48).contains(&x) && !((70..80).contains(&x) && (35..45).contains(&y));
        let ray = |x: usize, _: usize| (36..45).contains(&x);
        assert!(rms(&out, &clean, sky) < rms(&img, &clean, sky) / 5.0, "{} {}", rms(&out, &clean, sky), rms(&img, &clean, sky));
        assert!(rms(&out, &clean, ray) < rms(&img, &clean, ray) / 2.0, "{} {}", rms(&out, &clean, ray), rms(&img, &clean, ray));
        // Height of the ray and of the star, against the original
        let mean = |x: usize| (0..H).map(|y| out[1][y * W + x]).sum::<f32>() / H as f32;
        assert!((mean(40) - 80.0).abs() < 4.0, "{}", mean(40));
        assert!((out[1][40 * W + 75] - 170.0).abs() < 45.0, "{}", out[1][40 * W + 75]);
    }

    #[test]
    fn noise_alone_draws_no_star() {
        let clean = planes(|_, _, _| 20.0);
        let (mut spots, runs) = (0, 10);
        for seed in 0..runs {
            let out = denoise(&noisy(&clean, seed + 1), W, H, &vec![1.0; W * H], NOISE, [1.0; 4]);
            // A star touches all the colours of a cell
            spots += (0..W * H).filter(|&i| out.iter().all(|p| p[i] - 20.0 > 6.0)).count();
        }
        assert!(spots <= 2, "{} false stars over {} cells", spots, runs as usize * W * H);
    }

    #[test]
    fn a_band_gives_the_same_result_as_the_whole_image() {
        const ROWS: usize = 200;
        let mut r = XorShift::new(5);
        let img: Planes = std::array::from_fn(|_| (0..W * ROWS).map(|i| (i % W * (i / W) % 50) as f32 + 4.0 * r.gaussian() as f32).collect());
        let whole = denoise(&img, W, ROWS, &vec![1.0; W * ROWS], NOISE, [1.0; 4]);
        let (from, to) = (24, 176);
        let part: Planes = std::array::from_fn(|p| img[p][from * W..to * W].to_vec());
        let band = denoise(&part, W, to - from, &vec![1.0; W * (to - from)], NOISE, [1.0; 4]);
        for p in 0..4 {
            for i in (from + MARGIN) * W..(to - MARGIN) * W {
                assert!((whole[p][i] - band[p][i - from * W]).abs() < 1e-2);
            }
        }
    }
}
