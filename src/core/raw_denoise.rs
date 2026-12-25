//! Noise left in a RAW after the merge of its neighbours (`core::raw_merge`):
//! where an aurora moves nothing can be merged, and only the neighbouring
//! pixels can help. Meant for a computer, the day after.
//!
//! No learned model: nothing here knows what an aurora looks like, so nothing
//! can be drawn that the photo does not hold.
//! 1. Sliding blocks of 8 × 8 Bayer cells and their four colours go through a
//!    cosine transform. Noise spreads evenly over all the coefficients, a ray
//!    or an edge gathers in a few: those within the known noise are removed
//!    (first pass), then every one is weighted by its signal to noise ratio
//!    (second pass, Wiener).
//! 2. What was removed is checked ([`give_back`]): wherever it does not look
//!    like noise alone (star, thin edge), it is given back.

/// Side of a block (Bayer cells). One block starts at every cell.
const N: usize = 8;
/// First pass: coefficients kept above this many standard deviations.
const KEEP_ABOVE: f32 = 2.7;
/// Removed content, in standard deviations: noise below, given back above.
const NOISE_BELOW: f32 = 3.5;
const DETAIL_ABOVE: f32 = 5.0;
/// Rows of cells a result depends on, each side (two passes, the check).
pub const MARGIN: usize = 20;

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

type Block = [[f32; N]; N];

/// Orthonormal cosine bases: `[frequency][position]`.
fn basis<const M: usize>() -> [[f32; M]; M] {
    std::array::from_fn(|k| {
        let a = if k == 0 { (1.0 / M as f64).sqrt() } else { (2.0 / M as f64).sqrt() };
        std::array::from_fn(|x| (a * (std::f64::consts::PI * (x as f64 + 0.5) * k as f64 / M as f64).cos()) as f32)
    })
}

fn transpose<const M: usize>(m: &[[f32; M]; M]) -> [[f32; M]; M] {
    std::array::from_fn(|i| std::array::from_fn(|j| m[j][i]))
}

/// `a × b` for 8 × 8 matrices.
#[inline]
fn mul(a: &Block, b: &Block) -> Block {
    let mut out = [[0f32; N]; N];
    for (o, ra) in out.iter_mut().zip(a) {
        for (&k, rb) in ra.iter().zip(b) {
            for (v, &x) in o.iter_mut().zip(rb) {
                *v += k * x;
            }
        }
    }
    out
}

struct Dct {
    c: Block,
    ct: Block,
    colour: [[f32; 4]; 4],
}

impl Dct {
    fn new() -> Self {
        let c = basis::<N>();
        Self { c, ct: transpose(&c), colour: basis::<4>() }
    }

    fn colours(m: impl Fn(usize, usize) -> f32, b: &[Block; 4]) -> [Block; 4] {
        std::array::from_fn(|k| {
            let mut out = [[0f32; N]; N];
            for (p, plane) in b.iter().enumerate() {
                let f = m(k, p);
                for (o, i) in out.as_flattened_mut().iter_mut().zip(plane.as_flattened()) {
                    *o += f * i;
                }
            }
            out
        })
    }

    fn forward(&self, b: &[Block; 4]) -> [Block; 4] {
        let s = std::array::from_fn(|p| mul(&mul(&self.c, &b[p]), &self.ct));
        Self::colours(|k, p| self.colour[k][p], &s)
    }

    fn inverse(&self, b: &[Block; 4]) -> [Block; 4] {
        let s = Self::colours(|k, p| self.colour[p][k], b);
        std::array::from_fn(|p| mul(&mul(&self.ct, &s[p]), &self.c))
    }
}

/// One pass. `pilot`: result of the first pass (then: Wiener weights).
fn pass(d: &Dct, img: &Planes, pilot: Option<&Planes>, w: usize, h: usize, relative: &[f32], noise: Noise) -> Planes {
    let mut out: Planes = std::array::from_fn(|_| vec![0f32; w * h]);
    let mut total = vec![0f32; w * h];
    let block = |p: &Planes, y0: usize, x0: usize| -> [Block; 4] {
        std::array::from_fn(|c| {
            std::array::from_fn(|y| {
                let at = (y0 + y) * w + x0;
                std::array::from_fn(|x| p[c][at + x])
            })
        })
    };
    for y0 in 0..=h - N {
        for x0 in 0..=w - N {
            let b = block(img, y0, x0);
            let guide = pilot.map(|p| block(p, y0, x0));
            // Noise of the block: how much was merged there, and its light
            let rel = (0..N).map(|y| relative[(y0 + y) * w + x0..][..N].iter().sum::<f32>()).sum::<f32>() / (N * N) as f32;
            let light = guide.as_ref().unwrap_or(&b).iter().map(|c| noise.variance(c.as_flattened().iter().sum::<f32>() / (N * N) as f32)).sum::<f32>() / 4.0;
            let var = (rel * light).max(1e-6);
            let mut f = d.forward(&b);
            let mut squares = 1.0;
            let first = f[0][0][0];
            match guide.map(|g| d.forward(&g)) {
                None => {
                    let limit = KEEP_ABOVE * KEEP_ABOVE * var;
                    for v in f.as_flattened_mut().as_flattened_mut() {
                        if *v * *v > limit {
                            squares += 1.0;
                        } else {
                            *v = 0.0;
                        }
                    }
                }
                Some(g) => {
                    for (v, s) in f.as_flattened_mut().as_flattened_mut().iter_mut().zip(g.as_flattened().as_flattened()) {
                        let k = s * s / (s * s + var);
                        *v *= k;
                        squares += k * k;
                    }
                }
            }
            f[0][0][0] = first;
            let r = d.inverse(&f);
            // The cleaner the block, the more it counts
            let weight = 1.0 / (var * squares);
            for y in 0..N {
                let at = (y0 + y) * w + x0;
                for (o, plane) in out.iter_mut().zip(&r) {
                    for (o, v) in o[at..at + N].iter_mut().zip(&plane[y]) {
                        *o += weight * v;
                    }
                }
                for t in &mut total[at..at + N] {
                    *t += weight;
                }
            }
        }
    }
    for plane in &mut out {
        for (v, t) in plane.iter_mut().zip(&total) {
            *v /= t;
        }
    }
    out
}

/// Give back what was removed where it is not noise: mean over 1, 3 × 3 and
/// 5 × 5 cells, the four colours together.
fn give_back(img: &Planes, clean: &mut Planes, w: usize, h: usize, relative: &[f32], noise: Noise) {
    let removed: Planes = std::array::from_fn(|p| img[p].iter().zip(&clean[p]).map(|(a, b)| a - b).collect());
    let mut worst = vec![0f32; w * h];
    let light: Planes = std::array::from_fn(|p| box_mean(&clean[p], w, h, 1));
    for radius in 0..3usize {
        let n = ((2 * radius + 1) * (2 * radius + 1)) as f32;
        let mut chi = vec![0f32; w * h];
        for p in 0..4 {
            let mean = if radius == 0 { removed[p].clone() } else { box_mean(&removed[p], w, h, radius) };
            for i in 0..w * h {
                chi[i] += mean[i] * mean[i] * n / (relative[i] * noise.variance(light[p][i]));
            }
        }
        for (m, c) in worst.iter_mut().zip(&chi) {
            *m = m.max(*c);
        }
    }
    let share: Vec<f32> = worst.iter().map(|c| ((c.sqrt() - NOISE_BELOW) / (DETAIL_ABOVE - NOISE_BELOW)).clamp(0.0, 1.0)).collect();
    for y in 0..h {
        for x in 0..w {
            let mut k = 0f32;
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for &s in &share[yy * w + x.saturating_sub(1)..yy * w + (x + 2).min(w)] {
                    k = k.max(s);
                }
            }
            if k > 0.0 {
                for p in 0..4 {
                    clean[p][y * w + x] += k * removed[p][y * w + x];
                }
            }
        }
    }
}

/// Denoise `w` × `h` cells. `relative`: variance left by the merge, 1 for a
/// single photo. `noise`: that of a single photo.
pub fn denoise(img: &Planes, w: usize, h: usize, relative: &[f32], noise: Noise) -> Planes {
    if w < N || h < N {
        return img.clone();
    }
    let d = Dct::new();
    let first = pass(&d, img, None, w, h, relative, noise);
    let mut clean = pass(&d, img, Some(&first), w, h, relative, noise);
    give_back(img, &mut clean, w, h, relative, noise);
    clean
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
        let out = denoise(&img, W, H, &vec![1.0; W * H], NOISE);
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
            let out = denoise(&noisy(&clean, seed + 1), W, H, &vec![1.0; W * H], NOISE);
            // A star touches all the colours of a cell
            spots += (0..W * H).filter(|&i| out.iter().all(|p| p[i] - 20.0 > 6.0)).count();
        }
        assert!(spots <= 2, "{} false stars over {} cells", spots, runs as usize * W * H);
    }

    #[test]
    fn a_band_gives_the_same_result_as_the_whole_image() {
        let img = noisy(&planes(|_, x, y| (x * y % 50) as f32), 5);
        let whole = denoise(&img, W, H, &vec![1.0; W * H], NOISE);
        let (from, to) = (24, 72); // rows 44..52 are far enough from both ends
        let part: Planes = std::array::from_fn(|p| img[p][from * W..to * W].to_vec());
        let band = denoise(&part, W, to - from, &vec![1.0; W * (to - from)], NOISE);
        for p in 0..4 {
            for i in 44 * W..52 * W {
                assert!((whole[p][i] - band[p][i - from * W]).abs() < 1e-2);
            }
        }
    }
}
