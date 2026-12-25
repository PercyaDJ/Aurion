//! Copy of the nights to the SSD, through the API, on simulated disks.

mod common;

use std::time::Duration;

use aurion::core::models::Phase;
use axum::http::StatusCode;
use serde_json::{json, Value};

const RAW: &str = "sessions/2027-03-20_21-00/RAW/aurora_20270320_220000_00001_AURORA.dng";

fn env() -> common::TestEnv {
    let t = common::env();
    t.add_session("2027-03-20_21-00");
    t.add_file(RAW, b"raw");
    t.add_file("sessions/2027-03-20_21-00/JPG/aurora_20270320_220010_00002.jpg", b"jpg");
    t
}

fn plug_ssd(t: &common::TestEnv) {
    std::fs::create_dir_all(&t.state.paths.backup_mount).unwrap();
}

async fn wait_done(t: &common::TestEnv) -> Value {
    for _ in 0..200 {
        let v: Value = t.server.get("/api/backup").await.json();
        if v["running"] == false && !v["result"].is_null() {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("copy never ends");
}

#[tokio::test]
async fn plugging_the_ssd_is_enough() {
    let t = env();
    aurion::web::backup::look(&t.state).await;
    let v: Value = t.server.get("/api/backup").await.json();
    assert_eq!((v["mounted"].clone(), v["running"].clone()), (json!(false), json!(false)));

    plug_ssd(&t);
    aurion::web::backup::look(&t.state).await;
    let v = wait_done(&t).await;
    assert_eq!(v["result"], "ok");
    assert_eq!((v["nights"][0]["saved"].clone(), v["nights"][0]["files"].clone()), (json!(4), json!(4)));
    let saved = t.state.paths.backup_mount.join("Aurion/2027-03-20_21-00/2-Aurores/RAW/aurora_20270320_220000_00001_AURORA.dng");
    assert_eq!(std::fs::read(saved).unwrap(), b"raw");

    // Once per plugging, not in a loop
    aurion::web::backup::look(&t.state).await;
    let v: Value = t.server.get("/api/backup").await.json();
    assert_eq!(v["running"], false);
}

#[tokio::test]
async fn never_during_a_night() {
    let t = env();
    plug_ssd(&t);
    *t.state.phase.write().await = Phase::Run;
    aurion::web::backup::look(&t.state).await;
    t.server.post("/api/backup/start").await.assert_status(StatusCode::CONFLICT);
    t.server.post("/api/backup/clear").json(&json!({"confirm": "VIDER"})).await.assert_status(StatusCode::CONFLICT);
    assert!(!t.state.paths.backup_mount.join("Aurion").exists());
    // The night ends: the copy starts by itself
    *t.state.phase.write().await = Phase::Arm;
    aurion::web::backup::look(&t.state).await;
    assert_eq!(wait_done(&t).await["result"], "ok");
}

#[tokio::test]
async fn key_is_emptied_on_request_once_saved() {
    let t = env();
    let raw = t.capture_dir().join(RAW);
    t.server.post("/api/backup/clear").json(&json!({"confirm": "VIDER"})).await.assert_status(StatusCode::CONFLICT);
    plug_ssd(&t);
    t.server.post("/api/backup/clear").json(&json!({"confirm": "oui"})).await.assert_status(StatusCode::BAD_REQUEST);
    // Not copied yet: everything stays
    let v: Value = t.server.post("/api/backup/clear").json(&json!({"confirm": "VIDER"})).await.json();
    assert_eq!((v["nights"].clone(), v["kept"].as_array().unwrap().len()), (json!(0), 1));
    assert!(raw.exists());

    t.server.post("/api/backup/start").await.assert_status(StatusCode::ACCEPTED);
    wait_done(&t).await;
    // A night that will resume still needs its folder
    std::fs::write(&t.state.paths.night_marker, "{}").unwrap();
    t.server.post("/api/backup/clear").json(&json!({"confirm": "VIDER"})).await.assert_status(StatusCode::CONFLICT);
    std::fs::remove_file(&t.state.paths.night_marker).unwrap();

    let v: Value = t.server.post("/api/backup/clear").json(&json!({"confirm": "VIDER"})).await.json();
    assert_eq!(v, json!({"nights": 1, "kept": []}));
    assert!(!raw.exists());
    let v: Value = t.server.get("/api/backup").await.json();
    assert_eq!(v["nights"], json!([]));
}

#[tokio::test]
async fn only_a_disk_name_is_accepted() {
    let t = env();
    for bad in ["sda; reboot", "mmcblk0", "../sda", "sda1", ""] {
        t.server.post("/api/backup/disk").json(&json!({"device": bad})).await.assert_status(StatusCode::BAD_REQUEST);
    }
    // No system action on a PC
    t.server.post("/api/backup/disk").json(&json!({"device": "sdb"})).await.assert_status(StatusCode::NOT_IMPLEMENTED);
}
