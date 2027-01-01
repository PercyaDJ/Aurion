//! The nights found in a folder: a USB key, a copy of it, or a project of the
//! NAS that already holds photos sent from the iPad.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use crate::core::layout::{self, CLEAN_DIR, CLEAN_TAG, COMPUTER_DIR, COMPUTER_TAG, FOREGROUND_DIR, THUMBS_DIR, WATCH_DIR};
use crate::core::raw_merge::cleaned_force;
use crate::studio::nas::{FINAL, LIGHTROOM, ORIGINALS};

#[derive(Debug, Clone, PartialEq)]
pub struct Raw {
    pub name: String,
    /// The original, as the camera wrote it.
    pub original: PathBuf,
    pub aurora: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Night {
    /// Date of the evening, `2027-03-20`.
    pub date: String,
    /// In the order they were taken.
    pub raws: Vec<Raw>,
    pub jpegs: Vec<PathBuf>,
}

impl Night {
    pub fn auroras(&self) -> usize {
        self.raws.iter().filter(|r| r.aurora).count()
    }
}

/// From noon to noon: a night has the date of its evening (as in labo-photo).
fn night_of(name: &str) -> Option<String> {
    let t = layout::parse_image_timestamp(name)?;
    Some(t.checked_sub(jiff::ToSpan::hours(12)).ok()?.strftime("%Y-%m-%d").to_string())
}

pub fn is_aurora(name: &str) -> bool {
    name.to_ascii_uppercase().contains("_AURORA")
}

/// Folders without any photo to clean.
fn skipped(name: &str) -> bool {
    let lower = name.to_lowercase();
    name.starts_with(['.', '$', '@', '#'])
        || [CLEAN_DIR, COMPUTER_DIR, FOREGROUND_DIR, THUMBS_DIR, WATCH_DIR, LIGHTROOM, FINAL, "darks", "System Volume Information", "lost+found"].iter().any(|d| d.to_lowercase() == lower)
}

/// Every night under `root`, oldest first. Links are not followed. A folder
/// that cannot be read is an error: never half a night taken for a whole one.
pub fn find(root: &Path) -> Result<Vec<Night>, String> {
    let (mut raws, mut jpegs): (HashMap<String, PathBuf>, BTreeMap<String, PathBuf>) = Default::default();
    let mut kept = HashMap::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let unreadable = |e: std::io::Error| format!("Dossier illisible : {} ({e})", dir.display());
        let originals = dir.file_name().is_some_and(|n| n == ORIGINALS);
        for e in std::fs::read_dir(&dir).map_err(unreadable)? {
            let e = e.map_err(unreadable)?;
            let (kind, name) = (e.file_type().map_err(unreadable)?, e.file_name().to_string_lossy().into_owned());
            if kind.is_dir() {
                if !skipped(&name) {
                    todo.push(e.path());
                }
            } else if !kind.is_file() || night_of(&name).is_none() || name.contains(CLEAN_TAG) || name.contains(COMPUTER_TAG) {
                continue;
            } else if name.to_lowercase().ends_with(".dng") {
                if originals { &mut kept } else { &mut raws }.insert(name, e.path());
            } else if name.to_lowercase().ends_with(".jpg") {
                jpegs.insert(name, e.path());
            }
        }
    }
    let mut nights: BTreeMap<String, Night> = BTreeMap::new();
    // An original put aside is the one to read: its clean version took its place
    raws.extend(kept);
    let mut raws: Vec<_> = raws.into_iter().collect();
    raws.sort();
    for (name, original) in raws {
        // A clean photo whose original is not here cannot be cleaned again
        if !original.parent().is_some_and(|p| p.ends_with(ORIGINALS)) && cleaned_force(&original).is_some() {
            continue;
        }
        let date = night_of(&name).unwrap_or_default();
        nights.entry(date).or_default().raws.push(Raw { aurora: is_aurora(&name), name, original });
    }
    for (name, path) in jpegs {
        nights.entry(night_of(&name).unwrap_or_default()).or_default().jpegs.push(path);
    }
    Ok(nights.into_iter().map(|(date, n)| Night { date, ..n }).collect())
}

/// Master darks of the key a photo comes from, when it is there.
pub fn darks_of(photo: &Path) -> Option<PathBuf> {
    photo.ancestors().skip(1).take(5).map(|d| d.join("darks/master")).find(|d| d.is_dir())
}

const MONTHS: [&str; 12] = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];

/// « Nuit du 20 mars 2027 ».
pub fn title(date: &str) -> String {
    let mut p = date.split('-').map(|v| v.parse::<usize>().unwrap_or(0));
    let (y, m, d) = (p.next().unwrap_or(0), p.next().unwrap_or(0), p.next().unwrap_or(0));
    let month = MONTHS.get(m.wrapping_sub(1)).copied().unwrap_or("?");
    format!("Nuit du {} {month} {y}", if d == 1 { "1er".into() } else { d.to_string() })
}

/// Folder of a month, as labo-photo names it: « 03 - Mars ».
pub fn month_folder(month: usize) -> String {
    let name = MONTHS[(month - 1).min(11)];
    let mut c = name.chars();
    format!("{month:02} - {}{}", c.next().map(|f| f.to_uppercase().to_string()).unwrap_or_default(), c.as_str())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::core::dng::{write_dng, DngCamera, DngLayout};

    pub const W: u32 = 64;
    pub const H: u32 = 48;

    pub fn write_raw(path: &Path, seed: u64) {
        let mut rng = crate::core::denoise::XorShift::new(seed);
        let px: Vec<u16> = (0..W * H).map(|_| (356.0 + 10.0 * rng.gaussian()).round() as u16).collect();
        let camera = DngCamera { make: "ZWO".into(), model: "ASI294MC".into(), date_time: "2027:03:20 21:30:00".into(), utc_offset: "+01:00".into(), exposure_us: 4_000_000, iso: 800, color_matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], neutral: [0.5, 1.0, 0.6], focal_mm: None, pixel_um: None };
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        write_dng(&mut std::fs::File::create(path).unwrap(), W, H, &px, &DngLayout::default(), Some(&camera)).unwrap();
    }

    /// Key of the camera: one night across midnight, auroras n° 1 and 2.
    pub fn key(root: &Path) -> PathBuf {
        let night = root.join("sessions/2027-03-20_21-00");
        for (n, t) in ["20270320_235940", "20270320_235952", "20270321_000004", "20270321_000016"].iter().enumerate() {
            let tag = if n == 1 || n == 2 { "_AURORA" } else { "" };
            write_raw(&night.join(format!("RAW/aurora_{t}_{n:05}{tag}.dng")), n as u64 + 1);
            let jpg = night.join(format!("JPG/aurora_{t}_{n:05}{tag}.jpg"));
            std::fs::create_dir_all(jpg.parent().unwrap()).unwrap();
            std::fs::write(jpg, format!("jpeg {n}")).unwrap();
        }
        for other in ["thumbs/aurora_20270320_235940_00000.jpg", "PROPRE/aurora_20270320_235940_00000_PROPRE9.dng", "PREMIER_PLAN/premier_plan_20270320_231500.dng"] {
            std::fs::create_dir_all(night.join(other).parent().unwrap()).unwrap();
            std::fs::write(night.join(other), b"x").unwrap();
        }
        night
    }

    #[test]
    fn a_key_gives_its_nights_with_their_auroras() {
        let t = tempfile::tempdir().unwrap();
        key(t.path());
        let found = find(t.path()).unwrap();
        assert_eq!(found.len(), 1, "one night across midnight");
        let n = &found[0];
        assert_eq!((n.date.as_str(), n.raws.len(), n.auroras(), n.jpegs.len()), ("2027-03-20", 4, 2, 4));
        assert!(n.raws.windows(2).all(|w| w[0].name < w[1].name));
        assert!(find(&t.path().join("nowhere")).is_err());
    }

    #[test]
    fn darks_are_found_from_the_photo() {
        let t = tempfile::tempdir().unwrap();
        let photo = key(t.path()).join("RAW/a.dng");
        assert_eq!(darks_of(&photo), None);
        std::fs::create_dir_all(t.path().join("darks/master")).unwrap();
        assert_eq!(darks_of(&photo), Some(t.path().join("darks/master")));
    }

    #[test]
    fn names_in_french() {
        assert_eq!(title("2027-03-20"), "Nuit du 20 mars 2027");
        assert_eq!(title("2027-08-01"), "Nuit du 1er août 2027");
        assert_eq!(month_folder(3), "03 - Mars");
        assert_eq!(month_folder(12), "12 - Décembre");
    }
}
