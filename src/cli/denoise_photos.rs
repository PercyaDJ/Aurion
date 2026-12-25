//! `aurion-photo`: remove the noise of chosen RAW photos on a computer, once
//! the sorting is done. A plain command, for a person or for another program
//! (`--json`): RAW in, RAW out. The photos of the same folder taken around
//! the chosen one help, chosen or not. The originals are only read.

use std::path::{Path, PathBuf};

use crate::core::layout::{COMPUTER_DIR, COMPUTER_TAG, RAW_DIR};
use crate::core::raw_merge::{clean_raw, Cache, DarkShelf, Options, Places};

#[derive(Debug, Clone, clap::Parser)]
#[command(name = "aurion-photo", version = crate::VERSION, about = "Réduit le bruit des RAW choisis, sans toucher aux originaux")]
pub struct Args {
    /// Photos choisies (DNG d'Aurion). Les DNG voisins du même dossier servent aussi
    #[arg(required = true)]
    pub photos: Vec<PathBuf>,
    /// Dossier des résultats (sinon : DEBRUITE, à côté du dossier RAW)
    #[arg(long)]
    pub sortie: Option<PathBuf>,
    /// Part du bruit restant à retirer, de 0 (photos combinées seulement) à 100
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u8).range(0..=100))]
    pub force: u8,
    /// Dossier des master darks (sinon : darks/master de la clé, s'il a été copié avec les nuits)
    #[arg(long)]
    pub darks: Option<PathBuf>,
    /// Refaire les photos déjà traitées
    #[arg(long)]
    pub refaire: bool,
    /// Processeurs utilisés (sinon : tous sauf un)
    #[arg(long)]
    pub processeurs: Option<usize>,
    /// Une ligne JSON par photo, pour un autre programme
    #[arg(long)]
    pub json: bool,
}

/// Folder of a night: above `RAW/`, or the folder of the photo.
fn night_of(photo: &Path) -> PathBuf {
    let dir = photo.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if dir.file_name().is_some_and(|n| n == RAW_DIR) { dir.join("..") } else { dir.to_path_buf() }
}

/// Entry point. Returns how many photos failed.
pub fn run(args: &Args) -> usize {
    let threads = args.processeurs.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1)));
    let options = Options::computer(threads, args.force as f32 / 100.0);
    let (mut shelf, mut cache) = (DarkShelf::default(), Cache::default());
    let mut failed = 0;
    for photo in &args.photos {
        let start = std::time::Instant::now();
        let night = night_of(photo);
        let out_dir = args.sortie.clone().unwrap_or_else(|| night.join(COMPUTER_DIR));
        let master_dir = args.darks.clone().unwrap_or_else(|| night.join("../../darks/master"));
        let places = Places { master_dir: &master_dir, out_dir: &out_dir, tag: COMPUTER_TAG, redo: args.refaire };
        let result = clean_raw(photo, &places, options, &mut shelf, Some(&mut cache), |_, _| {});
        let seconds = start.elapsed().as_secs_f64();
        failed += result.is_err() as usize;
        if args.json {
            let line = match &result {
                Ok(p) => serde_json::json!({ "source": photo, "output": out_dir.join(&p.filename), "already_done": p.stats.is_none(), "dark": p.dark, "stats": p.stats, "seconds": seconds }),
                Err(e) => serde_json::json!({ "source": photo, "error": e }),
            };
            println!("{line}");
            continue;
        }
        match result {
            Ok(p) if p.stats.is_none() => println!("{} : déjà fait", out_dir.join(p.filename).display()),
            Ok(p) => {
                let dark = p.dark.map_or("sans master dark, les pixels chauds restent".into(), |d| format!("avec {d}"));
                println!("{} ({} photo(s), {dark}, {seconds:.1} s)", out_dir.join(p.filename).display(), p.stats.map_or(1, |s| s.frames));
            }
            Err(e) => println!("{} : {e}", photo.display()),
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::dng::{write_dng, DngCamera, DngLayout, DngReader};
    use clap::Parser;

    const W: u32 = 64;
    const H: u32 = 48;

    /// Photos copied by another program: no log, settings only in the DNG.
    fn folder(dir: &Path) -> Vec<PathBuf> {
        std::fs::create_dir_all(dir).unwrap();
        let mut rng = crate::core::denoise::XorShift::new(4);
        let camera = DngCamera { make: "ZWO".into(), model: "ASI294MC".into(), date_time: "2027:03:20 21:30:00".into(), exposure_us: 4_000_000, iso: 800, color_matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], neutral: [0.5, 1.0, 0.6] };
        [0, 12, 24, 36]
            .iter()
            .enumerate()
            .map(|(n, at)| {
                let px: Vec<u16> = (0..W * H).map(|_| (356.0 + 10.0 * rng.gaussian()).round() as u16).collect();
                let path = dir.join(format!("aurora_20270320_2130{at:02}_{n:05}.dng"));
                // The last one at another ISO: not a neighbour
                let c = DngCamera { iso: if n == 3 { 3200 } else { 800 }, ..camera.clone() };
                write_dng(&mut std::fs::File::create(&path).unwrap(), W, H, &px, &DngLayout::default(), Some(&c)).unwrap();
                path
            })
            .collect()
    }

    fn args(photo: &Path, more: &[&str]) -> Args {
        Args::parse_from(["aurion-photo", photo.to_str().unwrap(), "--processeurs", "2"].iter().chain(more))
    }

    fn spread(path: &Path) -> f64 {
        let mut r = DngReader::open(path).unwrap();
        let mut px = vec![0; (W * H) as usize];
        r.read_rows(0, H, &mut px).unwrap();
        (px.iter().map(|&v| (v as f64 - 356.0).powi(2)).sum::<f64>() / px.len() as f64).sqrt()
    }

    #[test]
    fn a_chosen_photo_uses_its_neighbours_and_nothing_else_is_written() {
        let t = tempfile::tempdir().unwrap();
        let photos = folder(&t.path().join("nuit/RAW"));
        let before: Vec<_> = photos.iter().map(|p| std::fs::read(p).unwrap()).collect();
        assert_eq!(run(&args(&photos[1], &[])), 0);
        let out = t.path().join("nuit/DEBRUITE/aurora_20270320_213012_00001_DEBRUITE3.dng");
        assert!(spread(&out) < 2.0, "{}", spread(&out));
        assert_eq!(std::fs::read_dir(t.path().join("nuit/DEBRUITE")).unwrap().count(), 1);
        assert!(photos.iter().zip(&before).all(|(p, b)| std::fs::read(p).unwrap() == *b), "originals untouched");

        // Done already: kept, unless asked
        std::fs::write(&out, b"mine").unwrap();
        assert_eq!(run(&args(&photos[1], &["--force", "50"])), 0);
        assert_eq!(std::fs::read(&out).unwrap(), b"mine");
        assert_eq!(run(&args(&photos[1], &["--refaire"])), 0);
        assert!(spread(&out) < 2.0);
    }

    #[test]
    fn a_photo_alone_or_broken_and_a_chosen_folder() {
        let t = tempfile::tempdir().unwrap();
        let photos = folder(&t.path().join("choix"));
        let to = t.path().join("sortie");
        assert_eq!(run(&args(&photos[3], &["--sortie", to.to_str().unwrap()])), 0);
        assert!(spread(&to.join("aurora_20270320_213036_00003_DEBRUITE1.dng")) < 3.0);
        // Renamed by the sorting: no time in the name, treated alone
        let renamed = t.path().join("choix/ma belle aurore.dng");
        std::fs::copy(&photos[0], &renamed).unwrap();
        assert_eq!(run(&args(&renamed, &[])), 0);
        assert!(t.path().join("choix/DEBRUITE/ma belle aurore_DEBRUITE1.dng").exists());
        std::fs::write(&renamed, b"II*\0broken").unwrap();
        assert_eq!(run(&args(&renamed, &["--refaire"])), 1);
    }
}
