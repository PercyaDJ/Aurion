//! The NAS as labo-photo reads it: `2027/03 - Mars/<projet>/01_Aurion/...`.
//!
//! A clean photo takes the name and the place of its original, so that what
//! was done in labo-photo (stars, selection, `.xmp`) stays attached to it. The
//! original goes to `01_Aurion/Originaux Aurion`, which labo-photo does not show.
//! Every copy is read again and compared before anything is replaced.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::core::raw_merge::cleaned_force;
use crate::studio::nights::month_folder;

pub const AURION: &str = "01_Aurion";
pub const ORIGINALS: &str = "Originaux Aurion";
/// Folders of labo-photo that hold no photo to clean.
pub const LIGHTROOM: &str = "Débruité pour Lightroom";
pub const FINAL: &str = "04_Final";

pub fn year_of(name: &str) -> Option<u32> {
    name.parse().ok().filter(|y| name.len() == 4 && (1990..2200).contains(y))
}

/// « 03 - Mars », « 3 - mars ».
pub fn month_of(name: &str) -> Option<u32> {
    let (n, _) = name.split_once('-')?;
    n.trim().parse().ok().filter(|m| (1..=12).contains(m))
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Project {
    pub path: PathBuf,
    pub name: String,
    /// « 2027/03 - Mars ».
    pub month: String,
    /// Already holds photos of the camera.
    pub aurion: bool,
}

fn folders(dir: &Path) -> Result<Vec<String>, String> {
    let fail = |e: std::io::Error| format!("NAS illisible : {} ({e})", dir.display());
    let mut v = Vec::new();
    for e in std::fs::read_dir(dir).map_err(fail)? {
        let e = e.map_err(fail)?;
        let name = e.file_name().to_string_lossy().into_owned();
        if e.file_type().map_err(fail)?.is_dir() && !name.starts_with(['.', '@', '#', '$']) {
            v.push(name);
        }
    }
    v.sort();
    Ok(v)
}

/// Projects of the NAS, most recent month first.
pub fn projects(nas: &Path) -> Result<Vec<Project>, String> {
    let mut found = Vec::new();
    for year in folders(nas)?.iter().rev().filter(|n| year_of(n).is_some()) {
        for month in folders(&nas.join(year))?.iter().rev().filter(|n| month_of(n).is_some()) {
            let dir = nas.join(year).join(month);
            for name in folders(&dir)? {
                let path = dir.join(&name);
                found.push(Project { aurion: path.join(AURION).is_dir(), path, name, month: format!("{year}/{month}") });
            }
        }
    }
    Ok(found)
}

/// Where a new project goes. `date`: `2027-03-20`.
pub fn new_project(nas: &Path, date: &str, name: &str) -> Result<PathBuf, String> {
    let name = name.trim().trim_end_matches('.');
    if name.is_empty() || name.len() > 120 || name.starts_with('.') || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || name.chars().any(char::is_control) {
        return Err("Nom de projet refusé : évitez / \\ : * ? \" < > |".into());
    }
    let (year, month) = (date.get(..4).unwrap_or_default(), date.get(5..7).and_then(|m| m.parse::<usize>().ok()).filter(|m| (1..=12).contains(m)).ok_or("date inconnue")?);
    let dir = nas.join(year);
    // The month may be written otherwise by hand (« 03 - mars »)
    let existing = if dir.is_dir() { folders(&dir)?.into_iter().find(|n| month_of(n) == Some(month as u32)) } else { None };
    let path = dir.join(existing.unwrap_or_else(|| month_folder(month))).join(name);
    if path.exists() {
        return Err(format!("Le projet « {name} » existe déjà : choisissez-le dans la liste."));
    }
    Ok(path)
}

/// Whether two files hold the same thing.
fn same(a: &Path, b: &Path) -> std::io::Result<bool> {
    Ok(std::fs::metadata(a)?.len() == std::fs::metadata(b)?.len() && digest(a)? == digest(b)?)
}

fn digest(path: &Path) -> std::io::Result<[u8; 32]> {
    let (mut f, mut h, mut buf) = (File::open(path)?, Sha256::new(), vec![0; 1 << 20]);
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(h.finalize().into()),
            n => h.update(&buf[..n]),
        }
    }
}

/// Copy beside `to`, read again and compared. The name starts with a dot:
/// labo-photo does not see it.
fn copy_beside(from: &Path, to: &Path) -> Result<PathBuf, String> {
    let part = to.with_file_name(format!(".{}.part", to.file_name().unwrap_or_default().to_string_lossy()));
    let done = (|| -> std::io::Result<bool> {
        std::fs::create_dir_all(to.parent().unwrap_or(Path::new(".")))?;
        let (mut src, mut dst) = (File::open(from)?, File::create(&part)?);
        let (mut h, mut buf) = (Sha256::new(), vec![0; 1 << 20]);
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            dst.write_all(&buf[..n])?;
        }
        dst.sync_all()?;
        drop(dst);
        Ok(digest(&part)? == <[u8; 32]>::from(h.finalize()))
    })();
    match done {
        Ok(true) => Ok(part),
        other => {
            let _ = std::fs::remove_file(&part);
            Err(match other {
                Err(e) => format!("copie impossible vers {} : {e}", to.display()),
                _ => format!("copie différente de l'original : {}", to.display()),
            })
        }
    }
}

/// Copy a file where none has this name. Same file already there: nothing to
/// do. Another one: left alone, and an error.
pub fn add(from: &Path, to: &Path) -> Result<bool, String> {
    if to.exists() {
        return match same(from, to) {
            Ok(true) => Ok(false),
            Ok(false) => Err(format!("un autre fichier porte déjà ce nom : {}", to.display())),
            Err(e) => Err(format!("{} : {e}", to.display())),
        };
    }
    let part = copy_beside(from, to)?;
    std::fs::rename(&part, to).map_err(|e| format!("{} : {e}", to.display()))?;
    Ok(true)
}

/// Where the RAW files of a project are, by name.
pub type Index = std::collections::HashMap<String, PathBuf>;

/// Read once per send: the whole project, except what is not a photo to sort.
pub fn index(project: &Path) -> Result<Index, String> {
    let mut found = Index::new();
    let mut todo = vec![project.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let fail = |e: std::io::Error| format!("NAS illisible : {} ({e})", dir.display());
        let list = match std::fs::read_dir(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && dir == project => break,
            l => l.map_err(fail)?,
        };
        for e in list {
            let e = e.map_err(fail)?;
            let name = e.file_name().to_string_lossy().into_owned();
            let kind = e.file_type().map_err(fail)?;
            if kind.is_dir() && !name.starts_with(['.', '@', '#', '$']) && ![ORIGINALS, LIGHTROOM, FINAL].contains(&name.as_str()) {
                todo.push(e.path());
            } else if kind.is_file() && name.to_lowercase().ends_with(".dng") && crate::core::layout::parse_image_timestamp(&name).is_some() {
                // The one she chose, if the same photo is in two folders
                let chosen = |p: &Path| p.components().any(|c| c.as_os_str().to_string_lossy().starts_with("02_"));
                if !found.get(&name).is_some_and(|p| chosen(p)) {
                    found.insert(name, e.path());
                }
            }
        }
    }
    Ok(found)
}

/// Put a clean photo in its project, its original aside. `original`: as the
/// camera wrote it, on the key or already on the NAS.
pub fn place(project: &Path, index: &mut Index, name: &str, clean: &Path, original: &Path) -> Result<(), String> {
    let kept = project.join(AURION).join(ORIGINALS).join(name);
    let to = index.get(name).cloned().unwrap_or_else(|| project.join(AURION).join("RAW").join(name));
    // The original first: nothing is replaced before it is safe
    if original != kept {
        add(original, &kept)?;
    }
    if to.exists() && cleaned_force(&to).is_none() && !same(&to, &kept).map_err(|e| format!("{} : {e}", to.display()))? {
        return Err(format!("{} n'est pas la photo de la caméra : laissée telle quelle", to.display()));
    }
    let part = copy_beside(clean, &to)?;
    if let Err(e) = std::fs::rename(&part, &to) {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{} : {e}", to.display()));
    }
    index.insert(name.into(), to);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::nights::tests::write_raw;

    fn clean(path: &Path) {
        write_raw(path, 99);
        crate::core::dng::set_software(path, "Aurion Studio 1, force 85, 9 photos").unwrap();
    }

    const NAME: &str = "aurora_20270320_213000_00001_AURORA.dng";

    #[test]
    fn the_clean_photo_takes_the_place_of_the_one_she_chose() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("projet");
        let chosen = p.join("02_Sélection").join(NAME);
        write_raw(&chosen, 1);
        std::fs::write(chosen.with_extension("xmp"), b"retouche").unwrap();
        let original = std::fs::read(&chosen).unwrap();
        let c = t.path().join("clean.dng");
        clean(&c);
        let mut i = index(&p).unwrap();
        place(&p, &mut i, NAME, &c, &chosen).unwrap();
        let kept = p.join("01_Aurion/Originaux Aurion").join(NAME);
        assert_eq!(std::fs::read(&kept).unwrap(), original);
        assert_eq!(std::fs::read(&chosen).unwrap(), std::fs::read(&c).unwrap());
        assert_eq!(std::fs::read(chosen.with_extension("xmp")).unwrap(), b"retouche");
        assert!(!p.join("01_Aurion/RAW").exists());
        // Again, from the original put aside: nothing lost, nothing doubled
        place(&p, &mut i, NAME, &c, &kept).unwrap();
        assert_eq!(std::fs::read(&kept).unwrap(), original);
        assert_eq!(index(&p).unwrap().len(), 1);
    }

    #[test]
    fn another_file_of_the_same_name_is_never_replaced() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("projet");
        let there = p.join("01_Aurion/RAW").join(NAME);
        write_raw(&there, 1);
        let before = std::fs::read(&there).unwrap();
        let (c, o) = (t.path().join("clean.dng"), t.path().join("o.dng"));
        clean(&c);
        write_raw(&o, 2);
        let mut i = index(&p).unwrap();
        assert!(place(&p, &mut i, NAME, &c, &o).unwrap_err().contains("laissée telle quelle"));
        assert_eq!(std::fs::read(&there).unwrap(), before);
        assert!(add(&c, &there).is_err());
        assert_eq!(std::fs::read(&there).unwrap(), before);
    }

    #[test]
    fn a_new_photo_goes_to_raw_and_a_copy_is_made_once() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("projet");
        let (c, o) = (t.path().join("clean.dng"), t.path().join("o.dng"));
        clean(&c);
        write_raw(&o, 2);
        let mut i = index(&p).unwrap();
        place(&p, &mut i, NAME, &c, &o).unwrap();
        assert!(cleaned_force(&p.join("01_Aurion/RAW").join(NAME)) == Some(85));
        let to = p.join("01_Aurion/JPG/a.jpg");
        assert_eq!((add(&o, &to), add(&o, &to)), (Ok(true), Ok(false)));
        let hidden = |d: &str| std::fs::read_dir(p.join(d)).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with('.'));
        assert!(!hidden("01_Aurion/RAW") && !hidden("01_Aurion/JPG") && !hidden("01_Aurion/Originaux Aurion"));
    }

    #[test]
    fn projects_and_new_ones_follow_the_folders_of_labo_photo() {
        let t = tempfile::tempdir().unwrap();
        for d in ["2026/12 - Décembre/Noël", "2027/03 - mars/Norvège/01_Aurion", "2027/03 - mars/Autre", "2027/@eaDir/x", "kit/03 - Mars/y"] {
            std::fs::create_dir_all(t.path().join(d)).unwrap();
        }
        let found = projects(t.path()).unwrap();
        let names: Vec<_> = found.iter().map(|p| (p.name.as_str(), p.aurion)).collect();
        assert_eq!(names, [("Autre", false), ("Norvège", true), ("Noël", false)]);
        assert!(super::super::volumes::is_library(t.path()));
        let new = |date, name| new_project(t.path(), date, name);
        assert_eq!(new("2027-03-20", "Nuit du 20 mars 2027").unwrap(), t.path().join("2027/03 - mars/Nuit du 20 mars 2027"));
        assert_eq!(new("2028-01-02", "A").unwrap(), t.path().join("2028/01 - Janvier/A"));
        for bad in ["", "..", "../x", "a/b", "a\\b", "C:", "a\nb"] {
            assert!(new("2027-03-20", bad).is_err(), "{bad}");
        }
        assert!(new("2027-03-20", "Norvège").unwrap_err().contains("existe déjà"));
    }
}
