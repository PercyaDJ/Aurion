//! Camera standing on its side: photos shown the right way up.
//!
//! The pixels are never turned (a RAW would lose its Bayer pattern, a JPEG
//! its quality): the EXIF `Orientation` tag tells every viewer and RAW
//! developer how to turn them. Only the small copy analysed by Aurion is
//! really turned, so that "the top of the picture" stays the sky for the
//! detection and the metering.

use serde::{Deserialize, Serialize};

const TAG_ORIENTATION: u16 = 0x0112;

/// How the camera is put down, seen from behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    /// Lying: wide picture.
    #[default]
    Couchee,
    /// Standing on its right side (turned clockwise).
    DeboutDroite,
    /// Standing on its left side.
    DeboutGauche,
}

impl Orientation {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// EXIF / TIFF value.
    pub fn exif(self) -> u16 {
        match self {
            Orientation::Couchee => 1,
            Orientation::DeboutDroite => 6,
            Orientation::DeboutGauche => 8,
        }
    }

    /// Write the tag in a JPEG or a DNG. Other files, and a lying camera:
    /// not a byte changes.
    pub fn tag(self, file: &mut Vec<u8>) {
        if self.is_default() {
            return;
        }
        if file.starts_with(&[0xFF, 0xD8]) {
            crate::core::jpeg::edit_exif(file, |tiff| set_tag(tiff, self.exif()));
        } else {
            set_tag(file, self.exif());
        }
    }

    /// The same picture the right way up: pixels, width, height.
    pub fn upright(self, rgb: Vec<u8>, w: u32, h: u32) -> (Vec<u8>, u32, u32) {
        let (wu, hu) = (w as usize, h as usize);
        if self.is_default() || rgb.len() != wu * hu * 3 {
            return (rgb, w, h);
        }
        let mut out = Vec::with_capacity(rgb.len());
        for y in 0..wu {
            for x in 0..hu {
                // Clockwise for the right side, counterclockwise for the left
                let (sx, sy) = if self == Orientation::DeboutDroite { (y, hu - 1 - x) } else { (wu - 1 - y, x) };
                let i = (sy * wu + sx) * 3;
                out.extend_from_slice(&rgb[i..i + 3]);
            }
        }
        (out, h, w)
    }

    /// One capture: the files get the tag, the analysed copy is turned.
    pub fn apply(self, frame: &mut crate::core::models::CaptureFrame) {
        if self.is_default() {
            return;
        }
        self.tag(&mut frame.raw_bytes);
        let (data, w, h) = self.upright(std::mem::take(&mut frame.data), frame.width, frame.height);
        (frame.data, frame.width, frame.height) = (data, w, h);
    }
}

/// Set the tag in the first directory of a TIFF block. Without the tag, the
/// directory is copied at the end with it (no offset of the file moves).
fn set_tag(tiff: &mut Vec<u8>, value: u16) -> bool {
    let little = match tiff.get(..4) {
        Some([b'I', b'I', 42, 0]) => true,
        Some([b'M', b'M', 0, 42]) => false,
        _ => return false,
    };
    let r16 = |d: &[u8], at: usize| Some([*d.get(at)?, *d.get(at + 1)?]).map(|b| if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) });
    let w16 = |v: u16| if little { v.to_le_bytes() } else { v.to_be_bytes() };
    let w32 = |v: u32| if little { v.to_le_bytes() } else { v.to_be_bytes() };
    let Some(first) = tiff.get(4..8).and_then(|b| <[u8; 4]>::try_from(b).ok()) else { return false };
    let ifd = if little { u32::from_le_bytes(first) } else { u32::from_be_bytes(first) } as usize;
    let Some(count) = r16(tiff, ifd) else { return false };
    let entries = ifd + 2;
    let end = entries + count as usize * 12 + 4;
    if tiff.len() < end {
        return false;
    }
    let field = [&w16(TAG_ORIENTATION)[..], &w16(3), &w32(1), &w16(value), &[0, 0]].concat();
    let mut insert = count as usize;
    for i in 0..count as usize {
        let at = entries + i * 12;
        match r16(tiff, at) {
            Some(TAG_ORIENTATION) => {
                tiff[at..at + 12].copy_from_slice(&field);
                return true;
            }
            // Tags are in ascending order
            Some(tag) if tag > TAG_ORIENTATION => {
                insert = i;
                break;
            }
            _ => {}
        }
    }
    let cut = entries + insert * 12;
    let copy = [&w16(count + 1)[..], &tiff[entries..cut], &field, &tiff[cut..end]].concat();
    if tiff.len() % 2 == 1 {
        tiff.push(0);
    }
    let Ok(at) = u32::try_from(tiff.len()) else { return false };
    tiff.extend_from_slice(&copy);
    tiff[4..8].copy_from_slice(&w32(at));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageDecoder;

    fn read(jpeg: &[u8]) -> u8 {
        let mut d = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(jpeg)).unwrap();
        d.orientation().unwrap().to_exif()
    }

    #[test]
    fn the_tag_and_the_turned_copy_agree() {
        // Red line at the top of what the sensor sees, wide picture
        let (w, h) = (48u32, 32u32);
        let rgb: Vec<u8> = (0..w * h).flat_map(|i| if i / w < 8 { [250, 0, 0] } else { [0, 0, 0] }).collect();
        for o in [Orientation::DeboutDroite, Orientation::DeboutGauche] {
            let mut file = crate::core::orchestrator::encode_jpeg(&rgb, w, h).unwrap();
            o.tag(&mut file);
            assert_eq!(read(&file) as u16, o.exif());
            // An independent reader turns the file the same way as Aurion
            let mut img = image::load_from_memory(&file).unwrap();
            img.apply_orientation(image::metadata::Orientation::from_exif(o.exif() as u8).unwrap());
            let (up, uw, uh) = o.upright(rgb.clone(), w, h);
            assert_eq!((img.width(), img.height()), (uw, uh));
            let red = |r: u8| r > 125;
            let px = img.to_rgb8();
            for (x, y) in [(4, 24), (28, 24), (16, 2), (16, 45)] {
                assert_eq!(red(px.get_pixel(x, y)[0]), red(up[((y * uw + x) * 3) as usize]), "{:?} {} {}", o, x, y);
            }
            // Turned clockwise: the top of the sensor looks to the right
            assert_eq!(red(up[((24 * uw + 28) * 3) as usize]), o == Orientation::DeboutDroite);
        }
    }

    #[test]
    fn exif_of_the_camera_is_kept() {
        let photo = crate::core::orchestrator::encode_jpeg(&[90; 16 * 16 * 3], 16, 16).unwrap();
        let thumb = photo.clone();
        for little in [true, false] {
            let mut file = crate::core::jpeg::insert_segment(&photo, &crate::core::jpeg::build_exif_with_thumbnail(&thumb, little));
            Orientation::DeboutGauche.tag(&mut file);
            assert_eq!(read(&file), 8);
            assert_eq!(crate::core::jpeg::exif_thumbnail(&file), Some(&thumb[..]), "thumbnail still found");
            Orientation::DeboutDroite.tag(&mut file);
            assert_eq!(read(&file), 6, "changed in place");
        }
        let mut same = photo.clone();
        Orientation::Couchee.tag(&mut same);
        assert_eq!(same, photo);
    }

    #[test]
    fn a_dng_keeps_its_pixels() {
        let px: Vec<u16> = (0..64 * 48).map(|i| (i % 4000) as u16).collect();
        for big_endian in [false, true] {
            let layout = crate::core::dng::DngLayout { big_endian, ..Default::default() };
            let mut dng = crate::core::dng::test_dng_bytes(64, 48, &px, &layout);
            for o in [Orientation::DeboutDroite, Orientation::DeboutGauche] {
                o.tag(&mut dng);
                let mut r = crate::core::dng::DngReader::new(std::io::Cursor::new(&dng[..])).unwrap();
                let mut back = vec![0u16; px.len()];
                r.read_rows(0, 48, &mut back).unwrap();
                assert_eq!(back, px);
            }
        }
        let mut other = b"not a photo".to_vec();
        Orientation::DeboutDroite.tag(&mut other);
        assert_eq!(other, b"not a photo");
    }
}
