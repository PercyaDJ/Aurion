//! Reading of a DNG written by Aurion (uncompressed Bayer, 16-bit samples),
//! and writing of a copy whose pixels alone are replaced: every other byte
//! (EXIF, colour matrix, white balance) stays as the camera wrote it.

use std::collections::HashMap;

const SUB_IFDS: u16 = 330;
const EXIF_IFD: u16 = 34665;
const EXPOSURE_TIME: u16 = 33434;
const ISO: u16 = 34855;
const BLACK_LEVEL: u16 = 50714;
const WHITE_LEVEL: u16 = 50717;
const COLOR_MATRIX: u16 = 50721;
const AS_SHOT_NEUTRAL: u16 = 50728;

/// Samples are multiplied by this in the copy: the fractions of a level
/// gained by averaging are kept.
fn headroom(white: u32) -> u32 {
    (65_535 / white.max(1)).clamp(1, 16)
}

#[derive(Clone, Copy)]
struct Field {
    kind: u16,
    count: usize,
    /// Position of the values in the file.
    at: usize,
}

type Ifd = HashMap<u16, Field>;

pub struct Dng {
    bytes: Vec<u8>,
    big_endian: bool,
    raw: Ifd,
    /// Position and length of each strip.
    strips: Vec<(usize, usize)>,
    pub width: usize,
    pub height: usize,
    /// 0 = red, 1 = green, 2 = blue, first row then second row.
    pub cfa: [u8; 4],
    pub black: [f32; 4],
    pub white: u32,
    /// Exposure × ISO: brightness of the same scene in two photos.
    pub light: f64,
    pub neutral: [f64; 3],
    pub color_matrix: Option<[f64; 9]>,
}

impl Dng {
    pub fn parse(bytes: Vec<u8>) -> Result<Self, String> {
        let big_endian = match bytes.get(..4) {
            Some(b"II*\0") => false,
            Some(b"MM\0*") => true,
            _ => return Err("ce n'est pas un fichier DNG".into()),
        };
        let mut d = Self {
            bytes,
            big_endian,
            raw: Ifd::new(),
            strips: Vec::new(),
            width: 0,
            height: 0,
            cfa: [0; 4],
            black: [0.0; 4],
            white: 0,
            light: 0.0,
            neutral: [1.0; 3],
            color_matrix: None,
        };
        let main = d.ifd(d.u32(4)? as usize)?;
        let mut raw = None;
        if d.is_bayer(&main) {
            raw = Some(main.clone());
        } else if let Some(f) = main.get(&SUB_IFDS) {
            for i in 0..f.count.min(8) {
                let sub = d.ifd(d.value(f, i)? as usize)?;
                if d.is_bayer(&sub) {
                    raw = Some(sub);
                    break;
                }
            }
        }
        let raw = raw.ok_or("pas d'image RAW dans ce fichier")?;
        let one = |tag: u16| raw.get(&tag).and_then(|f| d.value(f, 0).ok());
        let (w, h) = (one(256).unwrap_or(0.0) as usize, one(257).unwrap_or(0.0) as usize);
        if !(64..=20_000).contains(&w) || !(64..=20_000).contains(&h) || w % 2 != 0 || h % 2 != 0 {
            return Err(format!("taille d'image inattendue : {} x {}", w, h));
        }
        if one(258) != Some(16.0) || one(259).unwrap_or(1.0) != 1.0 {
            return Err("RAW compressé ou sur un nombre de bits inattendu : seuls les DNG d'Aurion sont acceptés".into());
        }
        let all = |tag: u16, what: &str| -> Result<Vec<f64>, String> {
            let f = raw.get(&tag).ok_or_else(|| format!("{} absent", what))?;
            (0..f.count.min(65_536)).map(|i| d.value(f, i)).collect()
        };
        let cfa = all(33422, "motif de couleurs")?;
        if cfa.len() != 4 || cfa.iter().filter(|&&c| c == 1.0).count() != 2 || cfa.iter().any(|&c| c > 2.0) {
            return Err("motif de couleurs inconnu".into());
        }
        let strips: Vec<(usize, usize)> = all(273, "position de l'image")?
            .iter()
            .zip(all(279, "taille de l'image")?)
            .map(|(&o, n)| (o as usize, n as usize))
            .collect();
        if strips.iter().map(|s| s.1).sum::<usize>() != w * h * 2
            || strips.iter().any(|&(o, n)| n % 2 != 0 || o.checked_add(n).is_none_or(|end| end > d.bytes.len()))
        {
            return Err("fichier incomplet".into());
        }
        let white = one(WHITE_LEVEL).unwrap_or(65_535.0) as u32;
        let black = match raw.get(&BLACK_LEVEL) {
            Some(f) if f.count == 4 => [0, 1, 2, 3].map(|i| d.value(f, i).unwrap_or(0.0) as f32),
            Some(f) => [d.value(f, 0)? as f32; 4],
            None => [0.0; 4],
        };
        if black.iter().any(|&b| b < 0.0 || b >= white as f32) {
            return Err("niveau de noir incohérent".into());
        }

        // Exposure and ISO: in the EXIF directory (rpicam-apps) or the main one
        let exif = match main.get(&EXIF_IFD) {
            Some(f) => d.ifd(d.value(f, 0)? as usize).unwrap_or_default(),
            None => Ifd::new(),
        };
        let setting = |tag: u16| exif.get(&tag).or(main.get(&tag)).and_then(|f| d.value(f, 0).ok()).filter(|&v| v > 0.0);
        let light = setting(EXPOSURE_TIME).unwrap_or(1.0) * setting(ISO).unwrap_or(100.0);
        let several = |tag: u16, n: usize| -> Option<Vec<f64>> {
            let f = main.get(&tag).filter(|f| f.count == n)?;
            (0..n).map(|i| d.value(f, i).ok()).collect()
        };
        let neutral = several(AS_SHOT_NEUTRAL, 3).filter(|n| n.iter().all(|&v| v > 0.0)).map_or([1.0; 3], |n| [n[0], n[1], n[2]]);
        let color_matrix = several(COLOR_MATRIX, 9).and_then(|m| m.try_into().ok());

        d.cfa = [0, 1, 2, 3].map(|i| cfa[i] as u8);
        (d.width, d.height, d.white, d.black, d.light) = (w, h, white, black, light);
        (d.neutral, d.color_matrix, d.strips, d.raw) = (neutral, color_matrix, strips, raw);
        Ok(d)
    }

    fn is_bayer(&self, ifd: &Ifd) -> bool {
        ifd.get(&262).and_then(|f| self.value(f, 0).ok()) == Some(32_803.0)
    }

    fn slice<const N: usize>(&self, at: usize) -> Result<[u8; N], String> {
        at.checked_add(N).and_then(|end| self.bytes.get(at..end)).and_then(|s| s.try_into().ok()).ok_or_else(|| "fichier incomplet".into())
    }
    fn u16(&self, at: usize) -> Result<u16, String> {
        let b = self.slice::<2>(at)?;
        Ok(if self.big_endian { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    }
    fn u32(&self, at: usize) -> Result<u32, String> {
        let b = self.slice::<4>(at)?;
        Ok(if self.big_endian { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    }

    fn ifd(&self, at: usize) -> Result<Ifd, String> {
        let mut out = Ifd::new();
        for i in 0..self.u16(at)? as usize {
            let e = at + 2 + i * 12;
            let (kind, count) = (self.u16(e + 2)?, self.u32(e + 4)? as usize);
            let inline = count.saturating_mul(size_of_kind(kind)) <= 4;
            out.insert(self.u16(e)?, Field { kind, count, at: if inline { e + 8 } else { self.u32(e + 8)? as usize } });
        }
        Ok(out)
    }

    fn value(&self, f: &Field, i: usize) -> Result<f64, String> {
        if i >= f.count {
            return Err("valeur absente".into());
        }
        let at = i.checked_mul(size_of_kind(f.kind)).and_then(|o| o.checked_add(f.at)).ok_or("fichier incomplet")?;
        Ok(match f.kind {
            1 | 7 => self.slice::<1>(at)?[0] as f64,
            3 => self.u16(at)? as f64,
            4 | 13 => self.u32(at)? as f64,
            5 => self.u32(at)? as f64 / (self.u32(at + 4)?.max(1)) as f64,
            9 => self.u32(at)? as i32 as f64,
            10 => self.u32(at)? as i32 as f64 / (self.u32(at + 4)? as i32).max(1) as f64,
            k => return Err(format!("type de valeur {} inconnu", k)),
        })
    }

    /// All the samples, row after row.
    pub fn pixels(&self) -> Vec<u16> {
        let mut out = Vec::with_capacity(self.width * self.height);
        for &(at, n) in &self.strips {
            let pairs = self.bytes[at..at + n].chunks_exact(2).map(|b| [b[0], b[1]]);
            if self.big_endian {
                out.extend(pairs.map(u16::from_be_bytes));
            } else {
                out.extend(pairs.map(u16::from_le_bytes));
            }
        }
        out
    }

    /// The same file with other pixels. `value(i)`: sample `i`, black level
    /// included, in the units of the original.
    pub fn with_pixels(mut self, value: impl Fn(usize) -> f32) -> Result<Vec<u8>, String> {
        // The levels can only be rewritten where they are stored
        let black = self.raw.get(&BLACK_LEVEL).copied();
        let white = self.raw.get(&WHITE_LEVEL).copied();
        let rewritable = |f: &Option<Field>| f.is_none_or(|f| matches!(f.kind, 3..=5));
        let k = if rewritable(&black) && white.is_some_and(|f| matches!(f.kind, 3 | 4)) { headroom(self.white) } else { 1 };
        if k > 1 {
            for f in [black, white].into_iter().flatten() {
                for i in 0..f.count {
                    let at = f.at + i * size_of_kind(f.kind);
                    if f.kind == 3 {
                        let v = self.u16(at)? as u32 * k;
                        self.put16(at, v.min(65_535) as u16);
                    } else {
                        // LONG, or numerator of a RATIONAL
                        let v = self.u32(at)?.checked_mul(k).ok_or("niveau de noir incohérent")?;
                        let b = if self.big_endian { v.to_be_bytes() } else { v.to_le_bytes() };
                        self.bytes[at..at + 4].copy_from_slice(&b);
                    }
                }
            }
        }
        let max = (self.white * k).min(65_535) as f32;
        let mut i = 0;
        for (at, n) in std::mem::take(&mut self.strips) {
            for o in (at..at + n).step_by(2) {
                self.put16(o, (value(i) * k as f32 + 0.5).clamp(0.0, max) as u16);
                i += 1;
            }
        }
        Ok(self.bytes)
    }

    fn put16(&mut self, at: usize, v: u16) {
        let b = if self.big_endian { v.to_be_bytes() } else { v.to_le_bytes() };
        self.bytes[at..at + 2].copy_from_slice(&b);
    }
}

fn size_of_kind(kind: u16) -> usize {
    match kind {
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 => 8,
        _ => 1,
    }
}
