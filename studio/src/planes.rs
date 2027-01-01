//! Half-size planes of a Bayer image and the filters that run on them.

/// One grey image.
#[derive(Clone)]
pub struct Plane {
    pub w: usize,
    pub h: usize,
    pub v: Vec<f32>,
}

impl Plane {
    pub fn new(w: usize, h: usize, value: f32) -> Self {
        Self { w, h, v: vec![value; w * h] }
    }
    pub fn row(&self, y: usize) -> &[f32] {
        &self.v[y * self.w..(y + 1) * self.w]
    }

    /// Fill a new plane, rows shared between the processors.
    pub fn from_rows(w: usize, h: usize, f: impl Fn(usize, &mut [f32]) + Sync) -> Self {
        let mut p = Self::new(w, h, 0.0);
        rows(&mut p.v, w, f);
        p
    }

    /// Gaussian blur, edges repeated.
    pub fn blur(&self, sigma: f32) -> Self {
        let r = (sigma * 3.0).ceil() as isize;
        let mut k: Vec<f32> = (-r..=r).map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp()).collect();
        let sum: f32 = k.iter().sum();
        k.iter_mut().for_each(|v| *v /= sum);
        let (w, h) = (self.w, self.h);
        let across = Self::from_rows(w, h, |y, out| {
            let src = self.row(y);
            let mut wide = Vec::with_capacity(w + 2 * r as usize);
            wide.extend((-r..w as isize + r).map(|x| src[x.clamp(0, w as isize - 1) as usize]));
            for (o, near) in out.iter_mut().zip(wide.windows(k.len())) {
                *o = near.iter().zip(&k).map(|(a, b)| a * b).sum();
            }
        });
        Self::from_rows(w, h, |y, out| {
            for (i, &c) in k.iter().enumerate() {
                let src = across.row((y as isize + i as isize - r).clamp(0, h as isize - 1) as usize);
                out.iter_mut().zip(src).for_each(|(o, s)| *o += c * s);
            }
        })
    }

    /// Smallest value around each pixel, `r` pixels on each side.
    pub fn erode(&self, r: usize) -> Self {
        let (w, h) = (self.w, self.h);
        let across = Self::from_rows(w, h, |y, out| {
            let src = self.row(y);
            for (x, o) in out.iter_mut().enumerate() {
                *o = src[x.saturating_sub(r)..(x + r + 1).min(w)].iter().copied().fold(f32::MAX, f32::min);
            }
        });
        Self::from_rows(w, h, |y, out| {
            out.fill(f32::MAX);
            for y in y.saturating_sub(r)..(y + r + 1).min(h) {
                out.iter_mut().zip(across.row(y)).for_each(|(o, v)| *o = o.min(*v));
            }
        })
    }

    /// Mean of blocks of `n` × `n` (smaller at the right and bottom edges).
    pub fn shrink(&self, n: usize) -> Self {
        Self::from_rows(self.w.div_ceil(n), self.h.div_ceil(n), |y, out| {
            let ys = y * n..((y + 1) * n).min(self.h);
            for (x, o) in out.iter_mut().enumerate() {
                let xs = x * n..((x + 1) * n).min(self.w);
                let sum: f32 = ys.clone().map(|y| self.row(y)[xs.clone()].iter().sum::<f32>()).sum();
                *o = sum / (xs.len() * ys.len()) as f32;
            }
        })
    }

    /// Value between the centres of the blocks of `shrink(n)`.
    pub fn enlarged_row(&self, n: usize, y: usize, out: &mut [f32]) {
        let at = |i: usize, len: usize| {
            let p = ((i as f32 + 0.5) / n as f32 - 0.5).clamp(0.0, (len - 1) as f32);
            let a = p as usize;
            (a, (a + 1).min(len - 1), p - a as f32)
        };
        let (y0, y1, ty) = at(y, self.h);
        let (r0, r1) = (self.row(y0), self.row(y1));
        for (x, o) in out.iter_mut().enumerate() {
            let (x0, x1, tx) = at(x, self.w);
            let (a, b) = (r0[x0] + (r0[x1] - r0[x0]) * tx, r1[x0] + (r1[x1] - r1[x0]) * tx);
            *o = a + (b - a) * ty;
        }
    }
}

/// Run `f(y, row)` on all the rows, shared between the processors.
pub fn rows<T: Send>(v: &mut [T], w: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let per = (v.len() / w.max(1)).div_ceil(threads()).max(1);
    std::thread::scope(|s| {
        for (i, part) in v.chunks_mut(per * w.max(1)).enumerate() {
            let f = &f;
            s.spawn(move || part.chunks_mut(w).enumerate().for_each(|(j, row)| f(i * per + j, row)));
        }
    });
}

pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// Middle value (reorders the slice).
pub fn median(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let m = v.len() / 2;
    *v.select_nth_unstable_by(m, f32::total_cmp).1
}
