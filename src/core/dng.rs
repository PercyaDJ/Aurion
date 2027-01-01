//! Minimal DNG (TIFF) reader for the files written by `rpicam-still --raw`,
//! and writer for the USB cameras (`cli::zwo_still`).
//!
//! Layout written by rpicam-apps (`image/dng.cpp`, checked in November 2026):
//! - IFD0: small 8-bit RGB thumbnail (width/16 × height/16), with a
//!   `SubIFDs` tag (330) pointing to the raw image and an EXIF IFD;
//! - the raw IFD (`NewSubfileType` 0): `PhotometricInterpretation` 32803
//!   (CFA), `BitsPerSample` 16 (12-bit values from the HQ camera stored in
//!   16-bit samples), `SamplesPerPixel` 1, no compression, one scanline at a
//!   time through libtiff (`TIFFWriteScanline`), so the image is split in
//!   strips (`StripOffsets` / `StripByteCounts`, `RowsPerStrip` chosen by
//!   libtiff);
//! - `WhiteLevel` = 2^bits − 1, `BlackLevelRepeatDim` 2×2 and four
//!   `BlackLevel` values, `CFARepeatPatternDim` 2×2 and `CFAPattern` with
//!   0 = red, 1 = green, 2 = blue.
//!
//! The reader does not depend on these choices beyond what TIFF requires: it
//! walks IFD0, its chain and its SubIFDs, takes the first CFA image, accepts
//! any numeric TIFF type for every tag, either byte order, and reads rows on
//! demand with `seek` ([`DngReader::read_rows`]): a 24 MB file is never
//! loaded at once. Packed images, and compressions other than the one below,
//! are refused with a clear error (the Pi 5 compressed raw format is
//! decompressed by rpicam-apps before it writes the DNG).
//!
//! The DNG of the USB cameras are compressed without loss ([`ljpeg`]), in
//! tiles as wide as the image: LibRaw only decodes the first strip of a
//! compressed image cut in strips.
//!
//! To be validated on the hardware: a real DNG from the HQ camera on a Pi 4
//! and on a Pi 5 (the self-test reads it, see `web::selftest`).

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::core::ljpeg;

/// TIFF/EP `PhotometricInterpretation` for colour filter array data.
pub const PHOTOMETRIC_CFA: u32 = 32803;

const TAG_NEW_SUBFILE_TYPE: u16 = 254;
const TAG_WIDTH: u16 = 256;
const TAG_HEIGHT: u16 = 257;
const TAG_BITS_PER_SAMPLE: u16 = 258;
const TAG_COMPRESSION: u16 = 259;
const TAG_PHOTOMETRIC: u16 = 262;
const TAG_STRIP_OFFSETS: u16 = 273;
const TAG_SAMPLES_PER_PIXEL: u16 = 277;
const TAG_ROWS_PER_STRIP: u16 = 278;
const TAG_STRIP_BYTE_COUNTS: u16 = 279;
const TAG_PLANAR_CONFIG: u16 = 284;
const TAG_MAKE: u16 = 271;
const TAG_MODEL: u16 = 272;
const TAG_ORIENTATION: u16 = 274;
const TAG_SOFTWARE: u16 = 305;
const TAG_DATE_TIME: u16 = 306;
const TAG_EXPOSURE_TIME: u16 = 33434;
const TAG_EXIF_IFD: u16 = 34665;
const TAG_EXIF_VERSION: u16 = 36864;
const TAG_DATE_TIME_ORIGINAL: u16 = 36867;
const TAG_OFFSET_TIME: u16 = 36880;
const TAG_OFFSET_TIME_ORIGINAL: u16 = 36881;
const TAG_ISO: u16 = 34855;
const TAG_FOCAL_LENGTH: u16 = 37386;
const TAG_FOCAL_PLANE_X_RESOLUTION: u16 = 41486;
const TAG_FOCAL_PLANE_Y_RESOLUTION: u16 = 41487;
const TAG_FOCAL_PLANE_UNIT: u16 = 41488;
const TAG_DNG_VERSION: u16 = 50706;
const TAG_DNG_BACKWARD_VERSION: u16 = 50707;
const TAG_UNIQUE_CAMERA_MODEL: u16 = 50708;
const TAG_COLOR_MATRIX_1: u16 = 50721;
const TAG_AS_SHOT_NEUTRAL: u16 = 50728;
const TAG_CALIBRATION_ILLUMINANT_1: u16 = 50778;
const TAG_TILE_WIDTH: u16 = 322;
const TAG_TILE_LENGTH: u16 = 323;
const TAG_TILE_OFFSETS: u16 = 324;
const TAG_TILE_BYTE_COUNTS: u16 = 325;
const TAG_SUB_IFDS: u16 = 330;
const TAG_CFA_REPEAT_PATTERN_DIM: u16 = 33421;
const TAG_CFA_PATTERN: u16 = 33422;
const TAG_BLACK_LEVEL_REPEAT_DIM: u16 = 50713;
const TAG_BLACK_LEVEL: u16 = 50714;
const TAG_WHITE_LEVEL: u16 = 50717;

/// Lossless JPEG.
const COMPRESSION_JPEG: u32 = 7;
/// Rows of a compressed tile (a multiple of 16): 12 tiles for 2822 rows, so
/// little to decode again for a small area.
const TILE_ROWS: u32 = 256;

/// Upper bounds against corrupt files (a 4056×3040 frame needs far less).
const MAX_IFDS: usize = 32;
const MAX_VALUES: u32 = 1 << 20;
const MAX_SIDE: u32 = 1 << 16;

#[derive(Debug, thiserror::Error)]
pub enum DngError {
    #[error("lecture du DNG impossible : {0}")]
    Io(#[from] std::io::Error),
    #[error("DNG invalide : {0}")]
    Invalid(String),
    #[error("DNG non pris en charge : {0}")]
    Unsupported(String),
}

fn invalid(msg: impl Into<String>) -> DngError {
    DngError::Invalid(msg.into())
}

/// Description of the CFA image of a DNG.
#[derive(Debug, Clone, PartialEq)]
pub struct DngInfo {
    pub width: u32,
    pub height: u32,
    pub bits_per_sample: u16,
    /// Black level per position of the `black_level_repeat` pattern
    /// (row-major), in the units of the samples.
    pub black_level: Vec<f64>,
    pub black_level_repeat: (u16, u16),
    pub white_level: Option<u32>,
    /// Colour of each cell of the `cfa_repeat` pattern (row-major),
    /// 0 = red, 1 = green, 2 = blue.
    pub cfa_pattern: Vec<u8>,
    pub cfa_repeat: (u16, u16),
    little_endian: bool,
    /// Lossless JPEG tiles: "strip" below then means tile.
    compressed: bool,
    rows_per_strip: u32,
    strip_offsets: Vec<u64>,
    strip_byte_counts: Vec<u64>,
}

impl DngInfo {
    /// Bayer pattern as a string (`"RGGB"`, `"BGGR"`...) seen from the top
    /// row of the image, None when it is not a 2×2 RGB pattern.
    pub fn bayer_pattern(&self) -> Option<String> {
        if self.cfa_repeat != (2, 2) || self.cfa_pattern.len() != 4 {
            return None;
        }
        self.cfa_pattern
            .iter()
            .map(|c| match c {
                0 => Some('R'),
                1 => Some('G'),
                2 => Some('B'),
                _ => None,
            })
            .collect()
    }

    /// Mean of the black levels (0 when the tag is absent).
    pub fn black_level_mean(&self) -> f64 {
        if self.black_level.is_empty() {
            0.0
        } else {
            self.black_level.iter().sum::<f64>() / self.black_level.len() as f64
        }
    }

    /// Overwrite whole rows from `y0` in a copy of this DNG (`rows × width`
    /// samples), at the place where [`DngReader::read_rows`] reads them. Not
    /// for a compressed DNG: see [`copy_editable`].
    pub fn write_rows<W: Write + Seek>(&self, out: &mut W, y0: u32, pixels: &[u16]) -> std::io::Result<()> {
        if self.compressed {
            return Err(std::io::Error::other("DNG compressé : lignes non modifiables sur place"));
        }
        let mut buf = Vec::with_capacity(self.row_bytes() as usize);
        for (r, row) in pixels.chunks_exact(self.width as usize).enumerate() {
            let y = y0 + r as u32;
            let start = self.strip_offsets[(y / self.rows_per_strip) as usize];
            buf.clear();
            for &v in row {
                match (self.bits_per_sample, self.little_endian) {
                    (8, _) => buf.push(v.min(255) as u8),
                    (_, true) => buf.extend_from_slice(&v.to_le_bytes()),
                    (_, false) => buf.extend_from_slice(&v.to_be_bytes()),
                }
            }
            out.seek(SeekFrom::Start(start + (y % self.rows_per_strip) as u64 * self.row_bytes()))?;
            out.write_all(&buf)?;
        }
        Ok(())
    }

    fn row_bytes(&self) -> u64 {
        self.width as u64 * (self.bits_per_sample as u64 / 8)
    }
}

/// Reader of the CFA image of a DNG, row band by row band.
pub struct DngReader<R> {
    reader: R,
    info: DngInfo,
    row_buf: Vec<u8>,
    /// Last tile decompressed.
    tile: Option<(usize, Vec<u16>)>,
}

impl DngReader<BufReader<File>> {
    pub fn open(path: &Path) -> Result<Self, DngError> {
        Self::new(BufReader::new(File::open(path)?))
    }
}

impl<R: Read + Seek> DngReader<R> {
    /// Parse the TIFF structure (only the directories are read).
    pub fn new(mut reader: R) -> Result<Self, DngError> {
        let info = parse_structure(&mut reader)?;
        let row_buf = vec![0; info.row_bytes() as usize];
        Ok(Self { reader, info, row_buf, tile: None })
    }

    pub fn info(&self) -> &DngInfo {
        &self.info
    }

    /// Read `rows` rows starting at `y0` into `out` (`rows × width` samples).
    pub fn read_rows(&mut self, y0: u32, rows: u32, out: &mut [u16]) -> Result<(), DngError> {
        let (w, h) = (self.info.width as usize, self.info.height);
        if y0.checked_add(rows).is_none_or(|end| end > h) {
            return Err(invalid(format!("lignes {}..{} hors de l'image ({} lignes)", y0, y0 as u64 + rows as u64, h)));
        }
        if out.len() < rows as usize * w {
            return Err(invalid("tampon trop petit"));
        }
        if self.info.compressed {
            for r in 0..rows {
                let y = y0 + r;
                let from = (y % self.info.rows_per_strip) as usize * w;
                let tile = self.tile((y / self.info.rows_per_strip) as usize)?;
                out[r as usize * w..(r as usize + 1) * w].copy_from_slice(&tile[from..from + w]);
            }
            return Ok(());
        }
        let row_bytes = self.info.row_bytes();
        let rps = self.info.rows_per_strip;
        for r in 0..rows {
            let y = y0 + r;
            let strip = (y / rps) as usize;
            let within = (y % rps) as u64 * row_bytes;
            let (Some(&start), Some(&count)) = (self.info.strip_offsets.get(strip), self.info.strip_byte_counts.get(strip)) else {
                return Err(invalid(format!("bande {} absente", strip)));
            };
            if within + row_bytes > count {
                return Err(invalid(format!("bande {} trop courte ({} octets)", strip, count)));
            }
            self.reader.seek(SeekFrom::Start(start + within))?;
            self.reader.read_exact(&mut self.row_buf)?;
            let dst = &mut out[r as usize * w..(r as usize + 1) * w];
            if self.info.bits_per_sample == 8 {
                for (d, &b) in dst.iter_mut().zip(&self.row_buf) {
                    *d = b as u16;
                }
            } else {
                for (d, &pair) in dst.iter_mut().zip(self.row_buf.as_chunks::<2>().0) {
                    *d = if self.info.little_endian { u16::from_le_bytes(pair) } else { u16::from_be_bytes(pair) };
                }
            }
        }
        Ok(())
    }
}

impl<R: Read + Seek> DngReader<R> {
    fn tile(&mut self, index: usize) -> Result<&[u16], DngError> {
        if self.tile.as_ref().is_none_or(|t| t.0 != index) {
            let (w, rows) = (self.info.width as usize, self.info.rows_per_strip as usize);
            let count = self.info.strip_byte_counts[index];
            // No difference takes more than 32 bits
            if count > (w * rows * 4 + 1024) as u64 {
                return Err(invalid(format!("tuile {} de {} octets", index, count)));
            }
            let mut data = vec![0; count as usize];
            self.reader.seek(SeekFrom::Start(self.info.strip_offsets[index]))?;
            self.reader.read_exact(&mut data)?;
            self.tile = Some((index, ljpeg::decode(&data, w, rows)?));
        }
        Ok(&self.tile.as_ref().expect("just decoded").1)
    }
}

/// One IFD entry, values decoded as numbers.
struct Entry {
    tag: u16,
    values: Vec<f64>,
}

struct Ifd {
    entries: Vec<Entry>,
    next: u32,
}

impl Ifd {
    fn get(&self, tag: u16) -> Option<&[f64]> {
        self.entries.iter().find(|e| e.tag == tag).map(|e| e.values.as_slice())
    }
    fn first(&self, tag: u16) -> Option<f64> {
        self.get(tag).and_then(|v| v.first().copied())
    }
}

struct Tiff<'a, R> {
    r: &'a mut R,
    le: bool,
}

impl<R: Read + Seek> Tiff<'_, R> {
    fn u16(&mut self) -> Result<u16, DngError> {
        let mut b = [0; 2];
        self.r.read_exact(&mut b)?;
        Ok(if self.le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    }
    fn u32(&mut self) -> Result<u32, DngError> {
        let mut b = [0; 4];
        self.r.read_exact(&mut b)?;
        Ok(if self.le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    }

    fn read_ifd(&mut self, offset: u32) -> Result<Ifd, DngError> {
        self.r.seek(SeekFrom::Start(offset as u64))?;
        let n = self.u16()?;
        let mut raw = Vec::with_capacity(n as usize);
        for _ in 0..n {
            let tag = self.u16()?;
            let typ = self.u16()?;
            let count = self.u32()?;
            let mut field = [0u8; 4];
            self.r.read_exact(&mut field)?;
            raw.push((tag, typ, count, field));
        }
        let next = self.u32()?;
        let mut entries = Vec::with_capacity(raw.len());
        for (tag, typ, count, field) in raw {
            if let Some(values) = self.decode(typ, count, field)? {
                entries.push(Entry { tag, values });
            }
        }
        Ok(Ifd { entries, next })
    }

    /// Values of one entry, None for types that are not numbers.
    fn decode(&mut self, typ: u16, count: u32, field: [u8; 4]) -> Result<Option<Vec<f64>>, DngError> {
        let size: u32 = match typ {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => return Ok(None),
        };
        if typ == 2 || count > MAX_VALUES {
            return Ok(None); // ASCII, or absurd count: not needed here
        }
        let total = size as u64 * count as u64;
        let bytes = if total <= 4 {
            field[..total as usize].to_vec()
        } else {
            let off = if self.le { u32::from_le_bytes(field) } else { u32::from_be_bytes(field) };
            self.r.seek(SeekFrom::Start(off as u64))?;
            let mut b = vec![0; total as usize];
            self.r.read_exact(&mut b)?;
            b
        };
        let le = self.le;
        let u16_at = |c: &[u8]| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) };
        let u32_at = |c: &[u8]| {
            let a = [c[0], c[1], c[2], c[3]];
            if le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) }
        };
        let values = bytes
            .chunks_exact(size as usize)
            .map(|c| match typ {
                1 | 7 => c[0] as f64,
                6 => c[0] as i8 as f64,
                3 => u16_at(c) as f64,
                8 => u16_at(c) as i16 as f64,
                4 | 13 => u32_at(c) as f64,
                9 => u32_at(c) as i32 as f64,
                11 => f32::from_bits(u32_at(c)) as f64,
                5 => ratio(u32_at(c) as f64, u32_at(&c[4..]) as f64),
                10 => ratio(u32_at(c) as i32 as f64, u32_at(&c[4..]) as i32 as f64),
                _ => {
                    let a = [c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]];
                    if le { f64::from_le_bytes(a) } else { f64::from_be_bytes(a) }
                }
            })
            .collect();
        Ok(Some(values))
    }
}

fn ratio(n: f64, d: f64) -> f64 {
    if d == 0.0 { 0.0 } else { n / d }
}

fn parse_structure<R: Read + Seek>(r: &mut R) -> Result<DngInfo, DngError> {
    r.seek(SeekFrom::Start(0))?;
    let mut head = [0u8; 4];
    r.read_exact(&mut head)?;
    let le = match &head {
        b"II*\0" => true,
        b"MM\0*" => false,
        b"II+\0" | b"MM\0+" => return Err(DngError::Unsupported("BigTIFF".into())),
        _ => return Err(invalid("en-tête TIFF absent")),
    };
    let mut t = Tiff { r, le };
    let first = t.u32()?;

    // Breadth-first walk: IFD0, its SubIFDs, then the next IFDs of the chain
    let mut queue = std::collections::VecDeque::from([first]);
    let mut seen = Vec::new();
    while let Some(off) = queue.pop_front() {
        if off == 0 || seen.contains(&off) {
            continue;
        }
        if seen.len() >= MAX_IFDS {
            break;
        }
        seen.push(off);
        let ifd = t.read_ifd(off)?;
        let is_cfa = ifd.first(TAG_PHOTOMETRIC) == Some(PHOTOMETRIC_CFA as f64);
        let is_main = ifd.first(TAG_NEW_SUBFILE_TYPE).unwrap_or(0.0) as u32 & 1 == 0;
        if is_cfa && is_main {
            return cfa_info(&ifd, le);
        }
        if let Some(subs) = ifd.get(TAG_SUB_IFDS) {
            queue.extend(subs.iter().map(|&s| s as u32));
        }
        queue.push_back(ifd.next);
    }
    Err(invalid("aucune image CFA (PhotometricInterpretation 32803) trouvée"))
}

fn cfa_info(ifd: &Ifd, little_endian: bool) -> Result<DngInfo, DngError> {
    let dim = |tag: u16, name: &str| -> Result<u32, DngError> {
        let v = ifd.first(tag).ok_or_else(|| invalid(format!("{} absent", name)))?;
        if v < 1.0 || v > MAX_SIDE as f64 {
            return Err(invalid(format!("{} = {}", name, v)));
        }
        Ok(v as u32)
    };
    let width = dim(TAG_WIDTH, "ImageWidth")?;
    let height = dim(TAG_HEIGHT, "ImageLength")?;
    let bits = ifd.first(TAG_BITS_PER_SAMPLE).unwrap_or(1.0) as u16;
    if bits != 8 && bits != 16 {
        return Err(DngError::Unsupported(format!("{} bits par échantillon (8 ou 16 attendus)", bits)));
    }
    let compression = ifd.first(TAG_COMPRESSION).unwrap_or(1.0) as u32;
    let compressed = compression == COMPRESSION_JPEG && bits == 16;
    if compression != 1 && !compressed {
        return Err(DngError::Unsupported(format!("compression {}", compression)));
    }
    // Only the tiles written here: as wide as the image
    let tile_width = ifd.first(TAG_TILE_WIDTH).map(|v| v as u32);
    if tile_width.is_some_and(|t| t != width) || (compressed && tile_width.is_none()) {
        return Err(DngError::Unsupported("image en tuiles".into()));
    }
    let spp = ifd.first(TAG_SAMPLES_PER_PIXEL).unwrap_or(1.0) as u32;
    let planar = ifd.first(TAG_PLANAR_CONFIG).unwrap_or(1.0) as u32;
    if spp != 1 || planar != 1 {
        return Err(DngError::Unsupported(format!("{} échantillons par pixel, configuration {}", spp, planar)));
    }
    let to_u64 = |v: &[f64]| v.iter().map(|&x| x as u64).collect::<Vec<_>>();
    let (offsets, counts) =
        if tile_width.is_some() { (TAG_TILE_OFFSETS, TAG_TILE_BYTE_COUNTS) } else { (TAG_STRIP_OFFSETS, TAG_STRIP_BYTE_COUNTS) };
    let strip_offsets = to_u64(ifd.get(offsets).ok_or_else(|| invalid("StripOffsets absent"))?);
    let strip_byte_counts = to_u64(ifd.get(counts).ok_or_else(|| invalid("StripByteCounts absent"))?);
    let rows_per_strip = if tile_width.is_some() {
        dim(TAG_TILE_LENGTH, "TileLength")?
    } else {
        (ifd.first(TAG_ROWS_PER_STRIP).unwrap_or(height as f64).min(height as f64) as u32).max(1)
    };
    let strips = height.div_ceil(rows_per_strip) as usize;
    if strip_offsets.len() < strips || strip_byte_counts.len() < strips {
        return Err(invalid(format!("{} bandes attendues, {} décrites", strips, strip_offsets.len())));
    }
    let pair = |tag: u16| ifd.get(tag).filter(|v| v.len() >= 2).map(|v| (v[0] as u16, v[1] as u16));
    let cfa_repeat = pair(TAG_CFA_REPEAT_PATTERN_DIM).unwrap_or((2, 2));
    let cfa_pattern = ifd.get(TAG_CFA_PATTERN).map(|v| v.iter().map(|&c| c as u8).collect()).unwrap_or_default();
    Ok(DngInfo {
        width,
        height,
        bits_per_sample: bits,
        black_level: ifd.get(TAG_BLACK_LEVEL).map(|v| v.to_vec()).unwrap_or_default(),
        black_level_repeat: pair(TAG_BLACK_LEVEL_REPEAT_DIM).unwrap_or((1, 1)),
        white_level: ifd.first(TAG_WHITE_LEVEL).map(|v| v as u32),
        cfa_pattern,
        cfa_repeat,
        little_endian,
        compressed,
        rows_per_strip,
        strip_offsets,
        strip_byte_counts,
    })
}

// ─── Writer ─────────────────────────────────────────────────

/// What a RAW developer needs beyond the pixels (IFD0 of a real DNG).
#[derive(Debug, Clone)]
pub struct DngCamera {
    pub make: String,
    pub model: String,
    /// Focal length of the lens and size of a pixel, when known.
    pub focal_mm: Option<f64>,
    pub pixel_um: Option<f64>,
    /// `YYYY:MM:DD HH:MM:SS`, local time.
    pub date_time: String,
    /// Offset of that time from UTC, `+01:00`.
    pub utc_offset: String,
    pub exposure_us: u64,
    pub iso: u32,
    /// XYZ (D65) to camera colours.
    pub color_matrix: [f64; 9],
    /// Camera colours of a neutral grey, green = 1.
    pub neutral: [f64; 3],
}

/// Layout and levels of the raw image.
#[derive(Debug, Clone)]
pub struct DngLayout {
    /// 0 = red, 1 = green, 2 = blue (rpicam-apps: RGGB = [0, 1, 1, 2]).
    pub cfa_pattern: [u8; 4],
    pub black_level: [f64; 4],
    pub white_level: u32,
    pub rows_per_strip: u32,
    pub big_endian: bool,
    /// Lossless compression (`rows_per_strip` is then not used).
    pub compressed: bool,
}

impl Default for DngLayout {
    fn default() -> Self {
        // Values of a 12-bit HQ camera frame: black 4096/65536 × 4096 = 256
        Self { cfa_pattern: [0, 1, 1, 2], black_level: [256.0; 4], white_level: 4095, rows_per_strip: 1, big_endian: false, compressed: false }
    }
}

/// Write a small DNG with the layout of rpicam-apps (thumbnail in IFD0, CFA
/// image in a SubIFD, BlackLevel as RATIONAL). Used by the tests and by the
/// PC mock camera; not meant to produce files for other software.
pub fn write_test_dng<W: Write>(out: &mut W, width: u32, height: u32, pixels: &[u16], opt: &DngLayout) -> std::io::Result<()> {
    write_dng(out, width, height, pixels, opt, None)
}

/// Write a DNG. With `camera`, a complete one, for any RAW developer.
pub fn write_dng<W: Write>(
    out: &mut W,
    width: u32,
    height: u32,
    pixels: &[u16],
    opt: &DngLayout,
    camera: Option<&DngCamera>,
) -> std::io::Result<()> {
    assert_eq!(pixels.len(), (width * height) as usize, "pixel count");
    let be = opt.big_endian;
    let p16 = |v: u16| if be { v.to_be_bytes() } else { v.to_le_bytes() };
    let p32 = |v: u32| if be { v.to_be_bytes() } else { v.to_le_bytes() };

    let (tw, th) = ((width / 16).max(1), (height / 16).max(1));
    // Tiles must be a multiple of 16 wide (TIFF)
    let tiles = (opt.compressed && width.is_multiple_of(16)).then(|| compress_tiles(pixels, width as usize));
    let rps = if tiles.is_some() { TILE_ROWS } else { opt.rows_per_strip.clamp(1, height) };
    let strips = height.div_ceil(rps);

    // File: header | IFD0 | raw IFD | Exif IFD | extra values | thumbnail
    // pixels | raw pixels. Everything that describes the photo comes first:
    // a web page can read it without the whole file.
    let thumb_len = tw * th * 3;
    let raw_len = tiles.as_ref().map_or(width * height * 2, |t| t.iter().map(|t| t.len() as u32).sum());
    let ifd_len = |entries: u32| 2 + entries * 12 + 4;
    let ifd0_entries = if camera.is_some() { 25u32 } else { 11 };
    let raw_entries = if tiles.is_some() { 16u32 } else { 15 };
    let exif_entries = camera.map_or(0u32, |c| 6 + c.focal_mm.is_some() as u32 + 3 * c.pixel_um.is_some() as u32);
    let ifd0_off = 8u32;
    let raw_ifd_off = ifd0_off + ifd_len(ifd0_entries);
    let exif_off = raw_ifd_off + ifd_len(raw_entries);
    let extra_base = exif_off + if camera.is_some() { ifd_len(exif_entries) } else { 0 };
    // Room for the values: two tables of 4 bytes per strip, and the rest
    // (texts, colours, levels) far under 1 KB
    let text_len = camera.map_or(0, |c| c.make.len() + 2 * c.model.len()) as u32;
    let thumb_off = extra_base + strips * 8 + 1024 + text_len.next_multiple_of(2);
    let raw_off = thumb_off + thumb_len;
    let mut extra: Vec<u8> = Vec::new();

    // (tag, type, count, inline bytes or bytes stored after the IFDs)
    type Field = (u16, u16, u32, Vec<u8>);
    let place = |extra: &mut Vec<u8>, f: Field| -> [u8; 12] {
        let (tag, typ, count, data) = f;
        let mut e = [0u8; 12];
        e[..2].copy_from_slice(&p16(tag));
        e[2..4].copy_from_slice(&p16(typ));
        e[4..8].copy_from_slice(&p32(count));
        if data.len() <= 4 {
            e[8..8 + data.len()].copy_from_slice(&data);
        } else {
            if extra.len() % 2 == 1 {
                extra.push(0);
            }
            e[8..12].copy_from_slice(&p32(extra_base + extra.len() as u32));
            extra.extend_from_slice(&data);
        }
        e
    };
    let short = |v: u16| p16(v).to_vec();
    let long = |v: u32| p32(v).to_vec();
    let shorts = |v: &[u16]| v.iter().flat_map(|&x| p16(x)).collect::<Vec<u8>>();
    let longs = |v: &[u32]| v.iter().flat_map(|&x| p32(x)).collect::<Vec<u8>>();

    let mut ifd0: Vec<Field> = vec![
        (TAG_NEW_SUBFILE_TYPE, 4, 1, long(1)),
        (TAG_WIDTH, 4, 1, long(tw)),
        (TAG_HEIGHT, 4, 1, long(th)),
        (TAG_BITS_PER_SAMPLE, 3, 3, shorts(&[8, 8, 8])),
        (TAG_COMPRESSION, 3, 1, short(1)),
        (TAG_PHOTOMETRIC, 3, 1, short(2)),
        (TAG_STRIP_OFFSETS, 4, 1, long(thumb_off)),
        (TAG_SAMPLES_PER_PIXEL, 3, 1, short(3)),
        (TAG_ROWS_PER_STRIP, 4, 1, long(th)),
        (TAG_STRIP_BYTE_COUNTS, 4, 1, long(thumb_len)),
        (TAG_SUB_IFDS, 4, 1, long(raw_ifd_off)),
    ];
    let counts: Vec<u32> = match &tiles {
        Some(t) => t.iter().map(|t| t.len() as u32).collect(),
        None => (0..strips).map(|s| (rps.min(height - s * rps)) * width * 2).collect(),
    };
    let offsets: Vec<u32> = counts.iter().scan(raw_off, |at, n| { let o = *at; *at += n; Some(o) }).collect();
    let rational = |v: f64| {
        let (n, d) = ((v * 1000.0).round() as u32, 1000u32);
        [p32(n), p32(d)].concat()
    };
    let mut exif: Vec<Field> = Vec::new();
    if let Some(c) = camera {
        let ascii = |t: &str| {
            let mut v: Vec<u8> = t.bytes().filter(|b| (32..127).contains(b)).collect();
            v.push(0);
            v
        };
        let text = |tag: u16, t: &str| -> Field { let v = ascii(t); (tag, 2, v.len() as u32, v) };
        let exposure: Field = (TAG_EXPOSURE_TIME, 5, 1, [p32(c.exposure_us.min(u32::MAX as u64) as u32), p32(1_000_000)].concat());
        let iso: Field = (TAG_ISO, 3, 1, short(c.iso.min(65_535) as u16));
        exif.extend([
            exposure.clone(),
            iso.clone(),
            (TAG_EXIF_VERSION, 7, 4, b"0231".to_vec()),
            text(TAG_DATE_TIME_ORIGINAL, &c.date_time),
            text(TAG_OFFSET_TIME, &c.utc_offset),
            text(TAG_OFFSET_TIME_ORIGINAL, &c.utc_offset),
        ]);
        if let Some(mm) = c.focal_mm {
            exif.push((TAG_FOCAL_LENGTH, 5, 1, rational(mm)));
        }
        if let Some(um) = c.pixel_um {
            // Pixels per centimetre
            exif.extend([
                (TAG_FOCAL_PLANE_X_RESOLUTION, 5, 1, rational(10_000.0 / um)),
                (TAG_FOCAL_PLANE_Y_RESOLUTION, 5, 1, rational(10_000.0 / um)),
                (TAG_FOCAL_PLANE_UNIT, 3, 1, short(3)),
            ]);
        }
        let signed = |v: f64| [p32((v * 10_000.0).round() as i32 as u32), p32(10_000)].concat();
        ifd0.extend([
            text(TAG_MAKE, &c.make),
            text(TAG_MODEL, &c.model),
            (TAG_ORIENTATION, 3, 1, short(1)),
            text(TAG_SOFTWARE, &format!("Aurion {}", crate::VERSION)),
            text(TAG_DATE_TIME, &c.date_time),
            exposure,
            iso,
            (TAG_EXIF_IFD, 4, 1, long(exif_off)),
            (TAG_DNG_VERSION, 1, 4, vec![1, 4, 0, 0]),
            (TAG_DNG_BACKWARD_VERSION, 1, 4, vec![1, 1, 0, 0]),
            text(TAG_UNIQUE_CAMERA_MODEL, &c.model),
            (TAG_COLOR_MATRIX_1, 10, 9, c.color_matrix.iter().flat_map(|&v| signed(v)).collect()),
            (TAG_AS_SHOT_NEUTRAL, 5, 3, c.neutral.iter().flat_map(|&v| rational(v)).collect()),
            (TAG_CALIBRATION_ILLUMINANT_1, 3, 1, short(21)), // D65
        ]);
        ifd0.sort_by_key(|f| f.0); // TIFF: tags in ascending order
    }
    let mut raw: Vec<Field> = vec![
        (TAG_NEW_SUBFILE_TYPE, 4, 1, long(0)),
        (TAG_WIDTH, 4, 1, long(width)),
        (TAG_HEIGHT, 4, 1, long(height)),
        (TAG_BITS_PER_SAMPLE, 3, 1, short(16)),
        (TAG_COMPRESSION, 3, 1, short(1)),
        (TAG_PHOTOMETRIC, 3, 1, short(PHOTOMETRIC_CFA as u16)),
        (TAG_STRIP_OFFSETS, 4, strips, longs(&offsets)),
        (TAG_SAMPLES_PER_PIXEL, 3, 1, short(1)),
        (TAG_ROWS_PER_STRIP, 4, 1, long(rps)),
        (TAG_STRIP_BYTE_COUNTS, 4, strips, longs(&counts)),
        (TAG_CFA_REPEAT_PATTERN_DIM, 3, 2, shorts(&[2, 2])),
        (TAG_CFA_PATTERN, 1, 4, opt.cfa_pattern.to_vec()),
        (TAG_BLACK_LEVEL_REPEAT_DIM, 3, 2, shorts(&[2, 2])),
        (TAG_BLACK_LEVEL, 5, 4, opt.black_level.iter().flat_map(|&b| rational(b)).collect()),
        (TAG_WHITE_LEVEL, 4, 1, long(opt.white_level)),
    ];
    if tiles.is_some() {
        raw.retain(|f| ![TAG_COMPRESSION, TAG_STRIP_OFFSETS, TAG_ROWS_PER_STRIP, TAG_STRIP_BYTE_COUNTS].contains(&f.0));
        raw.extend([
            (TAG_COMPRESSION, 3, 1, short(COMPRESSION_JPEG as u16)),
            (TAG_TILE_WIDTH, 4, 1, long(width)),
            (TAG_TILE_LENGTH, 4, 1, long(rps)),
            (TAG_TILE_OFFSETS, 4, strips, longs(&offsets)),
            (TAG_TILE_BYTE_COUNTS, 4, strips, longs(&counts)),
        ]);
        raw.sort_by_key(|f| f.0);
    }
    debug_assert_eq!(ifd0.len() as u32, ifd0_entries);
    debug_assert_eq!(raw.len() as u32, raw_entries);
    debug_assert_eq!(exif.len() as u32, exif_entries);

    let mut ifd_bytes = Vec::new();
    for fields in [ifd0, raw, exif] {
        if fields.is_empty() {
            continue;
        }
        ifd_bytes.extend_from_slice(&p16(fields.len() as u16));
        for f in fields {
            let e = place(&mut extra, f);
            ifd_bytes.extend_from_slice(&e);
        }
        ifd_bytes.extend_from_slice(&p32(0)); // no next directory
    }

    out.write_all(if be { b"MM\0*" } else { b"II*\0" })?;
    out.write_all(&p32(ifd0_off))?;
    out.write_all(&ifd_bytes)?;
    let room = (thumb_off - extra_base) as usize;
    if extra.len() > room {
        return Err(std::io::Error::other("DNG : description trop longue"));
    }
    extra.resize(room, 0);
    out.write_all(&extra)?;
    // Greyscale thumbnail, like rpicam-apps
    let mut thumb = Vec::with_capacity(thumb_len as usize);
    for y in 0..th {
        for x in 0..tw {
            let v = pixels[((y * 16).min(height - 1) * width + (x * 16).min(width - 1)) as usize];
            let g = (v as u32 * 255 / opt.white_level.max(1)).min(255) as u8;
            thumb.extend_from_slice(&[g, g, g]);
        }
    }
    out.write_all(&thumb)?;
    if let Some(tiles) = tiles {
        for t in tiles {
            out.write_all(&t)?;
        }
    } else {
        let mut raw_bytes = Vec::with_capacity(raw_len as usize);
        for &v in pixels {
            raw_bytes.extend_from_slice(&p16(v));
        }
        out.write_all(&raw_bytes)?;
    }
    Ok(())
}

/// The tiles of an image, the last one filled up to [`TILE_ROWS`]. Up to 4
/// threads.
fn compress_tiles(pixels: &[u16], width: usize) -> Vec<Vec<u8>> {
    let size = width * TILE_ROWS as usize;
    let parts: Vec<&[u16]> = pixels.chunks(size).collect();
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(4);
    let one = |part: &[u16]| {
        if part.len() == size {
            return ljpeg::encode(part, width);
        }
        let mut full = part.to_vec();
        full.resize(size, part[0]);
        ljpeg::encode(&full, width)
    };
    std::thread::scope(|s| {
        let work: Vec<_> = parts
            .chunks(parts.len().div_ceil(threads).max(1))
            .map(|group| s.spawn(move || group.iter().map(|p| one(p)).collect::<Vec<_>>()))
            .collect();
        work.into_iter().flat_map(|w| w.join().expect("compression")).collect()
    })
}

/// First directory of a DNG, and its EXIF directory.
fn photo_tags(r: &mut (impl Read + Seek)) -> Option<(Ifd, Option<Ifd>)> {
    let mut head = [0; 8];
    r.read_exact(&mut head).ok()?;
    let le = &head[..2] == b"II";
    let at = [head[4], head[5], head[6], head[7]];
    let first = if le { u32::from_le_bytes(at) } else { u32::from_be_bytes(at) };
    let mut tiff = Tiff { r, le };
    let ifd = tiff.read_ifd(first).ok()?;
    let exif = ifd.first(TAG_EXIF_IFD).and_then(|o| tiff.read_ifd(o as u32).ok());
    Some((ifd, exif))
}

/// ISO and exposure (µs) written in a DNG, in its first directory or in its
/// EXIF directory.
pub fn exposure_settings(path: &Path) -> Option<(u32, u64)> {
    let (ifd, exif) = photo_tags(&mut BufReader::new(File::open(path).ok()?))?;
    let get = |tag| ifd.first(tag).or_else(|| exif.as_ref()?.first(tag)).filter(|v| *v > 0.0);
    Some((get(TAG_ISO)? as u32, (get(TAG_EXPOSURE_TIME)? * 1e6).round() as u64))
}

/// What a white light gives in red, green and blue (`AsShotNeutral`).
pub fn as_shot_neutral(path: &Path) -> Option<[f64; 3]> {
    let (ifd, _) = photo_tags(&mut BufReader::new(File::open(path).ok()?))?;
    let v: [f64; 3] = ifd.entries.iter().find(|e| e.tag == TAG_AS_SHOT_NEUTRAL)?.values.as_slice().try_into().ok()?;
    v.iter().all(|n| (0.01..=100.0).contains(n)).then_some(v)
}

/// `ColorMatrix1` (XYZ to camera), row by row.
pub fn color_matrix(path: &Path) -> Option<[f64; 9]> {
    let (ifd, _) = photo_tags(&mut BufReader::new(File::open(path).ok()?))?;
    ifd.get(TAG_COLOR_MATRIX_1)?.try_into().ok()
}

/// What a DNG says of the lens and of the sensor behind it.
#[derive(Debug, Clone, PartialEq)]
pub struct LensSettings {
    pub focal_mm: Option<f64>,
    pub pixel_um: Option<f64>,
    /// Name of the camera, empty when unknown.
    pub model: String,
}

pub fn lens_settings(path: &Path) -> Option<LensSettings> {
    let mut r = BufReader::new(File::open(path).ok()?);
    let (_, exif) = photo_tags(&mut r)?;
    let get = |tag| exif.as_ref()?.first(tag).filter(|v| v.is_finite() && *v > 0.0);
    // Lengths of the units of TIFF (inch, centimetre) and of EXIF (mm, µm)
    let unit_um = match get(TAG_FOCAL_PLANE_UNIT).unwrap_or(2.0) as u32 {
        3 => 10_000.0,
        4 => 1_000.0,
        5 => 1.0,
        _ => 25_400.0,
    };
    Some(LensSettings {
        focal_mm: get(TAG_FOCAL_LENGTH),
        pixel_um: get(TAG_FOCAL_PLANE_X_RESOLUTION).map(|v| unit_um / v),
        model: camera_model(&mut r).unwrap_or_default(),
    })
}

/// Program that wrote the file (`Software`).
pub fn software(path: &Path) -> Option<String> {
    text(&mut BufReader::new(File::open(path).ok()?), TAG_SOFTWARE)
}

/// Write `Software`: the first directory is written again at the end of the
/// file, everything else stays in place.
pub fn set_software(path: &Path, value: &str) -> Result<(), DngError> {
    let mut file = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
    let mut order = [0; 2];
    file.read_exact(&mut order)?;
    let le = &order == b"II";
    let (b16, b32) = (|v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() }, |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() });
    file.seek(SeekFrom::Start(4))?;
    let first = Tiff { r: &mut file, le }.u32()?;
    file.seek(SeekFrom::Start(first as u64))?;
    let n = Tiff { r: &mut file, le }.u16()? as usize;
    let mut old = vec![0u8; n * 12 + 4];
    file.read_exact(&mut old)?;
    let (old, next) = old.split_at(n * 12);

    let mut text = value.as_bytes().to_vec();
    text.push(0);
    // At least 5 bytes, so that the value is an offset; even, as TIFF asks
    while text.len() < 6 || !text.len().is_multiple_of(2) {
        text.push(0);
    }
    let end = file.seek(SeekFrom::End(0))?;
    let at = end + end % 2;
    let ifd_at = u32::try_from(at + text.len() as u64).map_err(|_| invalid("fichier trop grand"))?;
    let entry = [&b16(TAG_SOFTWARE)[..], &b16(2), &b32(text.len() as u32), &b32(at as u32)].concat();
    let tag = |e: &[u8]| if le { u16::from_le_bytes([e[0], e[1]]) } else { u16::from_be_bytes([e[0], e[1]]) };
    let mut entries: Vec<&[u8]> = old.as_chunks::<12>().0.iter().map(|e| &e[..]).filter(|e| tag(e) != TAG_SOFTWARE).collect();
    entries.insert(entries.partition_point(|e| tag(e) < TAG_SOFTWARE), &entry);
    let mut tail = vec![0u8; (end % 2) as usize];
    tail.extend(text);
    tail.extend(b16(entries.len() as u16));
    tail.extend(entries.concat());
    tail.extend(next);
    file.write_all(&tail)?;
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&b32(ifd_at))?;
    Ok(())
}

/// `Model` of the first directory.
fn camera_model(r: &mut (impl Read + Seek)) -> Option<String> {
    text(r, TAG_MODEL)
}

/// A text of the first directory (not kept by [`Tiff::read_ifd`]).
fn text(r: &mut (impl Read + Seek), wanted: u16) -> Option<String> {
    r.seek(SeekFrom::Start(0)).ok()?;
    let mut head = [0; 8];
    r.read_exact(&mut head).ok()?;
    let mut t = Tiff { le: &head[..2] == b"II", r };
    t.r.seek(SeekFrom::Start(4)).ok()?;
    let first = t.u32().ok()?;
    t.r.seek(SeekFrom::Start(first as u64)).ok()?;
    for _ in 0..t.u16().ok()? {
        let (tag, _, count, at) = (t.u16().ok()?, t.u16().ok()?, t.u32().ok()?, t.u32().ok()?);
        if tag == wanted && (5..256).contains(&count) {
            t.r.seek(SeekFrom::Start(at as u64)).ok()?;
            let mut text = vec![0; count as usize];
            t.r.read_exact(&mut text).ok()?;
            return Some(String::from_utf8_lossy(&text).trim_end_matches('\0').trim().to_string());
        }
    }
    None
}

/// Copy a DNG so that [`DngInfo::write_rows`] can change its rows. Same
/// tags; a compressed one (always written by [`write_dng`]) becomes
/// uncompressed. Returns the description of the copy.
pub fn copy_editable(from: &Path, to: &Path) -> Result<DngInfo, DngError> {
    let mut r = DngReader::open(from)?;
    if !r.info.compressed {
        std::fs::copy(from, to)?;
        return Ok(r.info);
    }
    let (w, h, rows) = (r.info.width as usize, r.info.height, r.info.rows_per_strip);
    // The raw data end the file: only their description changes before them
    let start = r.info.strip_offsets[0];
    let tiles = r.info.strip_offsets.len() as u32;
    let tile_bytes = r.info.row_bytes() as u32 * rows;
    let mut head = Vec::new();
    File::open(from)?.take(start).read_to_end(&mut head)?;
    let get = |head: &[u8], at: usize, n: usize| -> Result<u32, DngError> {
        let b = head.get(at..at + n).ok_or_else(|| invalid("répertoire après l'image"))?;
        Ok(b.iter().rev().fold(0, |v, &b| (v << 8) | b as u32))
    };
    let place = |head: &mut [u8], at: usize, v: u32| -> Result<(), DngError> {
        head.get_mut(at..at + 4).ok_or_else(|| invalid("valeurs après l'image"))?.copy_from_slice(&v.to_le_bytes());
        Ok(())
    };
    let ifd0 = get(&head, 4, 4)? as usize;
    let entry = |head: &[u8], ifd: usize, tag: u16| -> Result<usize, DngError> {
        for i in 0..get(head, ifd, 2)? as usize {
            let e = ifd + 2 + i * 12;
            if get(head, e, 2)? as u16 == tag {
                return Ok(e);
            }
        }
        Err(invalid(format!("balise {tag} absente")))
    };
    let raw = entry(&head, ifd0, TAG_SUB_IFDS)?;
    let raw = get(&head, raw + 8, 4)? as usize;
    let e = entry(&head, raw, TAG_COMPRESSION)?;
    place(&mut head, e + 8, 1)?;
    for tag in [TAG_TILE_OFFSETS, TAG_TILE_BYTE_COUNTS] {
        let e = entry(&head, raw, tag)?;
        let values = if tiles == 1 { e + 8 } else { get(&head, e + 8, 4)? as usize };
        for k in 0..tiles {
            let v = if tag == TAG_TILE_OFFSETS { start as u32 + k * tile_bytes } else { tile_bytes };
            place(&mut head, values + k as usize * 4, v)?;
        }
    }
    let mut out = std::io::BufWriter::with_capacity(1 << 20, File::create(to)?);
    out.write_all(&head)?;
    let mut row = vec![0u16; w];
    for y in 0..tiles * rows {
        if y < h {
            r.read_rows(y, 1, &mut row)?;
        }
        row.iter().try_for_each(|v| out.write_all(&v.to_le_bytes()))?;
    }
    out.flush()?;
    drop(out);
    Ok(DngReader::open(to)?.info)
}

/// Multiply the black and white levels of an uncompressed 16-bit DNG, so that
/// its new pixels keep the fractions of a level gained by averaging photos.
/// Returns the factor, by which the pixels have to be multiplied: 1 (file
/// unchanged) where the levels leave no room or cannot be rewritten.
pub fn finer_levels(path: &Path) -> Result<u32, DngError> {
    let mut file = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
    let info = DngReader::new(BufReader::new(&file))?.info;
    let white = info.white_level.unwrap_or(0);
    let k = (u16::MAX as u32 / white.max(1)).min(16);
    if k < 2 || info.bits_per_sample != 16 || info.compressed {
        return Ok(1);
    }
    let Some(fields) = level_fields(&mut file, info.little_endian) else { return Ok(1) };
    let le = info.little_endian;
    for (at, short) in fields {
        let mut b = [0u8; 4];
        let b = if short { &mut b[..2] } else { &mut b[..] };
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(b)?;
        let byte = |v: u32, &x: &u8| (v << 8) | x as u32;
        let v = if le { b.iter().rev().fold(0, byte) } else { b.iter().fold(0, byte) };
        let v = v.checked_mul(k).filter(|v| !short || *v <= u16::MAX as u32).ok_or_else(|| invalid("niveau de noir incohérent"))?;
        let bytes = if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let new = if le { &bytes[..b.len()] } else { &bytes[4 - b.len()..] };
        file.seek(SeekFrom::Start(at))?;
        file.write_all(new)?;
    }
    Ok(k)
}

/// Where the black and white levels of the raw image are written: position,
/// and true for two bytes (else four: whole number, or top of a fraction).
fn level_fields(file: &mut File, le: bool) -> Option<Vec<(u64, bool)>> {
    let mut t = Tiff { r: file, le };
    t.r.seek(SeekFrom::Start(4)).ok()?;
    let first = t.u32().ok()?;
    let subs = t.read_ifd(first).ok()?.entries.into_iter().find(|e| e.tag == TAG_SUB_IFDS).map_or(vec![], |e| e.values);
    for ifd in std::iter::once(first).chain(subs.into_iter().take(MAX_IFDS).map(|v| v as u32)) {
        t.r.seek(SeekFrom::Start(ifd as u64)).ok()?;
        let n = t.u16().ok()?;
        let mut found = Vec::new();
        let mut white = false;
        for i in 0..n as u64 {
            let at = ifd as u64 + 2 + i * 12;
            t.r.seek(SeekFrom::Start(at)).ok()?;
            let (tag, kind, count) = (t.u16().ok()?, t.u16().ok()?, t.u32().ok()?);
            if tag != TAG_BLACK_LEVEL && tag != TAG_WHITE_LEVEL {
                continue;
            }
            white |= tag == TAG_WHITE_LEVEL;
            let size = match kind {
                3 => 2,
                4 => 4,
                5 => 8,
                _ => return None,
            };
            let start = if size * count as u64 <= 4 { at + 8 } else { t.u32().ok()? as u64 };
            found.extend((0..count.min(64) as u64).map(|k| (start + k * size, kind == 3)));
        }
        if white {
            return Some(found);
        }
    }
    None
}

/// [`write_test_dng`] into a byte vector.
pub fn test_dng_bytes(width: u32, height: u32, pixels: &[u16], opt: &DngLayout) -> Vec<u8> {
    let mut v = Vec::new();
    write_test_dng(&mut v, width, height, pixels, opt).expect("write to memory");
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn ramp(w: u32, h: u32) -> Vec<u16> {
        (0..w * h).map(|i| (i * 7 % 4096) as u16).collect()
    }

    #[test]
    fn reads_back_the_rpicam_layout() {
        let (w, h) = (64, 48);
        let px = ramp(w, h);
        for big_endian in [false, true] {
            for rps in [1, 5, 48] {
                let opt = DngLayout { rows_per_strip: rps, big_endian, ..Default::default() };
                let mut r = DngReader::new(Cursor::new(test_dng_bytes(w, h, &px, &opt))).unwrap();
                let info = r.info().clone();
                assert_eq!((info.width, info.height, info.bits_per_sample), (w, h, 16));
                assert_eq!(info.white_level, Some(4095));
                assert_eq!(info.black_level, vec![256.0; 4]);
                assert_eq!(info.black_level_repeat, (2, 2));
                assert_eq!(info.bayer_pattern().as_deref(), Some("RGGB"));
                let mut all = vec![0u16; (w * h) as usize];
                r.read_rows(0, h, &mut all).unwrap();
                assert_eq!(all, px, "rps {} be {}", rps, big_endian);
                // A band in the middle, crossing strip boundaries
                let mut band = vec![0u16; (w * 7) as usize];
                r.read_rows(13, 7, &mut band).unwrap();
                assert_eq!(band, px[(13 * w) as usize..(20 * w) as usize]);
            }
        }
    }

    #[test]
    fn other_bayer_orders() {
        let px = vec![0u16; 16 * 16];
        for (pat, name) in [([2, 1, 1, 0], "BGGR"), ([1, 0, 2, 1], "GRBG"), ([1, 2, 0, 1], "GBRG")] {
            let opt = DngLayout { cfa_pattern: pat, ..Default::default() };
            let r = DngReader::new(Cursor::new(test_dng_bytes(16, 16, &px, &opt))).unwrap();
            assert_eq!(r.info().bayer_pattern().as_deref(), Some(name));
        }
    }

    #[test]
    fn compressed_without_any_loss() {
        let dir = tempfile::tempdir().unwrap();
        for (w, h) in [(64, 48), (64, 256), (4144, 600)] {
            let px: Vec<u16> = (0..w * h).map(|i| 800 + (i % 9973 * 7919 % 97) as u16 + (i / w) as u16).collect();
            let camera = DngCamera {
                make: "ZWO".into(), model: "ZWO ASI294MC".into(), date_time: "2027:03:20 23:00:00".into(), utc_offset: "+01:00".into(),
                exposure_us: 8_000_000, iso: 800, color_matrix: [0.5; 9], neutral: [0.6, 1.0, 0.5],
                focal_mm: (h != 48).then_some(7.5), pixel_um: Some(4.63),
            };
            let opt = DngLayout { white_level: 16_383, black_level: [800.0; 4], compressed: true, ..Default::default() };
            let mut small = Vec::new();
            write_dng(&mut small, w, h, &px, &opt, Some(&camera)).unwrap();
            let mut r = DngReader::new(Cursor::new(&small)).unwrap();
            let mut got = vec![0; px.len()];
            r.read_rows(0, h, &mut got).unwrap();
            assert!(got == px, "{}x{}", w, h);
            // The description is before the pixels: 192 KB are enough to
            // know the camera and the date of a photo
            let text = |t: &[u8]| small.windows(t.len()).position(|w| w == t);
            for t in [&b"ZWO ASI294MC\0"[..], b"2027:03:20 23:00:00\0", b"+01:00\0"] {
                assert!(text(t).unwrap() < 8_192, "{:?}", t);
            }
            // Any row, in any order
            let mut row = vec![0; w as usize];
            for y in [h - 1, 0, h / 2] {
                r.read_rows(y, 1, &mut row).unwrap();
                assert_eq!(row, px[(y * w) as usize..((y + 1) * w) as usize]);
            }
            assert!(r.info().write_rows(&mut Cursor::new(Vec::new()), 0, &row).is_err());

            // The copy to change: same image, same tags, rows that can be written
            let (a, b) = (dir.path().join("a.dng"), dir.path().join("b.dng"));
            std::fs::write(&a, &small).unwrap();
            assert_eq!(exposure_settings(&a), Some((800, 8_000_000)));
            let info = copy_editable(&a, &b).unwrap();
            for path in [&a, &b] {
                let lens = lens_settings(path).unwrap();
                assert_eq!((lens.focal_mm, lens.model.as_str()), ((h != 48).then_some(7.5), "ZWO ASI294MC"));
                assert!((lens.pixel_um.unwrap() - 4.63).abs() < 1e-4, "{:?}", lens);
            }
            let mut file = std::fs::OpenOptions::new().write(true).open(&b).unwrap();
            info.write_rows(&mut file, 5, &vec![1234; w as usize]).unwrap();
            let mut r = DngReader::open(&b).unwrap();
            r.read_rows(0, h, &mut got).unwrap();
            let mut want = px.clone();
            want[(5 * w) as usize..(6 * w) as usize].fill(1234);
            assert!(got == want);
            let i = r.info();
            assert_eq!((i.width, i.height, i.white_level, &i.black_level[..]), (w, h, Some(16_383), &[800.0; 4][..]));
            assert_eq!(i.cfa_pattern, [0, 1, 1, 2]);
        }
        // Width that cannot be a tile: not compressed, still readable
        let px = ramp(40, 20);
        let odd = test_dng_bytes(40, 20, &px, &DngLayout { compressed: true, ..Default::default() });
        assert!(!DngReader::new(Cursor::new(odd)).unwrap().info().compressed);
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        assert!(matches!(DngReader::new(Cursor::new(b"DNG".to_vec())), Err(DngError::Io(_))));
        assert!(matches!(DngReader::new(Cursor::new(b"GIF89a-not-a-tiff".to_vec())), Err(DngError::Invalid(_))));
        // A TIFF without CFA image (an ordinary RGB TIFF)
        let mut rgb_only = test_dng_bytes(32, 32, &vec![0; 1024], &DngLayout::default());
        // Point IFD0's SubIFDs entry to nothing: only the RGB thumbnail stays
        let ifd0_off = u32::from_le_bytes(rgb_only[4..8].try_into().unwrap()) as usize;
        let last_entry = ifd0_off + 2 + 10 * 12;
        rgb_only[last_entry + 8..last_entry + 12].copy_from_slice(&0u32.to_le_bytes());
        assert!(matches!(DngReader::new(Cursor::new(rgb_only)), Err(DngError::Invalid(_))));
        // Truncated pixel data
        let full = test_dng_bytes(32, 32, &vec![1; 1024], &DngLayout::default());
        let mut r = DngReader::new(Cursor::new(full)).unwrap();
        let mut out = vec![0u16; 32 * 4];
        assert!(r.read_rows(30, 4, &mut out).is_err(), "rows past the end");
        assert!(r.read_rows(0, 4, &mut out[..10]).is_err(), "buffer too small");
    }
}
