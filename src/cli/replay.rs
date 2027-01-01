//! `aurion replay <folder>`: the aurora detection on the photos of a folder,
//! as during a night (same settings, same hysteresis), without a camera.
//! Used to judge the detection on real photos: Iceland, or a friend's.

use std::path::{Path, PathBuf};

use crate::core::config::AppConfig;
use crate::core::detection::AuroraDetector;
use crate::core::jpeg::decode_for_analysis;
use crate::core::models::DetectionResult;

/// Width of the analysis when a photo has no thumbnail.
const ANALYSIS_WIDTH: u32 = 320;

/// JPEG photos of a folder, in the order of their names.
fn photos(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg")))
        .collect();
    found.sort();
    Ok(found)
}

/// One result per photo; `None`: unreadable photo.
pub fn replay(dir: &Path, config: &AppConfig) -> std::io::Result<Vec<(String, Option<DetectionResult>)>> {
    let mut detector = AuroraDetector::from_config(&config.detection);
    let run = |p: PathBuf| {
        let result = std::fs::read(&p)
            .ok()
            .and_then(|jpeg| decode_for_analysis(&jpeg, ANALYSIS_WIDTH))
            .map(|(rgb, w, h, _)| detector.analyze(&rgb, w, h));
        (p.file_name().unwrap_or_default().to_string_lossy().into_owned(), result)
    };
    Ok(photos(dir)?.into_iter().map(run).collect())
}

/// Print one line per photo (`;` separated, opens in a spreadsheet), then a
/// summary on the error output.
pub fn run_replay(dir: &Path, config: &AppConfig) -> anyhow::Result<()> {
    let rows = replay(dir, config).map_err(|e| anyhow::anyhow!("{}: {}", dir.display(), e))?;
    anyhow::ensure!(!rows.is_empty(), "aucune photo JPEG dans {}", dir.display());
    println!("photo;aurore;score;couleur;surface_pourcent;teinte_ciel");
    let (mut seen, mut series, mut before) = (0, 0, false);
    for (name, result) in &rows {
        let Some(r) = result else {
            println!("{};illisible;;;;", name);
            continue;
        };
        println!(
            "{};{};{:.2};{};{:.1};{:.2}",
            name, if r.detected { "oui" } else { "non" }, r.aurora_score, r.aurora_color, r.area_percent, r.background
        );
        seen += r.detected as usize;
        series += (r.detected && !before) as usize;
        before = r.detected;
    }
    eprintln!("{} photo(s), {} avec aurore, en {} série(s)", rows.len(), seen, series);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replays_the_photos_in_order_and_reports_the_unreadable_ones() {
        let dir = tempfile::tempdir().unwrap();
        let save = |name: &str, band: [u8; 3]| {
            let img = image::RgbImage::from_fn(640, 480, |_, y| image::Rgb(if (100..200).contains(&y) { band } else { [40, 40, 40] }));
            img.save(dir.path().join(name)).unwrap();
        };
        save("b_aurore.jpg", [35, 90, 45]);
        save("a_ciel.jpg", [40, 40, 40]);
        std::fs::write(dir.path().join("c_abimee.JPG"), b"not a jpeg").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"ignored").unwrap();
        let rows = replay(dir.path(), &AppConfig::default()).unwrap();
        let seen: Vec<_> = rows.iter().map(|(n, r)| (n.as_str(), r.as_ref().map(|r| r.detected))).collect();
        assert_eq!(seen, [("a_ciel.jpg", Some(false)), ("b_aurore.jpg", Some(true)), ("c_abimee.JPG", None)]);
    }
}
