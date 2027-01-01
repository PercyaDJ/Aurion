//! Small JPEG to look through the night before opening the RAW.

use crate::dng::Dng;
use crate::planes::{rows, Plane};

const SRGB_TO_XYZ: [[f64; 3]; 3] =
    [[0.4124564, 0.3575761, 0.1804375], [0.2126729, 0.7151522, 0.072175], [0.0193339, 0.119192, 0.9503041]];

/// Half-size photo, brightened so that the sky shows. `planes`: black removed.
pub fn jpeg(dng: &Dng, planes: &[Plane; 4]) -> Result<Vec<u8>, String> {
    let (w, h) = (planes[0].w, planes[0].h);
    let m = to_srgb(dng);
    let green: Vec<f32> = {
        let g = dng.cfa.iter().position(|&c| c == 1).unwrap_or(1);
        let mut v: Vec<f32> = planes[g].v.iter().step_by(37).copied().collect();
        v.sort_unstable_by(f32::total_cmp);
        v
    };
    // The brightest 1 % of the green reaches 85 % of the white
    let top = green.get(green.len() * 99 / 100).copied().unwrap_or(1.0).max(1.0);
    let k = 0.85 / top;
    let wb = dng.neutral.map(|n| (1.0 / n) as f32);
    let mut out = vec![0u8; w * h * 3];
    rows(&mut out, w * 3, |y, line| {
        let r = [0, 1, 2, 3].map(|c| planes[c].row(y));
        for (x, px) in line.chunks_mut(3).enumerate() {
            let mut c = [0f32; 3];
            for (i, &f) in dng.cfa.iter().enumerate() {
                c[f as usize] += r[i][x] * if f == 1 { 0.5 } else { 1.0 };
            }
            let c = [0, 1, 2].map(|i| (c[i] * wb[i] * k).min(1.5));
            for (o, m) in px.iter_mut().zip(&m) {
                let v = (m[0] * c[0] + m[1] * c[1] + m[2] * c[2]).clamp(0.0, 1.0);
                let v = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
                *o = (v * 255.0 + 0.5) as u8;
            }
        }
    });
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 92)
        .encode(&out, w as u32, h as u32, image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(jpg)
}

/// White-balanced camera colours to sRGB, from the matrix of the DNG. Each
/// row sums to 1: a grey stays grey.
fn to_srgb(dng: &Dng) -> [[f32; 3]; 3] {
    const SAME: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let Some(cm) = dng.color_matrix else { return SAME };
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
