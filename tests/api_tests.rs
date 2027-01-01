//! API contract tests: every endpoint used by the web interface answers
//! with the fields the pages rely on.

mod common;

use axum::http::StatusCode;
use serde_json::{json, Value};

#[tokio::test]
async fn status_contract() {
    let t = common::env();
    let res = t.server.get("/api/status").await;
    res.assert_status_ok();
    let body: Value = res.json();
    for key in ["phase", "time", "date", "epoch_ms", "warnings", "usb_mounted", "usb_writable", "default_password", "time_synced"] {
        assert!(body.get(key).is_some(), "missing '{}'", key);
    }
    assert_eq!(body["phase"], "ARM");
    assert!(body["warnings"].is_array());
    // Default password is flagged
    assert_eq!(body["default_password"], true);
    assert!(body["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("Mot de passe")));
}

#[tokio::test]
async fn config_contract_used_by_settings_pages() {
    let t = common::env();
    let body: Value = t.server.get("/api/config").await.json();
    let paths = [
        "/exposure/iso_min", "/exposure/iso_max", "/exposure/shutter_min_us", "/exposure/shutter_max_us",
        "/exposure/ev_step_max", "/exposure/target_brightness", "/exposure/saturation_reject",
        "/detection/roi_top_percent", "/detection/green_threshold", "/detection/luminosity_threshold",
        "/detection/variation_threshold", "/detection/consecutive_required", "/detection/detection_capture_enabled",
        "/detection/red_threshold", "/detection/blue_threshold", "/detection/area_min_percent",
        "/detection/hysteresis_on", "/detection/hysteresis_off", "/detection/moon_mask_enabled",
        "/capture/watch_interval_secs", "/capture/preview_interval_secs", "/capture/output_format",
        "/capture/focal_length_mm", "/capture/capture_interval_secs",
        "/time_range/start", "/time_range/end", "/time_range/duration_hours",
        "/storage/mount_point", "/storage/warning_percent", "/storage/critical_percent",
        "/network/ssid", "/network/password", "/network/channel", "/web/port", "/preset_name",
    ];
    for p in paths {
        assert!(body.pointer(p).is_some(), "config JSON is missing {}", p);
    }
    assert_eq!(body["network"]["password"], "********");
}

#[tokio::test]
async fn update_config_roundtrip_and_persistence() {
    let t = common::env();
    let mut cfg: Value = t.server.get("/api/config").await.json();
    cfg["exposure"]["iso_max"] = json!(1600);
    cfg["capture"]["output_format"] = json!("Jpg");

    let res = t.server.post("/api/config").json(&cfg).await;
    res.assert_status_ok();
    let saved: Value = res.json();
    assert_eq!(saved["exposure"]["iso_max"], 1600);
    assert_eq!(saved["network"]["password"], "********", "POST response must not leak the password");

    // Persisted atomically in the config dir
    let on_disk = aurion::core::config::AppConfig::load(&t.config_dir().join("aurion.json")).unwrap();
    assert_eq!(on_disk.exposure.iso_max, 1600);
    assert_eq!(on_disk.network.password, "aurora2024", "masked value must not overwrite the real password");
}

#[tokio::test]
async fn update_config_rejects_invalid_values() {
    let t = common::env();
    let mut cfg: Value = t.server.get("/api/config").await.json();
    cfg["exposure"]["iso_min"] = json!(3200);
    cfg["exposure"]["iso_max"] = json!(100);
    let res = t.server.post("/api/config").json(&cfg).await;
    res.assert_status(StatusCode::BAD_REQUEST);
    assert!(res.text().contains("ISO"));
    // Unchanged
    let now: Value = t.server.get("/api/config").await.json();
    assert_eq!(now["exposure"]["iso_max"], 3200);
}

#[tokio::test]
async fn update_config_changes_wifi_password() {
    let t = common::env();
    let mut cfg: Value = t.server.get("/api/config").await.json();
    cfg["network"]["password"] = json!("UnMotDePasseSolide42");
    t.server.post("/api/config").json(&cfg).await.assert_status_ok();
    assert_eq!(t.state.config.read().await.network.password, "UnMotDePasseSolide42");
    let body: Value = t.server.get("/api/config/is-default-password").await.json();
    assert_eq!(body["default"], false);
}

#[tokio::test]
async fn logs_are_timestamped_array() {
    let t = common::env();
    t.state.add_log("hello".into()).await;
    let body: Value = t.server.get("/api/logs").await.json();
    let logs = body["logs"].as_array().unwrap();
    assert!(logs[0].as_str().unwrap().ends_with("hello"));
    assert!(logs[0].as_str().unwrap().starts_with('['));
}

#[tokio::test]
async fn log_buffer_is_bounded() {
    let t = common::env();
    for i in 0..700 {
        t.state.add_log(format!("line {}", i)).await;
    }
    let body: Value = t.server.get("/api/logs").await.json();
    let logs = body["logs"].as_array().unwrap();
    assert_eq!(logs.len(), 500);
    assert!(logs.last().unwrap().as_str().unwrap().ends_with("line 699"));
}

#[tokio::test]
async fn disconnect_starts_the_night_only_once() {
    let t = common::env();
    t.server.post("/api/disconnect").await.assert_status_ok();
    let body: Value = t.server.get("/api/status").await.json();
    assert_eq!(body["phase"], "DISCONNECT");
    // Second click (or click during the night) is refused
    t.server.post("/api/disconnect").await.assert_status(StatusCode::CONFLICT);
}

#[tokio::test]
async fn night_does_not_start_while_the_camera_or_an_update_is_busy() {
    let t = common::env();
    // A darks series is running
    *t.state.darks.write().await = Some(aurion::web::DarkProgress {
        done: 2, total: 10, iso: 800, shutter_us: 1_000_000, running: true, error: None, temp_c: None, temp_source: None, master: None,
    });
    t.server.post("/api/disconnect").await.assert_status(StatusCode::CONFLICT);
    t.state.darks.write().await.as_mut().unwrap().running = false;

    // An update from GitHub is downloading
    t.state.online_update_running.store(true, std::sync::atomic::Ordering::SeqCst);
    t.server.post("/api/disconnect").await.assert_status(StatusCode::CONFLICT);
    t.state.online_update_running.store(false, std::sync::atomic::Ordering::SeqCst);

    // A preview holds the camera
    let preview = t.state.camera_lock.clone().try_lock_owned().unwrap();
    t.server.post("/api/disconnect").await.assert_status(StatusCode::CONFLICT);
    drop(preview);

    let body: Value = t.server.get("/api/status").await.json();
    assert_eq!(body["phase"], "ARM", "still waiting for the user");
    t.server.post("/api/disconnect").await.assert_status_ok();
}

#[tokio::test]
async fn presets_flow() {
    let t = common::env();
    let list: Value = t.server.get("/api/presets").await.json();
    assert_eq!(list["presets"].as_array().unwrap().len(), 3);

    t.server.post("/api/presets").json(&json!({"name": "Nuit Laponie"})).await.assert_status(StatusCode::CREATED);
    let list: Value = t.server.get("/api/presets").await.json();
    assert!(list["presets"].as_array().unwrap().iter().any(|p| p["name"] == "Nuit Laponie" && p["is_builtin"] == false));

    // The preset file never contains the Wi-Fi password
    let file = std::fs::read_to_string(t.config_dir().join("presets/Nuit_Laponie.json")).unwrap();
    assert!(!file.contains("aurora2024"));

    t.server.post("/api/presets/Moonlight/apply").await.assert_status_ok();
    assert_eq!(t.state.config.read().await.exposure.iso_max, 800);
    t.server.post("/api/presets/Nuit%20Laponie/apply").await.assert_status_ok();
    assert_eq!(t.state.config.read().await.exposure.iso_max, 3200);

    t.server.delete("/api/presets/Nuit%20Laponie").await.assert_status(StatusCode::NO_CONTENT);
    t.server.delete("/api/presets/Moonlight").await.assert_status(StatusCode::FORBIDDEN);
    t.server.post("/api/presets/Inconnu/apply").await.assert_status(StatusCode::NOT_FOUND);
    t.server.post("/api/presets").json(&json!({"name": "FullDark"})).await.assert_status(StatusCode::CONFLICT);
}

#[tokio::test]
async fn storage_endpoint_reports_capture_drive() {
    let t = common::env();
    let body: Value = t.server.get("/api/storage").await.json();
    assert!(body["total_gb"].as_f64().unwrap() > 0.0);
    assert!(body["summary"].as_str().unwrap().contains("libre"));
}

#[tokio::test]
async fn storage_endpoint_when_drive_missing() {
    let t = common::env_with(|c| c.storage.mount_point = "/nonexistent/aurion".into());
    let body: Value = t.server.get("/api/storage").await.json();
    assert_eq!(body["status"], "Error");
    let status: Value = t.server.get("/api/status").await.json();
    assert_eq!(status["usb_mounted"], false);
    assert!(status["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("USB")));
}

#[tokio::test]
async fn diagnostics_has_version() {
    let t = common::env();
    let body: Value = t.server.get("/api/diagnostics").await.json();
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert!(body.get("timezone").is_some());
}

#[tokio::test]
async fn system_actions_disabled_off_device() {
    let t = common::env();
    t.server.post("/api/system/shutdown").await.assert_status(StatusCode::NOT_IMPLEMENTED);
    t.server.get("/api/wifi/scan").await.assert_status(StatusCode::NOT_IMPLEMENTED);
    t.server.post("/api/wifi/hotspot").await.assert_status(StatusCode::NOT_IMPLEMENTED);
    t.server.get("/api/wifi/status").await.assert_status_ok();
}

#[tokio::test]
async fn time_sync_rules() {
    let t = common::env();
    let now_ms = jiff::Timestamp::now().as_millisecond();
    // Auto sync with a clock already right: nothing to do, marked as synced
    let res = t.server.post("/api/system/time").json(&json!({"epoch_ms": now_ms, "auto": true})).await;
    res.assert_status_ok();
    assert_eq!(res.json::<Value>()["changed"], false);
    assert_eq!(t.server.get("/api/status").await.json::<Value>()["time_synced"], true);

    // Large drift requires the privileged helper (disabled here)
    t.server.post("/api/system/time").json(&json!({"epoch_ms": now_ms + 3_600_000})).await
        .assert_status(StatusCode::NOT_IMPLEMENTED);

    // Invalid inputs
    t.server.post("/api/system/time").json(&json!({"datetime": "now; reboot"})).await.assert_status(StatusCode::BAD_REQUEST);
    t.server.post("/api/system/time").json(&json!({"epoch_ms": 0})).await.assert_status(StatusCode::BAD_REQUEST);
    t.server.post("/api/system/time").json(&json!({"epoch_ms": now_ms, "timezone": "../../etc/shadow"})).await
        .assert_status(StatusCode::BAD_REQUEST);
    t.server.post("/api/system/time").json(&json!({})).await.assert_status(StatusCode::BAD_REQUEST);

    // Never during a capture
    *t.state.phase.write().await = aurion::core::models::Phase::Run;
    t.server.post("/api/system/time").json(&json!({"epoch_ms": now_ms + 3_600_000})).await
        .assert_status(StatusCode::CONFLICT);
    let auto = t.server.post("/api/system/time").json(&json!({"epoch_ms": now_ms + 3_600_000, "auto": true})).await;
    auto.assert_status_ok();
    assert_eq!(auto.json::<Value>()["changed"], false);
}

#[tokio::test]
async fn preview_refused_during_capture() {
    let t = common::env();
    *t.state.phase.write().await = aurion::core::models::Phase::Watch;
    t.server.post("/api/preview/capture").await.assert_status(StatusCode::CONFLICT);
    t.server.get("/api/preview").await.assert_status(StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn static_pages_are_served_from_the_binary() {
    let t = common::env();
    for page in ["/", "/index.html", "/dashboard.html", "/gallery.html", "/settings.html",
                 "/settings_advanced.html", "/presets.html", "/preview.html", "/storage.html", "/diagnostics.html"] {
        let res = t.server.get(page).await;
        res.assert_status_ok();
        assert!(res.header("content-type").to_str().unwrap().starts_with("text/html"), "{}", page);
        let html = res.text();
        if page == "/dashboard.html" {
            assert!(html.contains("url=/index.html"), "old dashboard redirects to the home page");
            continue;
        }
        assert!(html.contains("/js/common.js"), "{} must load common.js", page);
        assert!(html.contains(r#"id="sideMenu""#), "{} must have the shared menu", page);
        assert!(!html.contains("fonts.googleapis.com"), "{} must work offline", page);
    }
    let css = t.server.get("/css/style.css").await;
    css.assert_status_ok();
    assert!(css.header("content-type").to_str().unwrap().starts_with("text/css"));
    t.server.get("/nope.html").await.assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn captive_portal_redirects_every_os() {
    let t = common::env();
    for probe in ["/hotspot-detect.html", "/library/test/success.html", "/generate_204", "/gen_204",
                  "/connecttest.txt", "/ncsi.txt", "/redirect", "/canonical.html", "/success.txt"] {
        let res = t.server.get(probe).await;
        res.assert_status(StatusCode::TEMPORARY_REDIRECT);
        assert_eq!(res.header("location"), "http://192.168.4.1:8080/", "{}", probe);
    }
}

#[tokio::test]
async fn dark_frames_rules() {
    let t = common::env();
    // No preview yet and no explicit settings
    t.server.post("/api/darks").json(&json!({})).await.assert_status(StatusCode::BAD_REQUEST);
    t.server.post("/api/darks").json(&json!({"count": 0, "iso": 800, "shutter_us": 5_000_000})).await
        .assert_status(StatusCode::BAD_REQUEST);
    t.server.post("/api/darks").json(&json!({"count": 50, "iso": 800, "shutter_us": 5_000_000})).await
        .assert_status(StatusCode::BAD_REQUEST);
    t.server.post("/api/darks").json(&json!({"iso": 800, "shutter_us": 999_000_000})).await
        .assert_status(StatusCode::BAD_REQUEST);
    // Never during the night
    *t.state.phase.write().await = aurion::core::models::Phase::Run;
    t.server.post("/api/darks").json(&json!({"iso": 800, "shutter_us": 5_000_000})).await
        .assert_status(StatusCode::CONFLICT);
    // Status endpoint
    t.server.get("/api/darks").await.assert_status_ok();
}

#[tokio::test]
async fn dark_frames_start_in_background() {
    let t = common::env();
    let res = t.server.post("/api/darks").json(&json!({"count": 2, "iso": 800, "shutter_us": 1_000_000})).await;
    res.assert_status_ok();
    let body: Value = res.json();
    assert_eq!(body["total"], 2);
    assert_eq!(body["running"], true);
    // Second series refused while the first one runs (or fails fast without camera)
    for _ in 0..50 {
        let st: Value = t.server.get("/api/darks").await.json();
        if st["running"] == false {
            // No camera on the test machine: a clear error is reported
            assert!(st["error"].is_string());
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("dark series never finished");
}

#[tokio::test]
async fn best_auroras_endpoint() {
    let t = common::env();
    let dir = t.add_session("2026-03-05_21-30");
    let ev = |n: u64, score: f64| format!(
        "{{\"timestamp\":\"2026-03-05T22:0{}:00\",\"phase\":\"Run\",\"capture_mode\":\"SAFE\",\"exposure_us\":5000000,\"iso\":800,\"format\":\"RawAndJpg\",\"roi_excluded_percent\":35,\"aurora_score\":{},\"aurora_detected\":true,\"aurora_color\":\"green\",\"consecutive_hits\":0,\"moon_mask_active\":false,\"frame_number\":{}}}\n", n, score, n);
    std::fs::write(dir.join("event.jsonl"), format!("{}{}{}", ev(0, 1.2), ev(1, 3.5), ev(2, 0.0))).unwrap();
    for n in 0..3 {
        t.add_file(&format!("aurora_20260305_220{}00_0000{}_AURORA.jpg", n, n), b"j");
        t.add_file(&format!("aurora_20260305_220{}00_0000{}_AURORA.dng", n, n), b"d");
    }
    let best: Value = t.server.get("/api/gallery/best").await.json();
    let arr = best.as_array().unwrap();
    assert_eq!(arr.len(), 2, "score 0 excluded");
    assert_eq!(arr[0]["score"], 3.5);
    assert_eq!(arr[0]["dng"], "aurora_20260305_220100_00001_AURORA.dng");
    assert_eq!(arr[0]["jpg"], "aurora_20260305_220100_00001_AURORA.jpg");
}

#[tokio::test]
async fn preflight_ready_with_usb_and_warns_on_default_password() {
    let t = common::env();
    let pf: Value = t.server.get("/api/preflight").await.json();
    assert_eq!(pf["ready"], true, "{}", pf);
    assert_eq!(pf["phase"], "ARM");
    let ids: Vec<&str> = pf["checks"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    for id in ["camera", "usb", "clock", "password"] {
        assert!(ids.contains(&id), "{} missing in {:?}", id, ids);
    }
    let pw = pf["checks"].as_array().unwrap().iter().find(|c| c["id"] == "password").unwrap();
    assert_eq!(pw["level"], "warn");
    assert!(pf["capacity_hours"].as_f64().unwrap() > 0.0);
    assert_eq!(pf["planned_hours"], 9.0, "21:00 to 06:00");
}

#[tokio::test]
async fn preflight_blocks_without_usb_drive() {
    let t = common::env_with(|c| {
        c.storage.mount_point = "/nonexistent/aurion".into();
        c.network.password = "UnMotDePassePerso".into();
        c.time_range.duration_hours = Some(4.0);
    });
    let pf: Value = t.server.get("/api/preflight").await.json();
    assert_eq!(pf["ready"], false);
    let usb = pf["checks"].as_array().unwrap().iter().find(|c| c["id"] == "usb").unwrap();
    assert_eq!(usb["level"], "error");
    assert!(pf["checks"].as_array().unwrap().iter().all(|c| c["id"] != "password"));
    assert_eq!(pf["planned_hours"], 4.0);
}

#[tokio::test]
async fn preflight_in_expedition_mode_counts_nights_and_questions_the_clock() {
    let t = common::env_with(|c| {
        c.expedition.enabled = true;
        c.capture.output_format = aurion::core::models::OutputFormat::JpgAuroraRaw;
    });
    let pf: Value = t.server.get("/api/preflight").await.json();
    assert_eq!(pf["expedition"], true);
    assert!(pf["nights_capacity"].as_f64().unwrap() > 0.0, "{}", pf);
    let checks = pf["checks"].as_array().unwrap();
    let exp = checks.iter().find(|c| c["id"] == "expedition").expect("expedition line");
    assert!(exp["detail"].as_str().unwrap().contains("RAW des aurores"));
    let clock = checks.iter().find(|c| c["id"] == "clock").unwrap();
    assert_eq!(clock["level"], "warn", "no RTC and no phone sync yet");
    assert_eq!(pf["ready"], true, "a warning never blocks the night");

    // The phone sets the clock → trusted
    t.state.time_synced.store(true, std::sync::atomic::Ordering::Relaxed);
    let pf: Value = t.server.get("/api/preflight").await.json();
    let clock = pf["checks"].as_array().unwrap().iter().find(|c| c["id"] == "clock").unwrap().clone();
    assert_eq!(clock["level"], "ok");
}

#[tokio::test]
async fn saved_settings_are_copied_on_the_usb_key() {
    let t = common::env();
    let mut cfg: Value = t.server.get("/api/config").await.json();
    cfg["network"]["password"] = json!("MotDePasseTerrain1");
    cfg["expedition"]["enabled"] = json!(true);
    t.server.post("/api/config").json(&cfg).await.assert_status_ok();
    let copy: Value = serde_json::from_slice(&std::fs::read(t.capture_dir().join("aurion-reglages.json")).unwrap()).unwrap();
    assert_eq!(copy["network"]["password"], "MotDePasseTerrain1", "the camera password comes back after a new SD card");
    assert_eq!(copy["expedition"]["enabled"], true);
    assert!(t.config_dir().join(".reglages-utilisateur").exists(), "this SD card now has user settings");
}

#[tokio::test]
async fn prepare_usb_key_is_guarded() {
    let t = common::env();
    let info: Value = t.server.get("/api/storage/usb").await.json();
    assert!(info["devices"].is_array());
    let post = |body: Value| t.server.post("/api/storage/format").json(&body);
    post(json!({"device": "sda", "confirm": "oui"})).await.assert_status(StatusCode::BAD_REQUEST);
    post(json!({"device": "mmcblk0", "confirm": "EFFACER"})).await.assert_status(StatusCode::BAD_REQUEST);
    post(json!({"device": "sda1", "confirm": "EFFACER"})).await.assert_status(StatusCode::BAD_REQUEST);
    post(json!({"device": "sda;x", "confirm": "EFFACER"})).await.assert_status(StatusCode::BAD_REQUEST);
    // Valid request but no system actions on a PC
    post(json!({"device": "sda", "confirm": "EFFACER"})).await.assert_status(StatusCode::NOT_IMPLEMENTED);
    // Never during a night
    *t.state.phase.write().await = aurion::core::models::Phase::Run;
    post(json!({"device": "sda", "confirm": "EFFACER"})).await.assert_status(StatusCode::CONFLICT);
}

#[tokio::test]
async fn selftest_checks_the_chain_and_feeds_the_report() {
    let t = common::env();
    std::fs::create_dir_all(t.capture_dir()).unwrap();
    // Nothing before the first check
    let st = t.server.get("/api/selftest").await.json::<Value>();
    assert!(st["test"].is_null());

    let res = t.server.post("/api/selftest").await;
    res.assert_status_ok();
    let st = res.json::<Value>();
    let steps = st["test"]["steps"].as_array().unwrap();
    let level = |id: &str| steps.iter().find(|s| s["id"] == id).map(|s| s["level"].as_str().unwrap().to_string());
    assert_eq!(level("camera").as_deref(), Some("ok"), "{steps:?}");
    assert_eq!(level("usb").as_deref(), Some("ok"), "{steps:?}");
    assert!(level("clock").is_some());
    assert!(!t.capture_dir().join(".aurion_autotest.bin").exists(), "test file removed from the key");
    // Kept for the next visit
    assert_eq!(t.server.get("/api/selftest").await.json::<Value>()["test"]["at"], st["test"]["at"]);

    // The wake-up test needs the real board
    t.server.post("/api/selftest/wake").await.assert_status(StatusCode::NOT_IMPLEMENTED);

    let report = t.server.get("/api/report").await;
    report.assert_status_ok();
    let text = report.text();
    assert!(text.contains("Rapport Aurion"));
    assert!(text.contains("Photo pleine résolution"), "{text}");
    assert!(text.contains("Rallumage automatique"));
}

#[tokio::test]
async fn selftest_reports_a_missing_key() {
    let t = common::env_with(|c| c.storage.mount_point = "/nonexistent/aurion-key".into());
    let st = t.server.post("/api/selftest").await.json::<Value>();
    assert_eq!(st["test"]["level"], "error");
    let usb = st["test"]["steps"].as_array().unwrap().iter().find(|s| s["id"] == "usb").unwrap().clone();
    assert_eq!(usb["level"], "error");
}

#[tokio::test]
async fn focus_shot_measures_the_stars() {
    let t = common::env();
    // PC build: synthetic stars, measured like a real crop
    let res = t.server.post("/api/focus/shot").json(&json!({ "shutter_ms": 1000, "gain": 16 })).await;
    res.assert_status_ok();
    assert_eq!(res.header("content-type"), "image/jpeg");
    let hfr: f64 = res.header("x-aurion-hfr").to_str().unwrap().parse().unwrap();
    assert!(hfr > 0.5 && hfr < 10.0, "hfr {}", hfr);
    let stars: u32 = res.header("x-aurion-stars").to_str().unwrap().parse().unwrap();
    assert!(stars >= 3, "stars {}", stars);
    let img = image::load_from_memory(res.as_bytes()).unwrap();
    assert_eq!((img.width(), img.height()), (812, 608));
    // No body at all is fine too (default exposure)
    t.server.post("/api/focus/shot").await.assert_status_ok();
    // Never during a night, never while the camera is busy
    let busy = t.state.camera_lock.clone().try_lock_owned().unwrap();
    t.server.post("/api/focus/shot").await.assert_status(StatusCode::CONFLICT);
    drop(busy);
    *t.state.phase.write().await = aurion::core::models::Phase::Run;
    t.server.post("/api/focus/shot").await.assert_status(StatusCode::CONFLICT);
}

#[tokio::test]
async fn wifi_qr_encodes_the_typed_password_only() {
    let t = common::env();
    let res = t.server.post("/api/network/wifi-qr").json(&json!({ "password": "mon-nouveau-mdp" })).await;
    res.assert_status_ok();
    assert_eq!(res.header("content-type"), "image/svg+xml");
    assert_eq!(res.header("cache-control"), "no-store");
    let svg = res.text();
    assert_eq!(svg, aurion::core::wifi_qr::svg("Aurion", "mon-nouveau-mdp").unwrap());
    // The stored password is never revealed: no password, or the mask, is refused
    t.server.post("/api/network/wifi-qr").json(&json!({ "password": "" })).await.assert_status(StatusCode::BAD_REQUEST);
    t.server.post("/api/network/wifi-qr").json(&json!({ "password": "********" })).await.assert_status(StatusCode::BAD_REQUEST);
    t.server.post("/api/network/wifi-qr").json(&json!({ "password": "x", "ssid": "" })).await.assert_status(StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn full_preview_only_after_a_capture() {
    let t = common::env();
    t.server.get("/api/preview/full").await.assert_status(StatusCode::NO_CONTENT);
    let full = aurion::core::orchestrator::encode_jpeg(&vec![30u8; 2000 * 1500 * 3], 2000, 1500).unwrap();
    *t.state.latest_preview.write().await = Some(full.clone());
    let res = t.server.get("/api/preview/full").await;
    res.assert_status_ok();
    assert_eq!(res.as_bytes().to_vec(), full, "magnifier gets the full picture");
    // Without a reduced copy, the display falls back to the full picture
    assert_eq!(t.server.get("/api/preview").await.as_bytes().to_vec(), full);
    *t.state.latest_preview_small.write().await = Some(vec![1, 2, 3]);
    assert_eq!(t.server.get("/api/preview").await.as_bytes().to_vec(), vec![1, 2, 3]);
}

// ─── 1.21.0: morning report, battery settings ─────────────

#[tokio::test]
async fn night_report_is_shown_until_read() {
    use aurion::core::night_report::{NightReport, StopReason};
    let t = common::env();
    assert!(t.server.get("/api/night/report").await.json::<serde_json::Value>().is_null());
    let r = NightReport { stop: StopReason::KeyLost, photos: 12, ..Default::default() };
    r.save(&t.state.paths.night_report).unwrap();
    let v: serde_json::Value = t.server.get("/api/night/report").await.json();
    assert_eq!((v["level"].as_str(), v["title"].as_str()), (Some("warn"), Some("Nuit écourtée")));
    // Also in the report file sent for help
    assert!(t.server.get("/api/report").await.text().contains("12 photos enregistrées"));
    t.server.post("/api/night/report/dismiss").await.assert_status(StatusCode::NO_CONTENT);
    assert!(t.server.get("/api/night/report").await.json::<serde_json::Value>().is_null());
}

#[tokio::test]
async fn battery_settings_are_checked_and_old_files_keep_their_format() {
    let t = common::env();
    let mut cfg: serde_json::Value = t.server.get("/api/config").await.json();
    // Defaults are not written: a file goes back unchanged to an older version
    assert!(cfg.get("power").is_none() && cfg["detection"].get("watch_again_minutes").is_none());
    cfg["power"] = serde_json::json!({ "idle_off_minutes": 5 });
    assert_eq!(t.server.post("/api/config").json(&cfg).await.status_code(), StatusCode::BAD_REQUEST);
    cfg["power"] = serde_json::json!({ "idle_off_minutes": 0 });
    cfg["detection"]["watch_again_minutes"] = 90.into();
    t.server.post("/api/config").json(&cfg).await.assert_status(StatusCode::OK);
    let c = t.state.config.read().await.clone();
    assert_eq!((c.power.idle_off_minutes, c.detection.watch_again_minutes), (0, 90));
}

#[tokio::test]
async fn an_empty_key_is_judged_on_the_pace_of_the_last_night() {
    let t = common::env();
    let usb = |pf: &Value| pf["checks"].as_array().unwrap().iter().find(|c| c["id"] == "usb").unwrap().clone();
    let format = t.state.config.read().await.capture.output_format;
    aurion::core::night_report::NightPace { bytes_per_hour: 1e15, format }.save(&t.state.paths.night_pace).unwrap();
    let c = usb(&t.server.get("/api/preflight").await.json());
    assert_eq!(c["level"], "warn", "{}", c);
    assert!(c["title"].as_str().unwrap().contains("Place limitée") && c["detail"].as_str().unwrap().contains("l'autre clé"), "{}", c);
}

#[tokio::test]
async fn photo_settings_go_back_to_the_first_day_and_the_rest_stays() {
    let t = common::env();
    let mut cfg: serde_json::Value = t.server.get("/api/config").await.json();
    cfg["exposure"]["iso_max"] = 800.into();
    cfg["detection"]["luminosity_threshold"] = 77.0.into();
    cfg["capture"]["calm_secs"] = 60.into();
    cfg["capture"]["foreground_secs"] = 0.into();
    cfg["capture"]["focal_length_mm"] = 7.5.into();
    cfg["capture"]["orientation"] = "debout_droite".into();
    cfg["location"] = serde_json::json!({ "name": "", "latitude": 69.4, "longitude": 17.9 });
    t.server.post("/api/config").json(&cfg).await.assert_status_ok();
    t.server.post("/api/config/photo-defaults").await.assert_status_ok();
    let back: serde_json::Value = t.server.get("/api/config").await.json();
    let factory = serde_json::to_value(aurion::core::config::AppConfig::default()).unwrap();
    assert_eq!(back["exposure"], factory["exposure"]);
    assert_eq!(back["detection"], factory["detection"]);
    assert!(back["capture"].get("calm_secs").is_none() && back["capture"].get("foreground_secs").is_none());
    assert_eq!((back["capture"]["focal_length_mm"].as_f64(), back["capture"]["orientation"].as_str()), (Some(7.5), Some("debout_droite")));
    assert_eq!(back["location"]["latitude"], 69.4);
}
