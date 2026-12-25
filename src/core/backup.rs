//! Verified copy of the nights from the camera key to a backup disk (SSD).
//!
//! On the disk, one folder per night, sorted by importance, so that a tablet
//! can send one folder after the other (each photo is in one of them only):
//!
//! ```text
//! Aurion/<night>/1-Meilleures/{RAW,JPG,PROPRE}   the strongest auroras
//! Aurion/<night>/2-Aurores/{RAW,JPG,PROPRE}      the other auroras
//! Aurion/<night>/3-Autres/{RAW,JPG,PROPRE}       no aurora
//! Aurion/<night>/Infos/                          logs, lists
//! Aurion/<night>/empreintes.sha256            (readable by `sha256sum -c`)
//! Aurion/darks/
//! ```
//!
//! Rules:
//! - nothing on the disk is ever deleted: a photo already there with another
//!   content is renamed (`….avant-1.dng`), never replaced;
//! - a file counts as saved once read back **from the disk** with the same
//!   SHA-256 as on the key: only then does it enter `empreintes.sha256`;
//! - the copy can stop anywhere and goes on where it was;
//! - a night leaves the key only on request ([`clear_night`]), and only when
//!   each of its files is saved.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

use crate::core::layout;

/// Folder of the backup disk that Aurion writes into.
pub const BACKUP_DIR: &str = "Aurion";
pub const MANIFEST: &str = "empreintes.sha256";
const DARKS: &str = "darks";
const BEST: &str = "1-Meilleures";
const AURORAS: &str = "2-Aurores";
const OTHERS: &str = "3-Autres";
/// Photos of `1-Meilleures`, and photos that separate two of them at least:
/// without it the same minute of the same aurora would fill the folder.
const BEST_PHOTOS: usize = 30;
const BEST_APART: u64 = 5;
const INFOS: &str = "Infos";
/// Left free on the backup disk.
const MARGIN_BYTES: u64 = 50_000_000;
/// The key or the disk is in trouble: stop instead of failing on each photo.
const MAX_ERRORS_IN_A_ROW: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// Logs, lists: small, may change after the night (labels).
    Info,
    Best,
    Aurora,
    Other,
    Dark,
}

/// One file to save.
#[derive(Debug, Clone)]
struct Item {
    source: PathBuf,
    /// Path inside the folder of its night on the disk.
    rel: String,
    size: u64,
    modified: SystemTime,
    kind: Kind,
    /// Aurora score of the photo (0 when unknown).
    score: f64,
}

impl Item {
    fn aurora(&self) -> bool {
        matches!(self.kind, Kind::Best | Kind::Aurora)
    }
}

/// State of one night (or of the darks) on the backup disk.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct NightCopy {
    pub name: String,
    pub files: usize,
    /// Files read back identical on the disk.
    pub saved: usize,
    pub bytes: u64,
    pub auroras: usize,
}

impl NightCopy {
    pub fn complete(&self) -> bool {
        self.saved == self.files
    }
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Progress {
    pub files_total: usize,
    pub files_done: usize,
    pub bytes_total: u64,
    pub bytes_done: u64,
    /// Files with an aurora still to copy: the most precious come first.
    pub auroras_left: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum End {
    /// Everything went through (see `errors` for the files that failed).
    Done,
    /// The caller asked to stop (night starting, disk removed).
    Stopped,
    DiskFull,
    /// Too many failures in a row.
    GaveUp,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub end: End,
    pub copied: usize,
    pub errors: Vec<String>,
}

// ─── What is on the key ────────────────────────────────────

/// Every file under `dir`, as `(relative path, metadata)`. An unreadable
/// folder is an error: it must never pass for an empty one.
fn walk(dir: &Path, prefix: &str, skip: &[&str], out: &mut Vec<(String, std::fs::Metadata)>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || skip.contains(&name.as_str()) {
            continue;
        }
        let rel = if prefix.is_empty() { name } else { format!("{}/{}", prefix, name) };
        let kind = entry.file_type()?;
        if kind.is_dir() {
            walk(&entry.path(), &rel, &[], out)?;
        } else if kind.is_file() {
            out.push((rel, entry.metadata()?));
        }
    }
    Ok(())
}

fn item(dir: &Path, rel: &str, meta: &std::fs::Metadata, dest: String, kind: Kind, score: f64) -> Item {
    Item {
        source: dir.join(rel),
        rel: dest,
        size: meta.len(),
        modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        kind,
        score,
    }
}

/// Aurora score of each photo of the night, by number (`event.jsonl`).
fn scores(night_dir: &Path) -> BTreeMap<u64, f64> {
    let log = std::fs::read_to_string(night_dir.join("event.jsonl")).unwrap_or_default();
    log.lines()
        .filter_map(|l| serde_json::from_str::<crate::core::models::SessionEvent>(l).ok())
        .filter(|e| e.aurora_score.is_finite())
        .filter_map(|e| Some((e.frame_number?, e.aurora_score)))
        .collect()
}

/// Numbers of the strongest auroras, spread over the night.
fn best(frames: &std::collections::BTreeSet<u64>, scores: &BTreeMap<u64, f64>) -> Vec<u64> {
    let mut ranked: Vec<(u64, f64)> = frames.iter().filter_map(|n| Some((*n, *scores.get(n)?))).collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut out: Vec<u64> = Vec::new();
    for (n, _) in ranked {
        if out.len() < BEST_PHOTOS && out.iter().all(|m| m.abs_diff(n) >= BEST_APART) {
            out.push(n);
        }
    }
    out
}

fn is_aurora(rel: &str) -> bool {
    rel.contains("_AURORA")
}

fn frame_number(rel: &str) -> Option<u64> {
    layout::parse_frame_number(rel.rsplit('/').next().unwrap_or(rel))
}

fn night_items(key: &Path, night: &str) -> std::io::Result<Vec<Item>> {
    let dir = layout::night_dir(key, night);
    let mut files = Vec::new();
    // Thumbnails are made again from the photos
    walk(&dir, "", &[layout::THUMBS_DIR], &mut files)?;
    let scores = scores(&dir);
    let auroras = files.iter().filter(|(r, _)| is_aurora(r)).filter_map(|(r, _)| frame_number(r)).collect();
    let best = best(&auroras, &scores);
    Ok(files
        .iter()
        .map(|(rel, meta)| {
            let photo = [layout::RAW_DIR, layout::JPG_DIR, layout::CLEAN_DIR]
                .iter()
                .any(|d| rel.strip_prefix(d).is_some_and(|r| r.starts_with('/')));
            let number = frame_number(rel);
            let (folder, kind) = if !photo {
                (INFOS, Kind::Info)
            } else if !is_aurora(rel) {
                (OTHERS, Kind::Other)
            } else if number.is_some_and(|n| best.contains(&n)) {
                (BEST, Kind::Best)
            } else {
                (AURORAS, Kind::Aurora)
            };
            let score = number.and_then(|n| scores.get(&n)).copied().unwrap_or(0.0);
            item(&dir, rel, meta, format!("{}/{}", folder, rel), kind, score)
        })
        .collect())
}

fn dark_items(key: &Path) -> std::io::Result<Vec<Item>> {
    let dir = key.join(DARKS);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    walk(&dir, "", &[], &mut files)?;
    Ok(files.iter().map(|(rel, meta)| item(&dir, rel, meta, rel.clone(), Kind::Dark, 0.0)).collect())
}

/// Nights of the key, the latest first.
fn nights(key: &Path) -> std::io::Result<Vec<String>> {
    let dir = key.join(layout::SESSIONS_DIR);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if entry.file_type()?.is_dir() && crate::core::validate::is_safe_name(&name) {
            names.push(name);
        }
    }
    names.sort();
    names.reverse();
    Ok(names)
}

fn units(key: &Path) -> std::io::Result<Vec<(String, Vec<Item>)>> {
    let mut out = Vec::new();
    for night in nights(key)? {
        let items = night_items(key, &night)?;
        out.push((night, items));
    }
    let darks = dark_items(key)?;
    if !darks.is_empty() {
        out.push((DARKS.to_string(), darks));
    }
    Ok(out)
}

// ─── What is already saved ─────────────────────────────────

fn unit_dir(disk: &Path, unit: &str) -> PathBuf {
    disk.join(BACKUP_DIR).join(unit)
}

/// `path → SHA-256`; the last line of a path wins. A line cut by a power
/// loss is ignored.
fn read_manifest(dir: &Path) -> BTreeMap<String, String> {
    let text = std::fs::read(dir.join(MANIFEST)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    text.split_inclusive('\n')
        .filter_map(|l| l.strip_suffix('\n')?.split_once("  "))
        .filter(|(h, _)| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|(h, p)| (p.to_string(), h.to_string()))
        .collect()
}

fn append_manifest(dir: &Path, rel: &str, hash: &str) -> std::io::Result<()> {
    let path = dir.join(MANIFEST);
    // After a line cut by a power loss, start on a new one
    let mut f = std::fs::OpenOptions::new().create(true).read(true).append(true).open(&path)?;
    let mut last = *b"\n";
    if f.metadata()?.len() > 0 {
        f.seek(SeekFrom::End(-1))?;
        f.read_exact(&mut last)?;
    }
    let cut = last[0] != b'\n';
    f.write_all(format!("{}{}  {}\n", if cut { "\n" } else { "" }, hash, rel).as_bytes())?;
    f.sync_all()
}

/// Same size and date (2 s: precision of FAT32) as the file of the key.
fn same_look(item: &Item, dest: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(dest) else { return false };
    let apart = meta.modified().ok().map(|m| m.duration_since(item.modified).unwrap_or_else(|e| e.duration()));
    meta.len() == item.size && apart.is_some_and(|d| d <= Duration::from_secs(2))
}

fn is_saved(item: &Item, dir: &Path, manifest: &BTreeMap<String, String>) -> bool {
    manifest.contains_key(&item.rel) && same_look(item, &dir.join(&item.rel))
}

fn describe(name: &str, items: &[Item], disk: &Path) -> NightCopy {
    let dir = unit_dir(disk, name);
    let manifest = read_manifest(&dir);
    NightCopy {
        name: name.to_string(),
        files: items.len(),
        saved: items.iter().filter(|i| is_saved(i, &dir, &manifest)).count(),
        bytes: items.iter().map(|i| i.size).sum(),
        auroras: items.iter().filter(|i| i.aurora()).count(),
    }
}

/// Nights of the key and how much of each is saved on this disk.
pub fn status(key: &Path, disk: &Path) -> std::io::Result<Vec<NightCopy>> {
    Ok(units(key)?.iter().map(|(name, items)| describe(name, items, disk)).collect())
}

// ─── Copy ──────────────────────────────────────────────────

enum CopyError {
    Stopped,
    Full,
    Failed(String),
}

impl From<std::io::Error> for CopyError {
    fn from(e: std::io::Error) -> Self {
        if e.raw_os_error() == Some(libc::ENOSPC) { CopyError::Full } else { CopyError::Failed(e.to_string()) }
    }
}

/// Forget the copy the kernel keeps in memory: the next read comes from the
/// disk itself, the only one worth checking.
fn drop_cache(f: &std::fs::File) {
    use std::os::fd::AsRawFd;
    // SAFETY: valid open descriptor; the call is only a hint.
    unsafe { libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
}

/// SHA-256 of a whole file, its bytes also given to `sink`.
fn hash_file(f: &mut std::fs::File, stop: &dyn Fn() -> bool, mut sink: impl FnMut(&[u8]) -> std::io::Result<()>) -> Result<(String, u64), CopyError> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        if stop() {
            return Err(CopyError::Stopped);
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        sink(&buf[..n])?;
        size += n as u64;
    }
    Ok((hasher.finalize().iter().map(|b| format!("{:02x}", b)).collect(), size))
}

fn hash_of(path: &Path, stop: &dyn Fn() -> bool) -> Result<String, CopyError> {
    let mut f = std::fs::File::open(path)?;
    drop_cache(&f);
    Ok(hash_file(&mut f, stop, |_| Ok(()))?.0)
}

/// Free name for the version already on the disk: `a.dng` → `a.avant-1.dng`.
fn set_aside_name(dest: &Path) -> PathBuf {
    let stem = dest.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..)
        .map(|n| dest.with_file_name(format!("{}.avant-{}{}", stem, n, ext)))
        .find(|p| !p.exists())
        .expect("endless range")
}

/// Copy one file, read it back from the disk, then give it its name.
fn copy_item(item: &Item, dir: &Path, stop: &dyn Fn() -> bool) -> Result<String, CopyError> {
    let dest = dir.join(&item.rel);
    let parent = dest.parent().unwrap_or(dir);
    std::fs::create_dir_all(parent)?;
    let name = dest.file_name().unwrap_or_default().to_string_lossy().to_string();
    let part = parent.join(format!(".{}.part", name));

    let result = (|| {
        let mut source = std::fs::File::open(&item.source)?;
        let mut out = std::fs::File::create(&part)?;
        let (hash, size) = hash_file(&mut source, stop, |b| out.write_all(b))?;
        if size != item.size {
            return Err(CopyError::Failed("lecture incomplète sur la clé".into()));
        }
        let _ = out.set_modified(item.modified);
        out.sync_all()?;
        drop_cache(&source);
        drop(out);
        if hash_of(&part, stop)? != hash {
            return Err(CopyError::Failed("copie différente de l'original".into()));
        }
        if dest.exists() && item.kind != Kind::Info && hash_of(&dest, stop)? != hash {
            std::fs::rename(&dest, set_aside_name(&dest))?;
        }
        std::fs::rename(&part, &dest)?;
        if let Ok(d) = std::fs::File::open(parent) {
            let _ = d.sync_all();
        }
        Ok(hash)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// Save everything the disk does not have yet: logs, then the best auroras,
/// the other auroras (RAW before JPEG, strongest first) and the other photos,
/// the latest night first each time, then the darks.
pub fn run(key: &Path, disk: &Path, stop: &dyn Fn() -> bool, on_progress: &mut dyn FnMut(&Progress)) -> std::io::Result<Report> {
    let mut todo: Vec<(usize, Item)> = Vec::new();
    let units = units(key)?;
    for (n, (name, items)) in units.iter().enumerate() {
        let dir = unit_dir(disk, name);
        let manifest = read_manifest(&dir);
        todo.extend(items.iter().filter(|i| !is_saved(i, &dir, &manifest)).map(|i| (n, i.clone())));
    }
    let jpeg = |i: &Item| i.aurora() && !layout::is_raw(&i.rel);
    todo.sort_by(|(na, a), (nb, b)| {
        (a.kind, na, jpeg(a)).cmp(&(b.kind, nb, jpeg(b))).then(b.score.total_cmp(&a.score)).then(a.rel.cmp(&b.rel))
    });

    let mut progress = Progress {
        files_total: todo.len(),
        bytes_total: todo.iter().map(|t| t.1.size).sum(),
        auroras_left: todo.iter().filter(|t| t.1.aurora()).count(),
        ..Default::default()
    };
    let mut report = Report { end: End::Done, copied: 0, errors: Vec::new() };
    let mut in_a_row = 0;
    on_progress(&progress);
    for (n, item) in &todo {
        let dir = unit_dir(disk, &units[*n].0);
        if crate::sys::disk_usage(disk).is_some_and(|(_, free)| free < item.size + MARGIN_BYTES) {
            report.end = End::DiskFull;
            return Ok(report);
        }
        let saved = copy_item(item, &dir, stop).and_then(|hash| Ok(append_manifest(&dir, &item.rel, &hash)?));
        match saved {
            Ok(()) => {
                report.copied += 1;
                in_a_row = 0;
            }
            Err(CopyError::Stopped) => {
                report.end = End::Stopped;
                return Ok(report);
            }
            Err(CopyError::Full) => {
                report.end = End::DiskFull;
                return Ok(report);
            }
            Err(CopyError::Failed(e)) => {
                report.errors.push(format!("{}/{} : {}", units[*n].0, item.rel, e));
                in_a_row += 1;
                if in_a_row >= MAX_ERRORS_IN_A_ROW {
                    report.end = End::GaveUp;
                    return Ok(report);
                }
            }
        }
        progress.files_done += 1;
        progress.bytes_done += item.size;
        progress.auroras_left -= usize::from(item.aurora());
        on_progress(&progress);
    }
    for (name, _) in &units {
        tidy_manifest(&unit_dir(disk, name));
    }
    Ok(report)
}

/// One line per file (a list copied again has two): `sha256sum -c` passes.
fn tidy_manifest(dir: &Path) {
    let entries = read_manifest(dir);
    let lines = std::fs::read(dir.join(MANIFEST)).map(|b| b.iter().filter(|c| **c == b'\n').count()).unwrap_or(0);
    if lines > entries.len() {
        let text: String = entries.iter().map(|(p, h)| format!("{}  {}\n", h, p)).collect();
        let _ = crate::core::config::write_atomic(&dir.join(MANIFEST), text.as_bytes(), 0o644);
    }
}

// ─── Empty the key ─────────────────────────────────────────

/// Remove a night from the key, if and only if each of its files is saved on
/// this disk. Only the files that were checked are removed, plus thumbnails.
pub fn clear_night(key: &Path, disk: &Path, night: &str) -> Result<usize, String> {
    if !crate::core::validate::is_safe_name(night) {
        return Err("nom de nuit invalide".into());
    }
    let items = night_items(key, night).map_err(|e| e.to_string())?;
    let state = describe(night, &items, disk);
    if !state.complete() {
        return Err(format!("{} fichier(s) pas encore copié(s) sur le SSD", state.files - state.saved));
    }
    let mut removed = 0;
    for i in &items {
        std::fs::remove_file(&i.source).map_err(|e| e.to_string())?;
        removed += 1;
    }
    let dir = layout::night_dir(key, night);
    let _ = std::fs::remove_dir_all(dir.join(layout::THUMBS_DIR));
    layout::remove_partial_files(&dir);
    remove_empty_dirs(&dir);
    Ok(removed)
}

/// Remove `dir` and its folders when they hold nothing any more.
fn remove_empty_dirs(dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                remove_empty_dirs(&e.path());
            }
        }
    }
    let _ = std::fs::remove_dir(dir); // refused when not empty
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Bench {
        _dir: tempfile::TempDir,
        key: PathBuf,
        disk: PathBuf,
    }

    fn put(root: &Path, rel: &str, data: &[u8]) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }

    const N1: &str = "sessions/20270320_210000";
    const N2: &str = "sessions/20270321_210000";

    fn bench() -> Bench {
        let dir = tempfile::tempdir().unwrap();
        let (key, disk) = (dir.path().join("key"), dir.path().join("disk"));
        std::fs::create_dir_all(&disk).unwrap();
        for (night, day) in [(N1, "20270320"), (N2, "20270321")] {
            put(&key, &format!("{night}/RAW/aurora_{day}_220000_00001.dng"), &vec![1; 3_000_000]);
            put(&key, &format!("{night}/RAW/aurora_{day}_220010_00002_AURORA.dng"), day.as_bytes());
            put(&key, &format!("{night}/JPG/aurora_{day}_220010_00002_AURORA.jpg"), b"jpg");
            put(&key, &format!("{night}/event.jsonl"), b"{}\n");
            put(&key, &format!("{night}/thumbs/aurora_{day}_220010_00002_AURORA.jpg"), b"t");
            put(&key, &format!("{night}/RAW/.cut.dng.part"), b"half");
        }
        put(&key, "darks/d1.dng", b"dark");
        put(&disk, "Photos R6/IMG_1.CR3", b"theirs");
        Bench { _dir: dir, key, disk }
    }

    fn copy(b: &Bench) -> Report {
        run(&b.key, &b.disk, &|| false, &mut |_| {}).unwrap()
    }

    #[test]
    fn nights_are_sorted_with_auroras_apart_and_verified() {
        let b = bench();
        let mut auroras_left = Vec::new();
        let r = run(&b.key, &b.disk, &|| false, &mut |p| auroras_left.push(p.auroras_left)).unwrap();
        assert_eq!((r.end.clone(), r.copied, r.errors.len()), (End::Done, 9, 0));
        // 2 logs, 4 auroras, then the rest
        assert_eq!(auroras_left, [4, 4, 4, 3, 2, 1, 0, 0, 0, 0]);
        let n = b.disk.join("Aurion/20270320_210000");
        assert_eq!(std::fs::read(n.join("2-Aurores/RAW/aurora_20270320_220010_00002_AURORA.dng")).unwrap(), b"20270320");
        assert!(n.join("2-Aurores/JPG/aurora_20270320_220010_00002_AURORA.jpg").exists());
        assert!(n.join("3-Autres/RAW/aurora_20270320_220000_00001.dng").exists());
        assert!(n.join("Infos/event.jsonl").exists());
        assert!(!n.join("Infos/thumbs").exists());
        assert!(b.disk.join("Aurion/darks/d1.dng").exists());
        assert!(status(&b.key, &b.disk).unwrap().iter().all(NightCopy::complete));
        let check = std::process::Command::new("sha256sum").args(["-c", "--quiet", MANIFEST]).current_dir(&n).status().unwrap();
        assert!(check.success());
        assert_eq!(copy(&b).copied, 0, "nothing left to do");
    }

    #[test]
    fn strongest_auroras_go_first_in_their_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (key, disk) = (dir.path().join("key"), dir.path().join("disk"));
        std::fs::create_dir_all(&disk).unwrap();
        // 100 auroras: the score peaks on photo 50; photo 51 is its neighbour
        let mut log = String::new();
        for n in 0..100u64 {
            for (d, e) in [("RAW", "dng"), ("JPG", "jpg")] {
                put(&key, &format!("{N1}/{d}/aurora_20270320_220000_{n:05}_AURORA.{e}"), b"x");
            }
            log += &format!(r#"{{"timestamp":"t","phase":"Run","capture_mode":"SAFE","exposure_us":1,"iso":1,"format":"Jpg","roi_excluded_percent":0,"aurora_score":{},"aurora_detected":true,"aurora_color":"green","consecutive_hits":0,"moon_mask_active":false,"frame_number":{n}}}"#, 100 - n.abs_diff(50));
            log += "\n";
        }
        put(&key, &format!("{N1}/event.jsonl"), log.as_bytes());
        let done = std::cell::Cell::new(0);
        run(&key, &disk, &|| done.get() >= 2, &mut |p| done.set(p.files_done)).unwrap();
        let n = disk.join("Aurion/20270320_210000");
        assert!(n.join("1-Meilleures/RAW/aurora_20270320_220000_00050_AURORA.dng").exists(), "log, then the best RAW");
        run(&key, &disk, &|| false, &mut |_| {}).unwrap();
        let count = |d: &str| std::fs::read_dir(n.join(d)).unwrap().count();
        assert_eq!((count("1-Meilleures/RAW"), count("1-Meilleures/JPG"), count("2-Aurores/RAW")), (20, 20, 80));
        assert!(n.join("2-Aurores/RAW/aurora_20270320_220000_00051_AURORA.dng").exists());
        assert!(!n.join("3-Autres").exists());
    }

    #[test]
    fn interrupted_copy_goes_on_where_it_was() {
        let b = bench();
        let done = std::cell::Cell::new(0);
        let r = run(&b.key, &b.disk, &|| done.get() >= 4, &mut |p| done.set(p.files_done)).unwrap();
        assert_eq!((r.end, r.copied), (End::Stopped, 4));
        let left: Vec<_> = std::fs::read_dir(b.disk.join("Aurion/20270320_210000/2-Aurores/RAW"))
            .map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".part")).collect())
            .unwrap_or_default();
        assert!(left.is_empty());
        // Power cut in the middle of the last line: that file is copied again
        let m = b.disk.join("Aurion/20270321_210000").join(MANIFEST);
        let text = std::fs::read(&m).unwrap();
        std::fs::write(&m, &text[..text.len() - 5]).unwrap();
        assert_eq!(copy(&b).copied, 6);
        assert!(status(&b.key, &b.disk).unwrap().iter().all(NightCopy::complete));
    }

    #[test]
    fn nothing_on_the_disk_is_lost() {
        let b = bench();
        let rel = "3-Autres/RAW/aurora_20270320_220000_00001.dng";
        put(&b.disk, &format!("Aurion/20270320_210000/{rel}"), b"another photo");
        copy(&b);
        let n = b.disk.join("Aurion/20270320_210000");
        assert_eq!(std::fs::read(n.join("3-Autres/RAW/aurora_20270320_220000_00001.avant-1.dng")).unwrap(), b"another photo");
        assert_eq!(std::fs::metadata(n.join(rel)).unwrap().len(), 3_000_000);
        assert_eq!(std::fs::read(b.disk.join("Photos R6/IMG_1.CR3")).unwrap(), b"theirs");
    }

    #[test]
    fn a_changed_list_is_copied_again() {
        let b = bench();
        copy(&b);
        put(&b.key, &format!("{N1}/event.jsonl"), b"{}\n{}\n");
        assert_eq!(copy(&b).copied, 1);
        let n = b.disk.join("Aurion/20270320_210000");
        assert_eq!(std::fs::read(n.join("Infos/event.jsonl")).unwrap(), b"{}\n{}\n");
        assert_eq!(std::fs::read_to_string(n.join(MANIFEST)).unwrap().matches("event.jsonl").count(), 1);
    }

    #[test]
    fn key_is_emptied_only_when_all_is_saved() {
        let b = bench();
        let night = "20270320_210000";
        assert!(clear_night(&b.key, &b.disk, night).unwrap_err().starts_with("4 fichier(s)"));
        copy(&b);
        // A photo damaged since on the disk (other size): refused
        let photo = b.disk.join("Aurion/20270320_210000/2-Aurores/JPG/aurora_20270320_220010_00002_AURORA.jpg");
        let good = std::fs::read(&photo).unwrap();
        std::fs::write(&photo, b"").unwrap();
        assert!(clear_night(&b.key, &b.disk, night).is_err());
        assert!(b.key.join(N1).join("RAW/aurora_20270320_220000_00001.dng").exists());
        std::fs::write(&photo, good).unwrap();
        copy(&b);
        assert_eq!(clear_night(&b.key, &b.disk, night).unwrap(), 4);
        assert!(!b.key.join(N1).exists());
        assert!(b.key.join(N2).exists());
        assert!(photo.exists());
        assert!(clear_night(&b.key, &b.disk, "../disk").is_err());
    }

    #[test]
    fn unreadable_source_is_reported_and_never_cleared() {
        let b = bench();
        // A folder in place of the final name: the copy of that file fails
        std::fs::create_dir_all(b.disk.join("Aurion/20270320_210000/Infos/event.jsonl/x")).unwrap();
        let r = copy(&b);
        assert_eq!((r.end, r.copied, r.errors.len()), (End::Done, 8, 1));
        assert!(clear_night(&b.key, &b.disk, "20270320_210000").is_err());
    }
}
