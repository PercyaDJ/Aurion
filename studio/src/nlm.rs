//! Noise reduction by non-local means (Buades, Coll and Morel, 2005): each
//! pixel becomes the mean of the pixels around it whose neighbourhoods look
//! alike. A faint star is too small to weigh in such a comparison: what the
//! noise reduction took away is searched for points, which are put back.
//!
//! It runs on values whose noise is the same everywhere (generalised Anscombe
//! transform), on two sizes: first the large blotches, then the grain.

use crate::clean::{mean, Noise};
use crate::merge::Merged;
use crate::planes::{rows, Plane};

/// Half width of the patches compared and of the area searched.
const PATCH: usize = 2;
const SEARCH: isize = 7;
const COARSE: usize = 4;

/// `strength`: 0 keeps the grain, 1 removes all it can.
pub fn denoise(m: &Merged, n: Noise, strength: f32) -> [Plane; 4] {
    let (w, h) = (m.count.w, m.count.h);
    let offset = 0.375 + n.read / (n.gain * n.gain);
    let flat = m.planes.each_ref().map(|p| {
        Plane::from_rows(w, h, |y, out| {
            out.iter_mut().zip(p.row(y)).for_each(|(o, v)| *o = 2.0 * (v / n.gain + offset).max(0.0).sqrt());
        })
    });

    // Blotches: means of 4 × 4 pixels, compared in colour
    let small = flat.each_ref().map(|p| p.shrink(COARSE));
    let blocks = (COARSE * COARSE) as f32;
    let sigma2 = Plane::from_rows(small[0].w, small[0].h, |y, out| {
        let c = m.count.row((y * COARSE).min(h - 1));
        out.iter_mut().enumerate().for_each(|(x, o)| *o = 1.0 / (blocks * c[(x * COARSE).min(w - 1)]));
    });
    let smooth = nlm(&small, &small.each_ref(), &sigma2);
    let mut fixed = flat.clone();
    for (c, p) in fixed.iter_mut().enumerate() {
        let gap = Plane::from_rows(small[c].w, small[c].h, |y, out| {
            out.iter_mut().zip(smooth[c].row(y)).zip(small[c].row(y)).for_each(|((o, a), b)| *o = a - b);
        });
        rows(&mut p.v, w, |y, out| {
            let mut add = vec![0f32; w];
            gap.enlarged_row(COARSE, y, &mut add);
            out.iter_mut().zip(&add).for_each(|(v, a)| *v += a);
        });
    }

    // Grain: compared on the mean of the four colours, less noisy
    let grey = mean(&fixed);
    let sigma2 = Plane::from_rows(w, h, |y, out| out.iter_mut().zip(m.count.row(y)).for_each(|(o, c)| *o = 0.25 / c));
    let fine = nlm(&fixed, &[&grey], &sigma2);

    // The faintest stars come back in white: their colour is under the noise
    let (before, after) = (mean(&flat), mean(&fine));
    let (keep, colour) = points(&before, &after, &sigma2);

    let k = strength.clamp(0.0, 1.0);
    [0, 1, 2, 3].map(|c| {
        Plane::from_rows(w, h, |y, out| {
            let (f, o, star) = (fine[c].row(y), flat[c].row(y), keep.row(y));
            let (b, a, own) = (before.row(y), after.row(y), colour.row(y));
            for x in 0..w {
                let white = b[x] - a[x];
                let clean = f[x] + (white + (o[x] - f[x] - white) * own[x]) * star[x];
                let v = (o[x] + (clean - o[x]) * k).max(0.0) / 2.0;
                // Averaging square roots lowers the mean by a quarter of a photon
                out[x] = (v * v - offset + 0.25 * k * (1.0 - star[x])) * n.gain;
            }
        })
    })
}

/// 1 on the stars removed by the noise reduction, 0 elsewhere: points brighter
/// than the noise can make them, in the difference between the two images.
/// Second plane: 1 where the star is bright enough to trust its colour.
fn points(before: &Plane, after: &Plane, sigma2: &Plane) -> (Plane, Plane) {
    const SIGMA: f32 = 0.8;
    const LIMIT: f32 = 4.5;
    let lost = Plane::from_rows(before.w, before.h, |y, out| {
        out.iter_mut().zip(before.row(y)).zip(after.row(y)).for_each(|((o, b), a)| *o = b - a);
    })
    .blur(SIGMA);
    let cut = 1.0 / (4.0 * std::f32::consts::PI * SIGMA * SIGMA);
    // `level`: from the excess, in standard deviations of the noise, to 0..1.
    // A single pixel found covers a disc of about two pixels of radius
    let map = |level: fn(f32) -> f32| {
        let mut m = Plane::from_rows(lost.w, lost.h, |y, out| {
            let (l, s) = (lost.row(y), sigma2.row(y));
            out.iter_mut().enumerate().for_each(|(x, o)| *o = level(l[x] / (s[x] * cut).sqrt()));
        })
        .blur(1.2);
        rows(&mut m.v, before.w, |_, out| out.iter_mut().for_each(|v| *v = (*v * 12.0).min(1.0)));
        m
    };
    (map(|z| if z > LIMIT { 1.0 } else { 0.0 }), map(|z| ((z - 6.0) / 6.0).clamp(0.0, 1.0)))
}

/// `guides`: images compared, whose noise has the variance `sigma2`.
fn nlm(src: &[Plane; 4], guides: &[&Plane], sigma2: &Plane) -> [Plane; 4] {
    let (w, h) = (sigma2.w, sigma2.h);
    // One row of results: the four colours side by side
    let mut out = vec![0f32; w * h * 4];
    let bands = crate::planes::threads().max(1);
    let per = h.div_ceil(bands).max(1);
    std::thread::scope(|s| {
        for (i, part) in out.chunks_mut(per * w * 4).enumerate() {
            s.spawn(move || band(src, guides, sigma2, i * per, part));
        }
    });
    [0, 1, 2, 3].map(|c| Plane::from_rows(w, h, |y, row| row.copy_from_slice(&out[(y * 4 + c) * w..][..w])))
}

fn band(src: &[Plane; 4], guides: &[&Plane], sigma2: &Plane, y0: usize, out: &mut [f32]) {
    let w = sigma2.w;
    let h = sigma2.h as isize;
    let count = out.len() / (w * 4);
    let mut total = vec![0f32; w * count];
    let mut best = vec![0f32; w * count];
    let p = PATCH as isize;
    let side = 2 * PATCH + 1;
    let scale = 1.0 / (side * side * guides.len()) as f32;
    let clamp_row = |y: isize| y.clamp(0, h - 1) as usize;
    let mut gaps = vec![0f32; w * (count + 2 * PATCH)];
    let (mut column, mut sums) = (vec![0f32; w], vec![0f32; w + 2 * PATCH + 1]);
    for dy in -SEARCH..=SEARCH {
        for dx in -SEARCH..=SEARCH {
            if dx == 0 && dy == 0 {
                continue;
            }
            // Columns whose match exists
            let x0 = (-dx).max(0) as usize;
            let x1 = (w as isize - dx.max(0)) as usize;
            if x0 >= x1 {
                continue;
            }
            let shift = |x: usize| (x as isize + dx) as usize;
            gaps.fill(0.0);
            for (j, g) in gaps.chunks_mut(w).enumerate() {
                let y = y0 as isize + j as isize - p;
                for guide in guides {
                    let (a, b) = (&guide.row(clamp_row(y))[x0..x1], &guide.row(clamp_row(y + dy))[shift(x0)..shift(x1 - 1) + 1]);
                    g[x0..x1].iter_mut().zip(a).zip(b).for_each(|((g, a), b)| *g += (a - b) * (a - b));
                }
            }
            column.fill(0.0);
            for g in gaps.chunks(w).take(side - 1) {
                column.iter_mut().zip(g).for_each(|(c, g)| *c += g);
            }
            for j in 0..count {
                let y = y0 as isize + j as isize;
                let add = &gaps[(j + side - 1) * w..][..w];
                column.iter_mut().zip(add).for_each(|(c, g)| *c += g);
                if (0..h).contains(&(y + dy)) {
                    // Sum along the row, by differences of running sums
                    sums[0] = 0.0;
                    for x in 0..w + 2 * PATCH {
                        sums[x + 1] = sums[x] + column[x.saturating_sub(PATCH).min(w - 1)];
                    }
                    let noise = sigma2.row(y as usize);
                    let other = (y + dy) as usize;
                    let (t, b) = (&mut total[j * w..][..w], &mut best[j * w..][..w]);
                    let rows4 = [0, 1, 2, 3].map(|c| src[c].row(other));
                    let line = &mut out[j * 4 * w..][..4 * w];
                    let (l0, rest) = line.split_at_mut(w);
                    let (l1, rest) = rest.split_at_mut(w);
                    let (l2, l3) = rest.split_at_mut(w);
                    for x in x0..x1 {
                        let d = (sums[x + side] - sums[x]) * scale;
                        // Two noisy copies of the same thing differ by 2 sigma²
                        let e = (d / (2.0 * noise[x]) - 1.0).max(0.0) * 2.5;
                        if e > 12.0 {
                            continue;
                        }
                        let k = (-e).exp();
                        let o = shift(x);
                        t[x] += k;
                        b[x] = b[x].max(k);
                        l0[x] += rows4[0][o] * k;
                        l1[x] += rows4[1][o] * k;
                        l2[x] += rows4[2][o] * k;
                        l3[x] += rows4[3][o] * k;
                    }
                }
                let remove = &gaps[j * w..][..w];
                column.iter_mut().zip(remove).for_each(|(c, g)| *c -= g);
            }
        }
    }
    // The pixel itself counts as much as its best match
    for j in 0..count {
        for c in 0..4 {
            let own = src[c].row(y0 + j);
            for x in 0..w {
                let k = best[j * w + x].max(1e-3);
                let o = &mut out[(j * 4 + c) * w + x];
                *o = (*o + own[x] * k) / (total[j * w + x] + k);
            }
        }
    }
}
