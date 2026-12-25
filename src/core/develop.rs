//! Development of a raw Bayer frame into a photo, for the cameras that come
//! without an image processor (USB astronomy cameras: the ISP of the
//! Raspberry Pi only sees the ribbon ones).
//!
//! Black level, white balance, bilinear demosaicing, colour matrix, sRGB. No
//! noise reduction: Aurion has its own (`core::denoise`), and the RAW is the
//! reference.
//!
//! Colours: values measured on another IMX585 module, the Raspberry Pi
//! camera tuning of github.com/will127534/libcamera (`imx585.json`, `ct_curve`
//! and matrix at 5250 K). Same sensor, but not the same window in front: to be
//! validated on the ASI585MC. The other models use the same values for want of
//! better ([`colours_known`]): the imx294.json of the same source is a
//! template, without a measured white balance.

/// `(colour temperature, red/green, blue/green)` of a neutral grey.
const CT_CURVE: [(f64, f64, f64); 4] =
    [(2220.0, 1.1476, 0.2153), (5250.0, 0.6343, 0.4928), (8450.0, 0.5082, 0.7584), (9400.0, 0.4909, 0.8092)];

/// White-balanced camera colours to linear sRGB (5250 K).
pub const CCM: [[f64; 3]; 3] =
    [[1.73138, -0.58101, -0.15037], [-0.36908, 1.67814, -0.30906], [0.07966, -0.69095, 1.61129]];

/// The colours above were measured on the sensor of this camera.
pub fn colours_known(camera: &str) -> bool {
    camera.contains("585")
}

/// Colour temperature of a white balance mode of the settings. `auto` is a
/// fixed daylight: a balance computed on the picture would grey out a green
/// aurora.
pub fn awb_kelvin(mode: &str) -> f64 {
    match mode {
        "cloudy" => 7000.0,
        "incandescent" | "tungsten" => 2900.0,
        "fluorescent" | "indoor" => 4000.0,
        _ => 5500.0,
    }
}

/// `(red/green, blue/green)` of a neutral grey at this temperature.
pub fn neutral(kelvin: f64) -> (f64, f64) {
    let k = kelvin.clamp(CT_CURVE[0].0, CT_CURVE[CT_CURVE.len() - 1].0);
    let i = CT_CURVE.windows(2).position(|w| k <= w[1].0).unwrap_or(CT_CURVE.len() - 2);
    let (a, b) = (CT_CURVE[i], CT_CURVE[i + 1]);
    let t = (k - a.0) / (b.0 - a.0);
    (a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t)
}

/// A raw frame: one sample per pixel, 2×2 colour pattern.
pub struct RawFrame<'a> {
    pub pixels: &'a [u16],
    pub width: usize,
    pub height: usize,
    /// 0 = red, 1 = green, 2 = blue, first row then second row.
    pub cfa: [u8; 4],
    pub black: f64,
    pub white: u32,
}

/// Colour conversion shared by all the pixels.
struct Colour {
    /// Raw value to linear, black removed, clipped at 1 after the balance.
    gain: [f32; 3],
    black: f32,
    matrix: [[f32; 3]; 3],
    curve: Vec<u8>,
}

const CURVE_STEPS: usize = 4096;

impl Colour {
    fn new(raw: &RawFrame, kelvin: f64) -> Self {
        let (r, b) = neutral(kelvin);
        let range = (raw.white as f64 - raw.black).max(1.0);
        Self {
            gain: [1.0 / r, 1.0, 1.0 / b].map(|g| (g / range) as f32),
            black: raw.black as f32,
            matrix: CCM.map(|row| row.map(|v| v as f32)),
            curve: (0..=CURVE_STEPS).map(|i| crate::core::denoise::encode_linear(i as f32 / CURVE_STEPS as f32)).collect(),
        }
    }

    /// `rgb`: raw values (black included), possibly averaged.
    fn convert(&self, rgb: [f32; 3], out: &mut [u8]) {
        let mut c = [0f32; 3];
        for i in 0..3 {
            // Clipped before the matrix: a saturated star stays white. Values
            // under the black level are kept: clipping them would tint the noise
            c[i] = ((rgb[i] - self.black) * self.gain[i]).min(1.0);
        }
        for (o, m) in out.iter_mut().zip(&self.matrix) {
            let v = (m[0] * c[0] + m[1] * c[1] + m[2] * c[2]).clamp(0.0, 1.0);
            *o = self.curve[(v * CURVE_STEPS as f32 + 0.5) as usize];
        }
    }
}

/// Run `row(y, output row)` on all the rows, on up to 4 threads.
fn for_rows(out: &mut [u8], row_bytes: usize, row: impl Fn(usize, &mut [u8]) + Sync) {
    let rows = out.len() / row_bytes.max(1);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(4);
    let per = rows.div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (i, chunk) in out.chunks_mut(per * row_bytes).enumerate() {
            let row = &row;
            s.spawn(move || {
                for (j, line) in chunk.chunks_mut(row_bytes).enumerate() {
                    row(i * per + j, line);
                }
            });
        }
    });
}

/// Full size 8-bit sRGB photo (bilinear demosaicing).
pub fn develop(raw: &RawFrame, kelvin: f64) -> Vec<u8> {
    let (w, h) = (raw.width, raw.height);
    let colour = Colour::new(raw, kelvin);
    let mut out = vec![0u8; w * h * 3];
    // Mirror at the edges: keeps the parity, so the colour, of the pixel
    let mirror = |v: isize, n: usize| -> usize {
        if v < 0 { (-v) as usize } else if v as usize >= n { 2 * n - 2 - v as usize } else { v as usize }
    };
    for_rows(&mut out, w * 3, |y, line| {
        let up = mirror(y as isize - 1, h) * w;
        let here = y * w;
        let down = mirror(y as isize + 1, h) * w;
        let p = |i: usize| raw.pixels[i] as f32;
        for x in 0..w {
            let (l, r) = (mirror(x as isize - 1, w), mirror(x as isize + 1, w));
            let own = raw.cfa[(y & 1) * 2 + (x & 1)] as usize;
            let mut rgb = [0f32; 3];
            rgb[own] = p(here + x);
            if own == 1 {
                // The two neighbours of the row share a colour, those of the column the other
                let beside = raw.cfa[(y & 1) * 2 + (1 - (x & 1))] as usize;
                rgb[beside] = (p(here + l) + p(here + r)) / 2.0;
                rgb[2 - beside] = (p(up + x) + p(down + x)) / 2.0;
            } else {
                rgb[1] = (p(here + l) + p(here + r) + p(up + x) + p(down + x)) / 4.0;
                rgb[2 - own] = (p(up + l) + p(up + r) + p(down + l) + p(down + r)) / 4.0;
            }
            colour.convert(rgb, &mut line[x * 3..x * 3 + 3]);
        }
    });
    out
}

/// Half size photo: each 2×2 cell gives one pixel. `(rgb, width, height)`.
pub fn develop_half(raw: &RawFrame, kelvin: f64) -> (Vec<u8>, usize, usize) {
    let (w, h) = (raw.width / 2, raw.height / 2);
    let colour = Colour::new(raw, kelvin);
    let mut out = vec![0u8; w * h * 3];
    for_rows(&mut out, w * 3, |y, line| {
        for x in 0..w {
            let mut rgb = [0f32; 3];
            for (i, &c) in raw.cfa.iter().enumerate() {
                let v = raw.pixels[(y * 2 + i / 2) * raw.width + x * 2 + i % 2] as f32;
                rgb[c as usize] += if c == 1 { v / 2.0 } else { v };
            }
            colour.convert(rgb, &mut line[x * 3..x * 3 + 3]);
        }
    });
    (out, w, h)
}

/// `ColorMatrix1` (XYZ D65 to camera) and `AsShotNeutral` of a DNG, from the
/// same values: a RAW developer starts from the colours of the JPEG.
pub fn dng_colour(kelvin: f64) -> ([f64; 9], [f64; 3]) {
    const XYZ_TO_SRGB: [[f64; 3]; 3] =
        [[3.2404542, -1.5371385, -0.4985314], [-0.969266, 1.8760108, 0.041556], [0.0556434, -0.2040259, 1.0572252]];
    let inv = invert(CCM);
    let (r, b) = neutral(6500.0);
    let grey = [r, 1.0, b];
    let mut m = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            m[i * 3 + j] = grey[i] * (0..3).map(|k| inv[i][k] * XYZ_TO_SRGB[k][j]).sum::<f64>();
        }
    }
    let (r, b) = neutral(kelvin);
    (m, [r, 1.0, b])
}

fn invert(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let cof = |r: usize, c: usize| {
        let (r1, r2, c1, c2) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let det = (0..3).map(|c| m[0][c] * cof(0, c)).sum::<f64>();
    std::array::from_fn(|i| std::array::from_fn(|j| cof(j, i) / det))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flat grey under this light, as the sensor records it.
    fn grey(w: usize, h: usize, cfa: [u8; 4], level: f64, kelvin: f64) -> Vec<u16> {
        let (r, b) = neutral(kelvin);
        let c = [r, 1.0, b];
        (0..w * h).map(|i| (200.0 + level * c[cfa[(i / w % 2) * 2 + i % w % 2] as usize]).round() as u16).collect()
    }

    #[test]
    fn a_grey_stays_grey_for_every_pattern() {
        for cfa in [[0, 1, 1, 2], [2, 1, 1, 0], [1, 0, 2, 1], [1, 2, 0, 1]] {
            let px = grey(16, 10, cfa, 800.0, 5500.0);
            let raw = RawFrame { pixels: &px, width: 16, height: 10, cfa, black: 200.0, white: 4095 };
            let full = develop(&raw, 5500.0);
            assert_eq!(full.len(), 16 * 10 * 3);
            let (half, w, h) = develop_half(&raw, 5500.0);
            assert_eq!((w, h, half.len()), (8, 5, 8 * 5 * 3));
            let want = crate::core::denoise::encode_linear(800.0 / 3895.0) as i32;
            for v in full.iter().chain(&half) {
                assert!((*v as i32 - want).abs() <= 2, "{:?}: {} au lieu de {}", cfa, v, want);
            }
        }
    }

    #[test]
    fn green_light_is_green_and_saturation_is_white() {
        let cfa = [0, 1, 1, 2];
        let px: Vec<u16> = (0..64).map(|i| if cfa[(i / 8 % 2) * 2 + i % 2] == 1 { 1200 } else { 250 }).collect();
        let raw = RawFrame { pixels: &px, width: 8, height: 8, cfa, black: 200.0, white: 4095 };
        let p = &develop(&raw, 5500.0)[..3];
        assert!(p[1] > 120 && p[0] < p[1] / 2 && p[2] < p[1] / 2, "{:?}", p);
        let px = [4095u16; 64];
        let raw = RawFrame { pixels: &px, width: 8, height: 8, cfa, black: 200.0, white: 4095 };
        assert!(develop(&raw, 5500.0).iter().all(|&v| v >= 254));
    }

    #[test]
    fn dng_colours_are_consistent() {
        // White of the calibration light: the camera sees the neutral grey
        let (m, _) = dng_colour(5500.0);
        let d65 = [0.95047, 1.0, 1.08883];
        let (r, b) = neutral(6500.0);
        for (i, want) in [r, 1.0, b].iter().enumerate() {
            let v: f64 = (0..3).map(|j| m[i * 3 + j] * d65[j]).sum();
            assert!((v - want).abs() < 0.01, "{} {}", v, want);
        }
        assert_eq!(neutral(1000.0), (1.1476, 0.2153));
        assert_eq!(neutral(20000.0), (0.4909, 0.8092));
    }
}
