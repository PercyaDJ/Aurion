//! Merge of a photo with its neighbours, only where they show the same thing:
//! the landscape, the calm sky. An aurora that moved is left as the photo
//! froze it, never averaged into a ghost.

use crate::clean::Photo;
use crate::planes::{rows, Plane};

/// Sizes (Gaussian, in pixels of a plane) at which two photos are compared:
/// small for stars and branches, large for the faint veils of an aurora.
const SCALES: [f32; 4] = [0.8, 1.5, 4.0, 10.0];

pub struct Merged {
    pub planes: [Plane; 4],
    /// How many photos each pixel is worth, for the noise (1 = alone).
    pub count: Plane,
}

pub fn merge(photo: &Photo, others: &[&Photo]) -> Merged {
    let (w, h) = (photo.grey.w, photo.grey.h);
    let mut sums = photo.planes.clone();
    let mut total = Plane::new(w, h, 1.0);
    let mut squares = total.clone();
    let level = photo.grey.blur(6.0);
    for o in others {
        if o.grey.w != w || o.grey.h != h || o.light <= 0.0 {
            continue;
        }
        let k = (photo.light / o.light) as f32;
        // Too different an exposure: nothing to gain, colours at risk
        if !(0.25..=4.0).contains(&k) {
            continue;
        }
        let weight = agreement(photo, o, k, &level);
        for (sum, p) in sums.iter_mut().zip(&o.planes) {
            rows(&mut sum.v, w, |y, out| {
                let (v, c) = (p.row(y), weight.row(y));
                (0..w).for_each(|x| out[x] += v[x] * k * c[x]);
            });
        }
        rows(&mut total.v, w, |y, out| out.iter_mut().zip(weight.row(y)).for_each(|(t, c)| *t += c));
        // Variance brought by this photo, against that of the reference
        let rel = k * o.noise.gain / photo.noise.gain;
        rows(&mut squares.v, w, |y, out| out.iter_mut().zip(weight.row(y)).for_each(|(t, c)| *t += c * c * rel));
    }
    for p in &mut sums {
        rows(&mut p.v, w, |y, out| out.iter_mut().zip(total.row(y)).for_each(|(v, t)| *v /= t));
    }
    let count = Plane::from_rows(w, h, |y, out| {
        let (t, s) = (total.row(y), squares.row(y));
        (0..w).for_each(|x| out[x] = (t[x] * t[x] / s[x]).max(1.0));
    });
    Merged { planes: sums, count }
}

/// 1 where the two photos differ by no more than their noise, 0 where
/// something changed.
fn agreement(a: &Photo, b: &Photo, k: f32, level: &Plane) -> Plane {
    let (w, h) = (a.grey.w, a.grey.h);
    let diff = Plane::from_rows(w, h, |y, out| {
        let (ra, rb) = (a.grey.row(y), b.grey.row(y));
        (0..w).for_each(|x| out[x] = rb[x] * k - ra[x]);
    });
    let mut weight = Plane::new(w, h, 1.0);
    let gain = a.noise.gain + k * b.noise.gain;
    let read = a.noise.read + k * k * b.noise.read;
    for s in SCALES {
        let d = diff.blur(s);
        // Noise left by the mean of 4 samples and by the blur, plus 1 % for
        // the precision of the exposures written in the files
        let cut = 1.0 / (4.0 * 4.0 * std::f32::consts::PI * s * s);
        rows(&mut weight.v, w, |y, out| {
            let (d, l) = (d.row(y), level.row(y));
            for x in 0..w {
                let l = l[x].max(0.0);
                let var = (gain * l + read) * cut + (0.01 * l + 0.1).powi(2);
                out[x] = out[x].min((-(d[x] * d[x] / var - 2.0).max(0.0) / 3.0).exp());
            }
        });
    }
    // Widened before being softened: the blur alone would fill the hole left
    // by a star, which moves from one photo to the next
    weight.erode(2).blur(1.0)
}
