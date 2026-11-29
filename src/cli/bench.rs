//! `aurion bench`: measure the CPU cost of every image treatment on the
//! current machine (run it on the Raspberry Pi to size the battery).

use std::time::Instant;

use crate::core::config::AppConfig;
use crate::core::denoise::{remove_hot_pixels, synthetic_sky, Stacker};
use crate::core::detection::AuroraDetector;
use crate::core::jpeg;
use crate::core::orchestrator::encode_jpeg;

fn time<T>(label: &str, rows: &mut Vec<(String, f64)>, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = f();
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    rows.push((label.to_string(), ms));
    out
}

/// Run the benchmark on a synthetic frame of `width`×`height` (default:
/// IMX477 full resolution 4056×3040).
pub fn run_bench(width: u32, height: u32) -> anyhow::Result<()> {
    println!("Aurion bench : image synthétique {}×{} ({:.1} Mpx)", width, height, (width * height) as f64 / 1e6);
    let mut rows = Vec::new();
    let (_, noisy) = synthetic_sky(width, height, 6.0, 500, 1);

    let full_jpeg = time("Encodage JPEG pleine résolution (q92)", &mut rows, || encode_jpeg(&noisy, width, height))
        .ok_or_else(|| anyhow::anyhow!("encodage impossible"))?;
    let small = image::imageops::thumbnail(
        &image::RgbImage::from_raw(width, height, noisy.clone()).expect("size"),
        320,
        240,
    );
    let thumb = encode_jpeg(small.as_raw(), small.width(), small.height()).expect("thumb");
    let capture = jpeg::insert_segment(&full_jpeg, &jpeg::build_exif_with_thumbnail(&thumb, true));

    let (thumb_rgb, tw, th, _) = time("Analyse : lecture de la miniature EXIF", &mut rows, || {
        jpeg::decode_for_analysis(&capture, 640).expect("decode")
    });
    let mut full_rgb = time("Décodage JPEG pleine résolution", &mut rows, || {
        image::load_from_memory(&capture).expect("decode").to_rgb8().into_raw()
    });

    let cfg = AppConfig::default();
    time("Détection sur la miniature", &mut rows, || {
        AuroraDetector::from_config(&cfg.detection).analyze(&thumb_rgb, tw, th)
    });
    time("Détection sur l'image complète (ancienne méthode)", &mut rows, || {
        AuroraDetector::from_config(&cfg.detection).analyze(&full_rgb, width, height)
    });
    let fixed = time("Suppression des pixels chauds", &mut rows, || remove_hot_pixels(&mut full_rgb, width, height, 40));
    time("Empilement : ajout d'une image", &mut rows, || {
        let mut s = Stacker::new(width, height);
        s.add(&full_rgb);
        s
    });
    let mut stack = Stacker::new(width, height);
    for _ in 0..4 {
        stack.add(&full_rgb);
    }
    time("Empilement : calcul du résultat (4 images)", &mut rows, || stack.result());

    // Master dark: median of 10 darks, one band timed, extrapolated to the
    // whole frame (CPU only: reading the DNGs from the key comes on top)
    use crate::core::master_dark::{median_band, BAND_ROWS};
    let band_len = (width * BAND_ROWS.min(height)) as usize;
    let mut rng = crate::core::denoise::XorShift::new(9);
    let bands: Vec<Vec<u16>> = (0..10)
        .map(|_| (0..band_len).map(|_| (256.0 + 3.0 * rng.gaussian()) as u16).collect())
        .collect();
    let mut out = vec![0u16; band_len];
    let start = Instant::now();
    median_band(&bands, &mut out);
    let band_ms = start.elapsed().as_secs_f64() * 1000.0;
    rows.push((
        "Master dark : médiane de 10 darks (calcul seul)".to_string(),
        band_ms * height.div_ceil(BAND_ROWS) as f64,
    ));

    // Stack alignment: synthetic star field, the same field turned by 0.25°
    // (about 60 s of sky rotation) around a point above the frame
    use crate::core::align::align;
    use crate::core::denoise::Transform;
    use crate::core::stars::{detect_stars, random_stars, render_stars, sky_rows};
    let roi = cfg.detection.roi_top_percent;
    let sky = sky_rows(height, roi);
    let truth = random_stars(width, sky, 150, 12);
    let turn = Transform::rotation_about(0.25f64.to_radians(), width as f64 / 2.0, -(height as f64));
    let moved: Vec<_> = truth.iter().map(|&(x, y, p)| { let (x, y) = turn.apply(x, y); (x, y, p) }).collect();
    let ref_rgb = render_stars(width, height, &truth, 3.0, 1.5, sky, 1);
    let new_rgb = render_stars(width, height, &moved, 3.0, 1.5, sky, 2);
    let ref_stars = detect_stars(&ref_rgb, width, height, roi);
    let new_stars = time("Empilement aligné : détection des étoiles (1 image)", &mut rows, || detect_stars(&new_rgb, width, height, roi));
    let alignment = time("Empilement aligné : appariement et recalage", &mut rows, || align(&ref_stars.stars, &new_stars.stars));
    let mut aligned = Stacker::new(width, height);
    aligned.add(&ref_rgb);
    let t = alignment.as_ref().map(|a| a.transform).unwrap_or(Transform::IDENTITY);
    time("Empilement aligné : rééchantillonnage et ajout (1 image)", &mut rows, || aligned.add_warped(&new_rgb, &t, sky));

    // RAW binning 2x2 of a full DNG held in memory (reading from the key
    // comes on top)
    let px: Vec<u16> = (0..width * height).map(|i| 256 + (i % 1024) as u16).collect();
    let dng = crate::core::dng::test_dng_bytes(width, height, &px, &Default::default());
    drop(px);
    let mut reader = crate::core::dng::DngReader::new(std::io::Cursor::new(dng))?;
    time("RAW : binning 2x2 par couleur (DNG en mémoire)", &mut rows, || crate::core::raw_bin::bin_raw(&mut reader, 2))?;

    // Preview reduced for the phone (full JPEG decoded, resized, encoded)
    let reduced = time("Aperçu : version réduite à 1280 px (décodage compris)", &mut rows, || {
        crate::web::api::reduce_preview(&capture, crate::web::api::PREVIEW_DISPLAY_WIDTH)
    });

    // Focus aid: one crop of the centre (812x608), decoded and measured
    use crate::core::focus;
    let focus_jpeg = encode_jpeg(&focus::synthetic_shot(4.0, 3), focus::FOCUS_WIDTH, focus::FOCUS_HEIGHT).expect("focus jpeg");
    let focus_measure = time("Mise au point : décodage et HFR du recadrage 812x608", &mut rows, || {
        let img = image::load_from_memory(&focus_jpeg).expect("decode").to_rgb8();
        focus::measure(img.as_raw(), img.width(), img.height())
    });

    println!();
    for (label, ms) in &rows {
        println!("  {:<58} {:>9.1} ms", label, ms);
    }
    println!("\n  Pixels chauds corrigés : {}", fixed);
    match &alignment {
        Ok(a) => println!(
            "  Recalage : {} étoiles détectées, {} appariées, rotation {:.3}° (vraie : 0.250°), résidu {:.2} px",
            new_stars.stars.len(), a.matches, a.transform.angle().to_degrees(), a.rms_px
        ),
        Err(e) => println!("  Recalage impossible : {}", e),
    }
    println!("  Aperçu réduit : {} octets (image complète : {} octets)",
        reduced.as_ref().map(|r| r.len()).unwrap_or(capture.len()), capture.len());
    println!("  Mise au point (étoiles simulées, FWHM 4 px, HFR attendue 2,0 px) : {} étoiles, HFR médiane {}",
        focus_measure.stars, focus_measure.hfr.map(|h| format!("{:.2} px", h)).unwrap_or_else(|| "-".into()));
    println!("  Coût par image enregistrée avec correction des pixels chauds ≈ décodage + correction + encodage.");
    Ok(())
}
