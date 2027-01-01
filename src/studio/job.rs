//! The work itself: clean each photo, send it, say where it stands.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use crate::core::raw_merge::{clean_to, cleaned_force, Cache, DarkShelf, Options};
use crate::core::dng::lens_settings;
use crate::studio::nas::{self, Index, AURION};
use crate::studio::nights::{self, Night, Raw};
use crate::studio::volumes;

#[derive(Debug, Clone)]
pub struct Order {
    pub nights: Vec<Night>,
    /// Otherwise every photo.
    pub auroras_only: bool,
    pub force: u8,
    pub focal_mm: f64,
    /// Project of the NAS, none: the photos stay on this computer.
    pub project: Option<PathBuf>,
    /// The photos come from this project: nothing but clean ones to send.
    pub from_project: bool,
    /// Folder of this computer where clean photos wait.
    pub results: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Progress {
    /// « JPEG », « photos ».
    pub step: &'static str,
    pub done: usize,
    pub total: usize,
    pub current: String,
    /// Left, from the photos already cleaned.
    pub seconds_left: Option<u64>,
    pub cleaned: usize,
    pub already: usize,
    pub sent: usize,
    pub jpegs: usize,
    /// Cleaned, and waiting on this computer for the NAS.
    pub waiting: usize,
    pub failed: Vec<String>,
    pub stopped: bool,
    pub finished: bool,
    /// Last photo done: original, clean version.
    #[serde(skip)]
    pub last: Option<(PathBuf, PathBuf)>,
}

pub type Shared = Mutex<Progress>;

fn set(p: &Shared, f: impl FnOnce(&mut Progress)) {
    f(&mut p.lock().unwrap_or_else(|e| e.into_inner()));
}

const MAX_SAID: usize = 50;

fn fail(p: &Shared, name: &str, e: String) {
    tracing::warn!("{name}: {e}");
    set(p, |p| {
        if p.failed.len() < MAX_SAID {
            p.failed.push(format!("{name} : {e}"));
        }
    });
}

/// Blocking, minutes to hours. Can be stopped and started again: what is done
/// is not done twice.
pub fn run(order: &Order, progress: &Shared, stop: &AtomicBool) {
    volumes::stay_awake(true);
    let result = work(order, progress, stop);
    volumes::stay_awake(false);
    set(progress, |p| {
        if let Err(e) = result {
            p.failed.push(e);
        }
        p.stopped = stop.load(Ordering::Relaxed);
        p.finished = true;
        p.current.clear();
    });
}

fn work(o: &Order, progress: &Shared, stop: &AtomicBool) -> Result<(), String> {
    let stopped = || stop.load(Ordering::Relaxed);
    let mut index = Index::new();
    if let Some(project) = &o.project {
        index = nas::index(project)?;
        if !o.from_project {
            jpegs(o, project, progress, &stopped);
        }
    }
    let todo: Vec<(&Night, &Raw)> = o.nights.iter().flat_map(|n| n.raws.iter().map(move |r| (n, r))).filter(|(_, r)| r.aurora || !o.auroras_only).collect();
    set(progress, |p| (p.step, p.done, p.total) = ("photos", 0, todo.len()));
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1)).max(1);
    let (mut shelf, mut cache) = (DarkShelf::default(), Cache::default());
    let (mut spent, mut made) = (0.0, 0usize);
    for (k, (night, raw)) in todo.iter().enumerate() {
        if stopped() {
            break;
        }
        set(progress, |p| (p.done, p.current) = (k, raw.name.clone()));
        let start = Instant::now();
        match one(o, night, raw, &mut index, threads, &mut shelf, &mut cache) {
            Ok(Done { made: new, sent, shown }) => {
                if new {
                    made += 1;
                    spent += start.elapsed().as_secs_f64();
                }
                set(progress, |p| {
                    p.cleaned += new as usize;
                    p.already += (!new && sent != Some(true)) as usize;
                    p.sent += (sent == Some(true)) as usize;
                    p.last = shown.or(p.last.take());
                });
            }
            Err(Trouble::Photo(e)) => fail(progress, &raw.name, e),
            Err(Trouble::Nas(e)) => {
                set(progress, |p| p.waiting += 1);
                fail(progress, &raw.name, e);
                if o.project.as_deref().and_then(library_of).is_some_and(|nas| !nas.is_dir()) && o.from_project {
                    return Err("Le NAS ne répond plus. Rallumez-le, puis relancez : rien ne sera recalculé.".into());
                }
            }
        }
        let left = (todo.len() - k - 1) as f64;
        set(progress, |p| {
            p.done = k + 1;
            p.seconds_left = (made > 0).then_some((spent / made.max(1) as f64 * left) as u64);
        });
    }
    Ok(())
}

/// `.../2027/03 - Mars/<projet>` → folder of the years.
fn library_of(project: &Path) -> Option<&Path> {
    project.ancestors().nth(3)
}

/// Every JPEG of the nights, for the timelapse. First: they are quick, and
/// labo-photo can already show the night.
fn jpegs(o: &Order, project: &Path, progress: &Shared, stopped: &dyn Fn() -> bool) {
    let all: Vec<&PathBuf> = o.nights.iter().flat_map(|n| &n.jpegs).collect();
    set(progress, |p| (p.step, p.total) = ("JPEG", all.len()));
    for (k, from) in all.iter().enumerate() {
        if stopped() {
            return;
        }
        let name = from.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let sent = nas::add(from, &project.join(AURION).join("JPG").join(&name));
        set(progress, |p| (p.done, p.jpegs) = (k + 1, p.jpegs + sent.is_ok() as usize));
        if let Err(e) = sent {
            fail(progress, &name, e);
            if library_of(project).is_some_and(|nas| !nas.is_dir()) {
                return;
            }
        }
    }
}

enum Trouble {
    Photo(String),
    /// Clean, but not sent.
    Nas(String),
}

struct Done {
    /// Cleaned now, and not before.
    made: bool,
    /// None: nothing to send to.
    sent: Option<bool>,
    shown: Option<(PathBuf, PathBuf)>,
}

fn one(o: &Order, night: &Night, raw: &Raw, index: &mut Index, threads: usize, shelf: &mut DarkShelf, cache: &mut Cache) -> Result<Done, Trouble> {
    // On the NAS with this strength already: done
    if let Some(there) = index.get(&raw.name).filter(|p| o.project.is_some() && cleaned_force(p) == Some(o.force)) {
        return Ok(Done { made: false, sent: Some(false), shown: Some((raw.original.clone(), there.clone())) });
    }
    let dir = o.results.join(nights::title(&night.date));
    let local = dir.join(&raw.name);
    let made = cleaned_force(&local) != Some(o.force);
    if made {
        std::fs::create_dir_all(&dir).map_err(|e| Trouble::Photo(format!("{} : {e}", dir.display())))?;
        let files: Vec<PathBuf> = night.raws.iter().map(|r| r.original.clone()).collect();
        // The lens of the HQ Camera is not written in its photos
        let focal = lens_settings(&raw.original).is_some_and(|l| l.focal_mm.is_none()).then_some(o.focal_mm);
        let options = Options::computer(threads, o.force as f32 / 100.0).with_focal(focal);
        clean_to(&raw.original, &files, nights::darks_of(&raw.original).as_deref(), &local, options, shelf, cache).map_err(Trouble::Photo)?;
    }
    let Some(project) = &o.project else {
        return Ok(Done { made, sent: None, shown: Some((raw.original.clone(), local)) });
    };
    nas::place(project, index, &raw.name, &local, &raw.original).map_err(Trouble::Nas)?;
    // Sent and compared: no second copy on this computer
    let _ = std::fs::remove_file(&local);
    let _ = std::fs::remove_dir(&dir); // only if empty
    let original = project.join(AURION).join(nas::ORIGINALS).join(&raw.name);
    Ok(Done { made, sent: Some(true), shown: index.get(&raw.name).map(|p| (original, p.clone())) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::nights::tests::{key, write_raw};

    fn order(from: &Path, project: Option<PathBuf>, t: &Path) -> Order {
        let from_project = project.as_deref() == Some(from);
        Order { nights: nights::find(from).unwrap(), auroras_only: true, force: 85, focal_mm: 2.7, project, from_project, results: t.join("Images/Aurion Studio") }
    }

    fn go(o: &Order) -> Progress {
        let p = Shared::default();
        run(o, &p, &AtomicBool::new(false));
        p.into_inner().unwrap()
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut v: Vec<_> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        v.sort();
        v
    }

    #[test]
    fn from_the_key_to_the_nas() {
        let t = tempfile::tempdir().unwrap();
        let night = key(&t.path().join("cle"));
        let project = t.path().join("nas/2027/03 - Mars/Norvège");
        let o = order(&t.path().join("cle"), Some(project.clone()), t.path());
        let before: Vec<_> = files(&night.join("RAW")).iter().map(|f| std::fs::read(night.join("RAW").join(f)).unwrap()).collect();
        let p = go(&o);
        assert_eq!((p.cleaned, p.sent, p.jpegs, p.waiting, p.finished), (2, 2, 4, 0, true), "{p:?}");
        let a = project.join("01_Aurion");
        let auroras: Vec<String> = files(&night.join("RAW")).into_iter().filter(|f| f.contains("AURORA")).collect();
        assert_eq!((files(&a.join("RAW")), files(&a.join("Originaux Aurion"))), (auroras.clone(), auroras.clone()));
        assert_eq!(files(&a.join("JPG")).len(), 4);
        assert!(auroras.iter().all(|f| cleaned_force(&a.join("RAW").join(f)) == Some(85) && std::fs::read(a.join("Originaux Aurion").join(f)).unwrap() == std::fs::read(night.join("RAW").join(f)).unwrap()));
        assert!(files(&night.join("RAW")).iter().zip(&before).all(|(f, b)| std::fs::read(night.join("RAW").join(f)).unwrap() == *b), "the key is only read");
        assert_eq!(files(&o.results), Vec::<String>::new(), "no second copy on the computer");
        // Started again: nothing to do. Another strength: done again
        let p = go(&o);
        assert_eq!((p.cleaned, p.already, p.sent, p.failed.len()), (0, 2, 0, 0), "{p:?}");
        let size = || std::fs::metadata(a.join("RAW").join(&auroras[0])).unwrap().len();
        let before = size();
        let p = go(&Order { force: 60, ..o });
        assert_eq!((p.cleaned, p.sent), (2, 2));
        assert_ne!(size(), before, "labo-photo sees the change by the size");
        assert_eq!(files(&a.join("Originaux Aurion")), auroras);
    }

    #[test]
    fn photos_already_on_the_nas_are_cleaned_in_their_place() {
        let t = tempfile::tempdir().unwrap();
        let project = t.path().join("nas/2027/03 - Mars/Norvège");
        for (n, time) in ["213000", "213012", "213024"].iter().enumerate() {
            write_raw(&project.join(format!("01_Aurion/RAW/aurora_20270320_{time}_{n:05}_AURORA.dng")), n as u64 + 1);
        }
        let chosen = project.join("02_Sélection/aurora_20270320_213012_00001_AURORA.dng");
        std::fs::create_dir_all(chosen.parent().unwrap()).unwrap();
        std::fs::rename(project.join("01_Aurion/RAW/aurora_20270320_213012_00001_AURORA.dng"), &chosen).unwrap();
        let p = go(&order(&project, Some(project.clone()), t.path()));
        assert_eq!((p.cleaned, p.sent, p.failed.len()), (3, 3, 0), "{p:?}");
        assert_eq!(cleaned_force(&chosen), Some(85));
        assert_eq!(crate::core::dng::software(&chosen).unwrap().rsplit(", ").next(), Some("3 photos"), "its neighbours helped");
        assert_eq!((files(&project.join("01_Aurion/RAW")).len(), files(&project.join("01_Aurion/Originaux Aurion")).len()), (2, 3));
        let p = go(&order(&project, Some(project.clone()), t.path()));
        assert_eq!((p.cleaned, p.already, p.failed.len()), (0, 3, 0), "{p:?}");
    }

    #[test]
    fn without_the_nas_the_photos_wait_here() {
        let t = tempfile::tempdir().unwrap();
        key(&t.path().join("cle"));
        // The share cannot be written: a file stands in its place
        std::fs::write(t.path().join("nas"), b"").unwrap();
        let project = t.path().join("nas/2027/03 - Mars/Norvège");
        let o = order(&t.path().join("cle"), None, t.path());
        let p = go(&o);
        assert_eq!((p.cleaned, p.sent, p.waiting), (2, 0, 0));
        let here = o.results.join("Nuit du 20 mars 2027");
        assert_eq!(files(&here).len(), 2);
        let o = Order { project: Some(project), ..o };
        let p = go(&o);
        assert!(!p.failed.is_empty() && p.sent == 0, "{p:?}");
        assert_eq!(files(&here).len(), 2, "kept until sent");
        // Back: sent without cleaning again
        std::fs::remove_file(t.path().join("nas")).unwrap();
        let p = go(&o);
        assert_eq!((p.cleaned, p.sent, p.failed.len()), (0, 2, 0), "{p:?}");
        assert!(!here.exists());
    }

    #[test]
    fn a_broken_photo_does_not_stop_the_others_and_stop_stops() {
        let t = tempfile::tempdir().unwrap();
        let night = key(t.path());
        let bad = files(&night.join("RAW")).into_iter().find(|f| f.contains("AURORA")).unwrap();
        std::fs::write(night.join("RAW").join(&bad), b"II*\0broken").unwrap();
        let o = order(t.path(), None, t.path());
        let p = go(&o);
        assert_eq!((p.cleaned, p.failed.len(), p.done), (1, 1, 2), "{p:?}");
        let s = Shared::default();
        run(&Order { force: 50, ..o }, &s, &AtomicBool::new(true));
        let p = s.into_inner().unwrap();
        assert!(p.stopped && p.finished && p.cleaned == 0);
    }
}
