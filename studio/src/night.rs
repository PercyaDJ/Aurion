//! A whole folder: finds the photos, cleans them one after the other, writes
//! the results beside them. The originals are never changed.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use crate::clean::Photo;
use crate::dng::Dng;
use crate::{merge, nlm, picture};

/// Folder of the results, inside the folder of the photos.
pub const OUTPUT: &str = "studio";

#[derive(Debug, Clone)]
pub struct Options {
    /// Photos merged on each side.
    pub neighbours: usize,
    /// Noise reduction, 0 to 1.
    pub strength: f32,
}

impl Default for Options {
    fn default() -> Self {
        Self { neighbours: 5, strength: 0.85 }
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Summary {
    pub done: usize,
    pub already: usize,
    pub failed: usize,
}

/// The DNG of a folder and its subfolders, grouped by folder, in the order
/// of their names (date, time, number). Results and darks are left out.
pub fn find(root: &Path) -> std::io::Result<BTreeMap<PathBuf, Vec<PathBuf>>> {
    let mut found: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for e in fs::read_dir(&dir)? {
            let e = e?;
            let (path, kind) = (e.path(), e.file_type()?);
            let name = e.file_name().to_string_lossy().to_lowercase();
            // Links are not followed: no loop, nothing outside the folder
            if kind.is_dir() && ![OUTPUT, "darks", "dark"].contains(&name.as_str()) {
                todo.push(path);
            } else if kind.is_file() && name.ends_with(".dng") && !name.starts_with('.') {
                found.entry(dir.clone()).or_default().push(path);
            }
        }
    }
    found.values_mut().for_each(|v| v.sort());
    Ok(found)
}

pub fn output_of(photo: &Path) -> PathBuf {
    let stem = photo.file_stem().unwrap_or_default().to_string_lossy();
    photo.with_file_name(OUTPUT).join(format!("{}_studio.dng", stem))
}

fn load(path: &Path) -> Result<Dng, String> {
    Dng::parse(fs::read(path).map_err(|e| e.to_string())?)
}

/// Clean the photos of one folder. `say(photo, result)` after each.
pub fn process(photos: &[PathBuf], o: &Options, mut say: impl FnMut(&Path, Result<bool, &str>)) -> Summary {
    let mut s = Summary::default();
    // Photos in memory, by number; None: unreadable
    let mut near: VecDeque<(usize, Option<Photo>)> = VecDeque::new();
    for (i, path) in photos.iter().enumerate() {
        let out = output_of(path);
        if out.exists() && out.with_extension("jpg").exists() {
            s.already += 1;
            say(path, Ok(false));
            continue;
        }
        let (first, last) = (i.saturating_sub(o.neighbours), (i + o.neighbours).min(photos.len() - 1));
        while near.front().is_some_and(|n| n.0 < first) {
            near.pop_front();
        }
        let missing = near.back().map_or(first, |n| n.0 + 1).max(first);
        for (j, p) in photos.iter().enumerate().take(last + 1).skip(missing) {
            near.push_back((j, load(p).ok().map(|d| Photo::new(&d))));
        }
        match one(path, &out, i, &near, o) {
            Ok(()) => {
                s.done += 1;
                say(path, Ok(true));
            }
            Err(e) => {
                s.failed += 1;
                say(path, Err(&e));
            }
        }
    }
    s
}

fn one(path: &Path, out: &Path, i: usize, near: &VecDeque<(usize, Option<Photo>)>, o: &Options) -> Result<(), String> {
    let dng = load(path)?;
    let photo = near.iter().find(|n| n.0 == i).and_then(|n| n.1.as_ref()).ok_or("photo illisible")?;
    let others: Vec<&Photo> = near.iter().filter(|n| n.0 != i).filter_map(|n| n.1.as_ref()).collect();
    let merged = merge::merge(photo, &others);
    let planes = nlm::denoise(&merged, photo.noise, o.strength);
    let jpg = picture::jpeg(&dng, &planes)?;
    let (w, black, white) = (dng.width, dng.black, dng.white as f32);
    let original = dng.pixels();
    let bytes = dng.with_pixels(|k| {
        // Saturated in the original: stays saturated, its colour is unknown
        if original[k] as f32 >= white {
            return white;
        }
        let (x, y) = (k % w, k / w);
        let c = (y & 1) * 2 + (x & 1);
        planes[c].v[(y / 2) * (w / 2) + x / 2] + black[c]
    })?;
    fs::create_dir_all(out.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    write(out, &bytes)?;
    write(&out.with_extension("jpg"), &jpg)
}

/// Complete file or nothing: a full disk or a power cut leaves no half photo.
fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let part = path.with_extension("part");
    fs::write(&part, bytes).and_then(|_| fs::rename(&part, path)).map_err(|e| {
        let _ = fs::remove_file(&part);
        format!("écriture impossible ({}) : disque plein ou protégé ?", e)
    })
}
