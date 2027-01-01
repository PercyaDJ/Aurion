//! Gallery / recovery mode tests on a simulated USB drive.

mod common;

use axum::http::StatusCode;
use serde_json::{json, Value};

async fn unzip(bytes: Vec<u8>) -> Vec<(String, Vec<u8>)> {
    use futures_lite::io::AsyncReadExt;
    let reader = async_zip::base::read::mem::ZipFileReader::new(bytes).await.expect("valid zip");
    let mut out = Vec::new();
    for i in 0..reader.file().entries().len() {
        let name = reader.file().entries()[i].filename().as_str().unwrap().to_string();
        let mut entry = reader.reader_with_entry(i).await.unwrap();
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).await.unwrap();
        out.push((name, buf));
    }
    out
}

#[tokio::test]
async fn gallery_lists_only_images() {
    let t = common::env();
    t.add_file("aurora_20260305_213100_00000.jpg", &common::tiny_jpeg(8, 8));
    t.add_file("aurora_20260305_213110_00001_AURORA.jpg", &common::tiny_jpeg(8, 8));
    t.add_file("aurora_20260305_213110_00001_AURORA.dng", b"DNG");
    t.add_file("notes.txt", b"x");
    t.add_file("thumbs/aurora_20260305_213100_00000.jpg", &common::tiny_jpeg(4, 4));

    let body: Value = t.server.get("/api/gallery").await.json();
    assert_eq!(body["total_count"], 3);
    let names: Vec<&str> = body["images"].as_array().unwrap().iter().map(|i| i["filename"].as_str().unwrap()).collect();
    assert_eq!(names, ["aurora_20260305_213100_00000.jpg", "aurora_20260305_213110_00001_AURORA.dng", "aurora_20260305_213110_00001_AURORA.jpg"]);
    assert_eq!(body["images"][2]["aurora"], true);

    let stats: Value = t.server.get("/api/gallery/stats").await.json();
    assert_eq!(stats["total_images"], 3);
    assert!(stats["last_session_date"].is_string());
}

#[tokio::test]
async fn gallery_empty_or_missing_drive() {
    let t = common::env_with(|c| c.storage.mount_point = "/nonexistent/aurion".into());
    let body: Value = t.server.get("/api/gallery").await.json();
    assert_eq!(body["total_count"], 0);
    let sessions: Value = t.server.get("/api/gallery/sessions").await.json();
    assert_eq!(sessions, json!([]));
}

#[tokio::test]
async fn image_download_and_inline() {
    let t = common::env();
    let jpg = common::tiny_jpeg(16, 16);
    t.add_file("aurora_20260305_213100_00000.jpg", &jpg);
    let res = t.server.get("/api/gallery/aurora_20260305_213100_00000.jpg").await;
    res.assert_status_ok();
    assert_eq!(res.header("content-type"), "image/jpeg");
    assert!(res.header("content-disposition").to_str().unwrap().starts_with("attachment"));
    assert_eq!(res.as_bytes().to_vec(), jpg);

    let inline = t.server.get("/api/gallery/aurora_20260305_213100_00000.jpg?inline=1").await;
    assert!(inline.header("content-disposition").to_str().unwrap().starts_with("inline"));
    t.server.get("/api/gallery/aurora_20990101_000000_00000.jpg").await.assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn thumbnails_prefer_capture_thumbs_then_generate() {
    let t = common::env();
    let pre = common::tiny_jpeg(4, 4);
    t.add_file("aurora_20260305_213100_00000.jpg", &common::tiny_jpeg(1000, 800));
    t.add_file("thumbs/aurora_20260305_213100_00000.jpg", &pre);
    let res = t.server.get("/api/gallery/thumbnail/aurora_20260305_213100_00000.jpg").await;
    res.assert_status_ok();
    assert_eq!(res.as_bytes().to_vec(), pre, "the thumbnail written during the capture is reused");

    // No pre-generated thumb: generated at 320 px and cached
    t.add_file("aurora_20260305_213200_00001.jpg", &common::tiny_jpeg(1000, 800));
    let res = t.server.get("/api/gallery/thumbnail/aurora_20260305_213200_00001.jpg").await;
    res.assert_status_ok();
    let img = image::load_from_memory(res.as_bytes()).unwrap();
    assert!(img.width() <= 320 && img.height() <= 240 && img.width() >= 200);
    assert!(t.dir.path().join("thumb_cache/aurora_20260305_213200_00001.jpg").exists());

    // Unreadable RAW: no thumbnail; corrupted JPEG is reported
    t.add_file("aurora_20260305_213300_00002.dng", b"DNG");
    t.server.get("/api/gallery/thumbnail/aurora_20260305_213300_00002.dng").await.assert_status(StatusCode::NO_CONTENT);
    // Valid DNG without capture thumbnail: preview binned from the raw data
    let px: Vec<u16> = (0..1000u32 * 800).map(|i| 256 + (i % 1000) as u16).collect();
    let dng = aurion::core::dng::test_dng_bytes(1000, 800, &px, &Default::default());
    t.add_file("aurora_20260305_213350_00004.dng", &dng);
    let res = t.server.get("/api/gallery/thumbnail/aurora_20260305_213350_00004.dng").await;
    res.assert_status_ok();
    let img = image::load_from_memory(res.as_bytes()).unwrap();
    assert_eq!((img.width(), img.height()), (250, 200), "binned by 2: (1000 / 2 / 2) x (800 / 2 / 2)");
    t.add_file("aurora_20260305_213400_00003.jpg", b"not a jpeg");
    t.server.get("/api/gallery/thumbnail/aurora_20260305_213400_00003.jpg").await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn delete_images_also_removes_thumbnails() {
    let t = common::env();
    let img = t.add_file("aurora_20260305_213100_00000.jpg", &common::tiny_jpeg(8, 8));
    let thumb = t.add_file("thumbs/aurora_20260305_213100_00000.jpg", &common::tiny_jpeg(4, 4));
    let body: Value = t.server.post("/api/gallery/delete")
        .json(&json!({"filenames": ["aurora_20260305_213100_00000.jpg", "aurora_20990101_000000_00000.jpg"]}))
        .await.json();
    assert_eq!(body["deleted"], 1);
    assert_eq!(body["errors"].as_array().unwrap().len(), 1);
    assert!(!img.exists() && !thumb.exists());
}

#[tokio::test]
async fn sessions_group_images_and_count_auroras() {
    let t = common::env();
    t.add_session("2026-03-05_21-30");
    t.add_session("2026-03-06_22-00");
    for f in [
        "aurora_20260305_213100_00000.jpg",
        "aurora_20260306_013100_00001_AURORA.jpg",
        "aurora_20260306_013100_00001_AURORA.dng",
        "aurora_20260306_220500_00000.jpg",
    ] {
        t.add_file(f, b"data");
    }
    let sessions: Value = t.server.get("/api/gallery/sessions").await.json();
    let arr = sessions.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    // Most recent first
    assert_eq!(arr[0]["name"], "2026-03-06_22-00");
    assert_eq!(arr[0]["image_count"], 1);
    assert_eq!(arr[1]["image_count"], 3);
    assert_eq!(arr[1]["aurora_count"], 1, "RAW+JPG pair counts as one aurora");
    assert_eq!(arr[1]["duration_minutes"], 240);
    assert_eq!(arr[1]["has_log"], true);
    assert_eq!(arr[1]["date"], "2026/03/05");
}

#[tokio::test]
async fn session_zip_contains_images_and_logs() {
    let t = common::env();
    t.add_session("2026-03-05_21-30");
    t.add_file("aurora_20260305_213100_00000.jpg", b"IMG-A");
    t.add_file("aurora_20260305_223100_00001.jpg", b"IMG-B");
    t.add_file("aurora_20260310_223100_00001.jpg", b"OTHER NIGHT");

    let res = t.server.get("/api/gallery/sessions/2026-03-05_21-30/download").await;
    res.assert_status_ok();
    assert_eq!(res.header("content-type"), "application/zip");
    let entries = unzip(res.as_bytes().to_vec()).await;
    let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
    // Same tree as a night folder: <night>/JPG, <night>/RAW, logs
    assert_eq!(names, [
        "2026-03-05_21-30/JPG/aurora_20260305_213100_00000.jpg",
        "2026-03-05_21-30/JPG/aurora_20260305_223100_00001.jpg",
        "2026-03-05_21-30/event.jsonl",
        "2026-03-05_21-30/session.log",
    ]);
    assert_eq!(entries[0].1, b"IMG-A");
    assert_eq!(entries[1].1, b"IMG-B");
}

#[tokio::test]
async fn selection_zip_download() {
    let t = common::env();
    t.add_file("aurora_20260305_213100_00000.jpg", b"A");
    t.add_file("aurora_20260305_213200_00001.jpg", b"B");
    let res = t.server.post("/api/gallery/download-zip")
        .form(&[("filenames", "aurora_20260305_213200_00001.jpg, aurora_20260305_213100_00000.jpg,missing.jpg,../x.jpg")])
        .await;
    res.assert_status_ok();
    assert!(res.header("content-disposition").to_str().unwrap().contains("aurion_"));
    let entries = unzip(res.as_bytes().to_vec()).await;
    assert_eq!(entries.len(), 2, "missing and invalid files are skipped");
    assert_eq!(entries[0], ("aurora_20260305_213100_00000.jpg".to_string(), b"A".to_vec()));
}

#[tokio::test]
async fn delete_session_removes_its_images_only() {
    let t = common::env();
    let dir = t.add_session("2026-03-05_21-30");
    let mine = t.add_file("aurora_20260305_213100_00000.jpg", b"A");
    let other = t.add_file("aurora_20260310_213100_00000.jpg", b"B");
    t.server.delete("/api/gallery/sessions/2026-03-05_21-30").await.assert_status_ok();
    assert!(!dir.exists() && !mine.exists());
    assert!(other.exists(), "images of other nights are kept");
    t.server.delete("/api/gallery/sessions/2026-03-05_21-30").await.assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn session_zip_raw_only_or_jpg_only() {
    let t = common::env();
    t.add_session("2026-03-05_21-30");
    t.add_file("aurora_20260305_213100_00000.jpg", b"J");
    t.add_file("aurora_20260305_213100_00000.dng", b"R");
    t.add_file("aurora_20260305_223100_00001_AURORA.dng", b"R2");

    let res = t.server.get("/api/gallery/sessions/2026-03-05_21-30/download?only=raw").await;
    res.assert_status_ok();
    assert!(res.header("content-disposition").to_str().unwrap().contains("aurion_2026-03-05_21-30_RAW.zip"));
    let names: Vec<String> = unzip(res.as_bytes().to_vec()).await.into_iter().map(|(n, _)| n).collect();
    assert!(names.iter().all(|n| !n.ends_with(".jpg")), "{:?}", names);
    assert!(names.contains(&"2026-03-05_21-30/RAW/aurora_20260305_223100_00001_AURORA.dng".to_string()));

    let res = t.server.get("/api/gallery/sessions/2026-03-05_21-30/download?only=jpg").await;
    let names: Vec<String> = unzip(res.as_bytes().to_vec()).await.into_iter().map(|(n, _)| n).collect();
    assert!(names.iter().all(|n| !n.ends_with(".dng")), "{:?}", names);
    assert!(names.contains(&"2026-03-05_21-30/JPG/aurora_20260305_213100_00000.jpg".to_string()));

    // Unknown filter value is rejected, not silently ignored
    let res = t.server.get("/api/gallery/sessions/2026-03-05_21-30/download?only=exe").await;
    assert!(res.status_code().is_client_error());
}

#[tokio::test]
async fn last_night_summary() {
    let t = common::env();
    let none: Value = t.server.get("/api/night/last").await.json();
    assert!(none.is_null(), "no night yet");

    t.add_session("2026-03-05_21-30");
    t.add_session("2026-03-06_22-00");
    std::fs::write(
        t.capture_dir().join("sessions/2026-03-06_22-00/event.jsonl"),
        b"{\"aurora_score\":2.5,\"aurora_detected\":true}\n{\"aurora_score\":6.25,\"aurora_detected\":true}\n",
    )
    .unwrap();
    for f in ["aurora_20260305_213100_00000.jpg", "aurora_20260306_220500_00000_AURORA.jpg", "aurora_20260306_220500_00000_AURORA.dng"] {
        t.add_file(f, b"data");
    }
    let n: Value = t.server.get("/api/night/last").await.json();
    assert_eq!(n["session"]["name"], "2026-03-06_22-00", "most recent night");
    assert_eq!(n["raw_count"], 1);
    assert_eq!(n["session"]["aurora_count"], 1);
    assert_eq!(n["best_score"], 6.25);
}

// ─── Night folders (layout 1.7) ─────────────────────────────

fn night_file(t: &common::TestEnv, night: &str, sub: &str, name: &str, content: &[u8]) {
    t.add_file(&format!("sessions/{}/{}/{}", night, sub, name), content);
}

#[tokio::test]
async fn night_folders_are_listed_served_and_zipped() {
    let t = common::env();
    t.add_session("2026-03-05_21-30");
    let jpg = common::tiny_jpeg(16, 16);
    night_file(&t, "2026-03-05_21-30", "JPG", "aurora_20260305_213100_00000.jpg", &jpg);
    night_file(&t, "2026-03-05_21-30", "JPG", "aurora_20260305_213110_00001_AURORA.jpg", &jpg);
    night_file(&t, "2026-03-05_21-30", "RAW", "aurora_20260305_213110_00001_AURORA.dng", b"DNG");
    night_file(&t, "2026-03-05_21-30", "thumbs", "aurora_20260305_213100_00000.jpg", &common::tiny_jpeg(4, 4));
    night_file(&t, "2026-03-05_21-30", "RAW", ".aurora_20260305_213120_00002.dng.part", b"half");
    // An older capture at the root of the key is still visible
    t.add_file("aurora_20260305_223000_00050.jpg", &jpg);

    let body: Value = t.server.get("/api/gallery").await.json();
    assert_eq!(body["total_count"], 4, "partial files are never listed: {}", body);
    assert_eq!(body["images"][0]["session"], "2026-03-05_21-30");

    let one: Value = t.server.get("/api/gallery?session=2026-03-05_21-30&limit=2").await.json();
    assert_eq!(one["total_count"], 4, "root image of the same night included");
    assert_eq!(one["truncated"], true);
    assert_eq!(one["images"].as_array().unwrap().len(), 2);
    t.server.get("/api/gallery?session=../x").await.assert_status(StatusCode::BAD_REQUEST);

    let res = t.server.get("/api/gallery/aurora_20260305_213110_00001_AURORA.dng").await;
    res.assert_status_ok();
    assert_eq!(res.as_bytes().to_vec(), b"DNG");
    let thumb = t.server.get("/api/gallery/thumbnail/aurora_20260305_213100_00000.jpg").await;
    thumb.assert_status_ok();
    assert_eq!(thumb.as_bytes().to_vec(), common::tiny_jpeg(4, 4), "capture-time thumbnail of the night folder");

    let sessions: Value = t.server.get("/api/gallery/sessions").await.json();
    assert_eq!(sessions[0]["image_count"], 4);
    assert_eq!(sessions[0]["raw_count"], 1);
    assert_eq!(sessions[0]["aurora_count"], 1);

    let res = t.server.get("/api/gallery/sessions/2026-03-05_21-30/download?only=raw").await;
    let names: Vec<String> = unzip(res.as_bytes().to_vec()).await.into_iter().map(|(n, _)| n).collect();
    assert_eq!(names[0], "2026-03-05_21-30/RAW/aurora_20260305_213110_00001_AURORA.dng");
}

#[tokio::test]
async fn delete_in_night_folders() {
    let t = common::env();
    t.add_session("2026-03-05_21-30");
    night_file(&t, "2026-03-05_21-30", "JPG", "aurora_20260305_213100_00000.jpg", b"J");
    night_file(&t, "2026-03-05_21-30", "thumbs", "aurora_20260305_213100_00000.jpg", b"T");
    night_file(&t, "2026-03-05_21-30", "JPG", "aurora_20260305_213110_00001.jpg", b"J");
    let body: Value = t.server
        .post("/api/gallery/delete")
        .json(&json!({"filenames": ["aurora_20260305_213100_00000.jpg"]}))
        .await
        .json();
    assert_eq!(body["deleted"], 1);
    let dir = t.capture_dir().join("sessions/2026-03-05_21-30");
    assert!(!dir.join("JPG/aurora_20260305_213100_00000.jpg").exists());
    assert!(!dir.join("thumbs/aurora_20260305_213100_00000.jpg").exists());
    t.server.delete("/api/gallery/sessions/2026-03-05_21-30").await.assert_status_ok();
    assert!(!dir.exists());
}

/// Night with `n` small RAW photos, 12 s apart, and their event log.
fn raw_night(t: &common::TestEnv, n: u32) -> std::path::PathBuf {
    use aurion::core::{denoise::XorShift, dng::{test_dng_bytes, DngLayout}, models::SessionEvent};
    let dir = t.add_session("2027-03-20_21-00");
    std::fs::create_dir_all(dir.join("RAW")).unwrap();
    let mut rng = XorShift::new(1);
    let mut log = String::new();
    for i in 0..n {
        let px: Vec<u16> = (0..64 * 48).map(|_| (356.0 + 12.0 * rng.gaussian()) as u16).collect();
        let name = format!("aurora_20270320_2130{:02}_{:05}_AURORA.dng", i * 12, i);
        std::fs::write(dir.join("RAW").join(name), test_dng_bytes(64, 48, &px, &DngLayout::default())).unwrap();
        let ev = SessionEvent { frame_number: Some(i as u64), iso: 2200, exposure_us: 4_000_000, aurora_score: 1.0 + i as f64, ..Default::default() };
        log += &format!("{}\n", serde_json::to_string(&ev).unwrap());
    }
    std::fs::write(dir.join("event.jsonl"), log).unwrap();
    dir
}

async fn clean_done(t: &common::TestEnv) -> Value {
    for _ in 0..200 {
        let p: Value = t.server.get("/api/gallery/clean").await.json();
        if p["running"] == false {
            return p;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("merge never finished");
}

#[tokio::test]
async fn several_photos_make_a_less_noisy_raw_next_to_the_originals() {
    let t = common::env();
    let dir = raw_night(&t, 5);
    let name = "aurora_20270320_213024_00002_AURORA.dng";
    let clean = "aurora_20270320_213024_00002_AURORA_PROPRE5.dng";
    let before = std::fs::read(dir.join("RAW").join(name)).unwrap();
    assert_eq!(t.server.get("/api/gallery/clean").await.json::<Value>(), Value::Null);

    let res = t.server.post("/api/gallery/clean").json(&json!({"filenames": [name, "aurora_20270320_213024_00099.dng"]})).await;
    res.assert_status(StatusCode::ACCEPTED);
    let p = clean_done(&t).await;
    assert_eq!(p["photos"][0]["filename"], clean);
    assert!(p["photos"][0]["stats"]["gain"].as_f64().unwrap() > 1.9, "{p}");
    assert_eq!((p["done"].as_u64(), p["errors"].as_array().unwrap().len()), (Some(2), 1));
    assert_eq!(std::fs::read(dir.join("RAW").join(name)).unwrap(), before, "original untouched");
    assert_eq!(std::fs::read_dir(dir.join("RAW")).unwrap().count(), 5, "RAW/ stays the sequence of the night");

    // Listed, downloadable, in the ZIP of the night, not a sixth aurora
    t.server.get(&format!("/api/gallery/{clean}")).await.assert_status_ok();
    let sessions: Value = t.server.get("/api/gallery/sessions").await.json();
    assert_eq!((sessions[0]["image_count"].as_u64(), sessions[0]["aurora_count"].as_u64()), (Some(6), Some(5)));
    let best: Value = t.server.get("/api/gallery/best").await.json();
    assert_eq!(best.as_array().unwrap().len(), 5);
    assert_eq!((&best[2]["dng"], &best[2]["clean"]), (&json!(name), &json!(clean)));
    let zip = unzip(t.server.get("/api/gallery/sessions/2027-03-20_21-00/download?only=raw").await.as_bytes().to_vec()).await;
    assert!(zip.iter().any(|(n, _)| n == &format!("2027-03-20_21-00/PROPRE/{clean}")));

    // Asked again: nothing to do. Deleting it leaves the original
    t.server.post("/api/gallery/clean").json(&json!({"filenames": [name]})).await.assert_status(StatusCode::ACCEPTED);
    assert_eq!(clean_done(&t).await["photos"][0]["stats"], Value::Null);
    let del: Value = t.server.post("/api/gallery/delete").json(&json!({"filenames": [clean]})).await.json();
    assert_eq!(del["deleted"], 1);
    assert!(dir.join("RAW").join(name).exists() && !dir.join("PROPRE").join(clean).exists());
}

#[tokio::test]
async fn the_merge_uses_the_master_dark_of_the_same_settings() {
    use aurion::core::fits::{row_order_bottom_up, FitsU16Writer};
    let t = common::env();
    let dir = raw_night(&t, 3);
    let log = std::fs::read_to_string(dir.join("event.jsonl")).unwrap();
    let log: String = log.lines().map(|l| format!("{},\"sensor_temp_c\":7.0}}\n", l.strip_suffix('}').unwrap())).collect();
    std::fs::write(dir.join("event.jsonl"), log).unwrap();
    let master = t.capture_dir().join("darks/master");
    std::fs::create_dir_all(&master).unwrap();
    // 20 above the black level: removed from every photo
    let mut w = FitsU16Writer::new(Vec::new(), 64, 48, &[row_order_bottom_up()]).unwrap();
    for _ in 0..48 {
        w.write_row(&[276; 64]).unwrap();
    }
    let fits = w.finish().unwrap();
    std::fs::write(master.join("master_dark_ISO2200_4.0s_T40.fits"), &fits).unwrap();
    let mean = |f: &str| {
        let mut r = aurion::core::dng::DngReader::open(&dir.join("PROPRE").join(f)).unwrap();
        let mut px = vec![0; 64 * 48];
        r.read_rows(0, 48, &mut px).unwrap();
        px.iter().map(|&v| v as f64).sum::<f64>() / px.len() as f64
    };
    let ask = json!({"filenames": ["aurora_20270320_213000_00000_AURORA.dng"]});
    t.server.post("/api/gallery/clean").json(&ask).await.assert_status(StatusCode::ACCEPTED);
    let p = clean_done(&t).await;
    let f = p["photos"][0]["filename"].as_str().unwrap();
    assert_eq!(p["photos"][0]["dark"], Value::Null, "40 °C dark, photo at 7 °C");
    assert!((mean(f) - 355.5).abs() < 1.0);
    std::fs::remove_file(dir.join("PROPRE").join(f)).unwrap();

    std::fs::write(master.join("master_dark_ISO2200_4.0s_T5.fits"), &fits).unwrap();
    t.server.post("/api/gallery/clean").json(&ask).await.assert_status(StatusCode::ACCEPTED);
    let p = clean_done(&t).await;
    assert_eq!(p["photos"][0]["dark"], "master_dark_ISO2200_4.0s_T5.fits");
    assert!((mean(f) - 335.5).abs() < 1.0);
}

#[tokio::test]
async fn the_merge_and_the_night_exclude_each_other() {
    let t = common::env();
    raw_night(&t, 3);
    let ask = json!({"filenames": ["aurora_20270320_213000_00000_AURORA.dng"]});
    for bad in [json!({"filenames": []}), json!({"filenames": ["../secret.dng"]})] {
        t.server.post("/api/gallery/clean").json(&bad).await.assert_status(StatusCode::BAD_REQUEST);
    }
    *t.state.phase.write().await = aurion::core::models::Phase::Run;
    t.server.post("/api/gallery/clean").json(&ask).await.assert_status(StatusCode::CONFLICT);
    *t.state.phase.write().await = aurion::core::models::Phase::Arm;
    *t.state.clean.lock().unwrap() = Some(aurion::web::gallery::CleanProgress { running: true, ..Default::default() });
    t.server.post("/api/gallery/clean").json(&ask).await.assert_status(StatusCode::CONFLICT);
    t.server.post("/api/disconnect").await.assert_status(StatusCode::CONFLICT);
}

#[test]
fn a_night_that_ran_out_of_room_is_measured_on_its_raw_part() {
    let key = tempfile::tempdir().unwrap();
    let dir = key.path().join("sessions/2027-03-20_21-00");
    for d in ["RAW", "JPG"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    // One photo a minute: RAW for 40 minutes, then small JPEG for an hour
    for i in 0..100u32 {
        let (sub, ext, size) = if i < 40 { ("RAW", "dng", 1000) } else { ("JPG", "jpg", 10) };
        let name = format!("aurora_20270320_{}{:02}00_{:05}.{}", 21 + i / 60, i % 60, i, ext);
        std::fs::write(dir.join(sub).join(name), vec![0; size]).unwrap();
    }
    let rate = aurion::web::gallery::recent_night_rate(key.path()).unwrap();
    assert!((60_000.0..63_000.0).contains(&rate), "pace of the RAW, not of the end of the night: {rate}");
}
