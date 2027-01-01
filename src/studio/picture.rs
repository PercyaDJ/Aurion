//! The same photo before and after, as two JPEG of the same brightness.

use std::path::Path;

use crate::core::dng::{as_shot_neutral, color_matrix, DngReader};

const SRGB_TO_XYZ: [[f64; 3]; 3] =
    [[0.4124564, 0.3575761, 0.1804375], [0.2126729, 0.7151522, 0.072175], [0.0193339, 0.119192, 0.9503041]];

/// Half-size colours of the camera, white-balanced, white at 1.
struct Half {
    w: usize,
    h: usize,
    rgb: Vec<[f32; 3]>,
}

fn load(path: &Path) -> Result<Half, String> {
    let say = |e: crate::core::dng::DngError| e.to_string();
    let mut r = DngReader::open(path).map_err(say)?;
    let info = r.info().clone();
    info.bayer_pattern().ok_or("capteur sans matrice de Bayer 2 × 2")?;
    let (w, h) = (info.width as usize / 2, info.height as usize / 2);
    let black = info.black_level_mean() as f32;
    let white = (info.white_level.unwrap_or(65535) as f32 - black).max(1.0);
    let wb = as_shot_neutral(path).unwrap_or([1.0; 3]).map(|n| (1.0 / n) as f32 / white);
    let mut px = vec![0u16; info.width as usize * h * 2];
    r.read_rows(0, h as u32 * 2, &mut px).map_err(say)?;
    let rgb = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w * 2, i / w * 2);
            let mut c = [0f32; 3];
            for (k, &f) in info.cfa_pattern.iter().enumerate() {
                let v = px[(y + k / 2) * info.width as usize + x + k % 2] as f32 - black;
                c[f as usize % 3] += v * if f == 1 { 0.5 } else { 1.0 };
            }
            [c[0] * wb[0], c[1] * wb[1], c[2] * wb[2]]
        })
        .collect();
    Ok(Half { w, h, rgb })
}

/// JPEG of `path`, as bright as `like` would be on its own.
pub fn jpeg(path: &Path, like: &Path) -> Result<Vec<u8>, String> {
    let photo = load(path)?;
    let level = |h: &Half| {
        let mut v: Vec<f32> = h.rgb.iter().step_by(37).map(|c| c[1]).collect();
        v.sort_unstable_by(f32::total_cmp);
        // The brightest 1 % of the green reaches 85 % of the white
        0.85 / v.get(v.len() * 99 / 100).copied().unwrap_or(1.0).max(1e-4)
    };
    let k = if like == path { level(&photo) } else { level(&load(like)?) };
    let m = to_srgb(color_matrix(path));
    let mut out = Vec::with_capacity(photo.rgb.len() * 3);
    for c in &photo.rgb {
        let c = c.map(|v| (v * k).min(1.5));
        for m in &m {
            let v = (m[0] * c[0] + m[1] * c[1] + m[2] * c[2]).clamp(0.0, 1.0);
            let v = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
            out.push((v * 255.0 + 0.5) as u8);
        }
    }
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 90)
        .encode(&out, photo.w as u32, photo.h as u32, image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(jpg)
}

/// White-balanced camera colours to sRGB. Each row sums to 1: a grey stays grey.
fn to_srgb(matrix: Option<[f64; 9]>) -> [[f32; 3]; 3] {
    const SAME: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let Some(cm) = matrix else { return SAME };
    let mut a = [[0.0; 3]; 3];
    for (i, row) in a.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| cm[i * 3 + k] * SRGB_TO_XYZ[k][j]).sum();
        }
        let sum: f64 = row.iter().sum();
        if sum.abs() < 1e-6 {
            return SAME;
        }
        row.iter_mut().for_each(|v| *v /= sum);
    }
    let minor = |r: usize, c: usize| {
        let (r1, r2, c1, c2) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
        a[r1][c1] * a[r2][c2] - a[r1][c2] * a[r2][c1]
    };
    let det: f64 = (0..3).map(|c| a[0][c] * minor(0, c)).sum();
    if det.abs() < 1e-6 {
        return SAME;
    }
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| (minor(j, i) / det) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_pictures_have_the_same_brightness() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a.dng"), t.path().join("b.dng"));
        crate::studio::nights::tests::write_raw(&a, 1);
        crate::studio::nights::tests::write_raw(&b, 2);
        crate::core::dng::finer_levels(&b).unwrap(); // levels only: 16 times darker
        let mean = |j: &[u8]| image::load_from_memory(j).unwrap().to_luma8().pixels().map(|p| p.0[0] as f64).sum::<f64>() / (32.0 * 24.0);
        let own = mean(&jpeg(&a, &a).unwrap());
        assert!(own > 100.0, "{own}");
        assert_eq!(image::load_from_memory(&jpeg(&a, &a).unwrap()).unwrap().width(), 32);
        assert!((mean(&jpeg(&a, &a).unwrap()) - own).abs() < 1.0 && mean(&jpeg(&b, &a).unwrap()) < 10.0);
        assert!(jpeg(&t.path().join("no.dng"), &a).is_err());
    }

    #[test]
    fn a_grey_stays_grey() {
        for m in to_srgb(Some([0.9, -0.3, -0.1, -0.4, 1.2, 0.2, -0.1, 0.2, 0.6])) {
            assert!((m.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        }
    }
}
