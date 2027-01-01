//! End-to-end night simulations: the real orchestrator runs against the PC
//! mocks with a virtual clock (`start_paused`), so hours of capture take a
//! few seconds and every scenario is deterministic.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use aurion::adapters::pc::{CameraMock, NetworkMock, SkyPattern, StorageMock, SystemMock, TokioClock};
use aurion::core::config::AppConfig;
use aurion::core::models::{OutputFormat, Phase};
use aurion::core::orchestrator::{Orchestrator, FIRST_PHOTO_FILE};
use aurion::ports::system::Light;
use aurion::ports::clock::ClockPort;
use aurion::ports::network::NetworkApPort;
use aurion::ports::storage::StoragePort;
use aurion::web::{AppState, Departure, Paths};
use aurion::core::time::{plus_secs, secs_between, utc, CivilDateTime, Time};

struct Night {
    _dir: tempfile::TempDir,
    capture: PathBuf,
    state: AppState,
    system: SystemMock,
}

fn setup(configure: impl FnOnce(&mut AppConfig)) -> (Night, AppConfig) {
    let dir = tempfile::tempdir().unwrap();
    let capture = dir.path().join("capture");
    std::fs::create_dir_all(&capture).unwrap();
    let mut config = AppConfig::default();
    config.storage.mount_point = capture.to_string_lossy().to_string();
    config.capture.output_format = OutputFormat::Jpg;
    config.capture.capture_interval_secs = 10;
    config.capture.calm_secs = 0;
    config.capture.watch_interval_secs = 60;
    config.time_range.duration_hours = Some(0.5);
    configure(&mut config);
    config.validate().expect("test config must be valid");

    let state = AppState::with_paths(config.clone(), Paths::from_config_dir(&dir.path().join("config")))
        .with_system_actions(false);
    (Night { _dir: dir, capture, state, system: SystemMock::new() }, config)
}

/// Network mock still visible to the test once given to the orchestrator.
struct Shared(Arc<NetworkMock>);
#[async_trait::async_trait]
impl NetworkApPort for Shared {
    async fn start_ap(&self, s: &str, p: &str, c: u32) -> Result<(), aurion::ports::NetworkError> { self.0.start_ap(s, p, c).await }
    async fn stop_ap(&self) -> Result<(), aurion::ports::NetworkError> { self.0.stop_ap().await }
    fn is_ap_active(&self) -> bool { self.0.is_ap_active() }
}

fn clock() -> Arc<TokioClock> {
    Arc::new(TokioClock::new(utc(jiff::civil::date(2026, 1, 15).at(21, 0, 0, 0))))
}

/// Images of every night folder (`sessions/<night>/JPG|RAW`), by name.
fn images(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = image_paths(dir)
        .into_iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    v.sort();
    v
}

fn image_paths(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(nights) = std::fs::read_dir(dir.join("sessions")) else { return out };
    for night in nights.filter_map(|e| e.ok()) {
        for sub in ["JPG", "RAW"] {
            let Ok(rd) = std::fs::read_dir(night.path().join(sub)) else { continue };
            out.extend(rd.filter_map(|e| e.ok()).map(|e| e.path())
                .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("aurora_")));
        }
    }
    assert!(std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok())
        .all(|e| !e.file_name().to_string_lossy().starts_with("aurora_")), "nothing written at the root of the key");
    out
}

/// Path of an image in its night folder.
fn image_path(dir: &Path, name: &str) -> PathBuf {
    image_paths(dir).into_iter().find(|p| p.file_name().unwrap() == name).expect("image in a night folder")
}

/// Capture-time thumbnail of an image.
fn thumb_path(dir: &Path, name: &str) -> PathBuf {
    image_path(dir, name).parent().unwrap().parent().unwrap().join("thumbs").join(name)
}

fn session_events(capture: &Path) -> Vec<serde_json::Value> {
    let sessions = capture.join("sessions");
    let dir = std::fs::read_dir(&sessions).unwrap().next().expect("one session").unwrap().path();
    std::fs::read_to_string(dir.join("event.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

async fn run_night(night: &Night, camera: CameraMock, storage: StorageMock, clock: Arc<dyn ClockPort>) {
    storage.mount().await.unwrap();
    *night.state.phase.write().await = Phase::Disconnect; // user clicked "Déconnexion"
    let orch = Orchestrator::new(night.state.clone(), camera, storage, night.system.clone()).with_clock(clock);
    tokio::time::timeout(std::time::Duration::from_secs(48 * 3600), orch.run())
        .await
        .expect("the night must end by itself")
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn safe_mode_captures_all_night_then_powers_off() {
    let (night, _) = setup(|_| {});
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock()).await;

    let files = images(&night.capture);
    // 30 min at one frame every 10 s ≈ 180 frames
    assert!((170..=182).contains(&files.len()), "got {} frames", files.len());
    assert!(files.iter().all(|f| f.ends_with(".jpg") && !f.contains("_AURORA")));
    // Every file is a real JPEG with its thumbnail
    let first = std::fs::read(image_path(&night.capture, &files[0])).unwrap();
    assert!(image::load_from_memory(&first).is_ok());
    assert!(thumb_path(&night.capture, &files[0]).exists());
    // One NDJSON event per frame
    assert_eq!(session_events(&night.capture).len(), files.len());
    assert_eq!(night.state.current_phase().await, Phase::Shutdown);
    assert_eq!(night.system.shutdown_count(), 1, "the Pi powers off at the end of the night");
}

#[tokio::test(start_paused = true)]
async fn filter_mode_starts_capturing_after_confirmed_aurora() {
    let (night, _) = setup(|c| {
        c.detection.detection_capture_enabled = true;
        c.detection.consecutive_required = 2;
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Intermittent), storage, clock()).await;

    let files = images(&night.capture);
    assert!(!files.is_empty(), "aurora must trigger the RUN phase");
    assert!(files.iter().any(|f| f.contains("_AURORA")), "frames with aurora are tagged");
    let events = session_events(&night.capture);
    let first_run = events.iter().position(|e| e["phase"] == "Run").expect("Run phase logged");
    assert!(first_run >= 2, "at least two WATCH frames before RUN");
    assert!(events[..first_run].iter().all(|e| e["phase"] == "Watch"));
    assert_eq!(night.system.shutdown_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn filter_mode_dark_night_saves_nothing() {
    let (night, _) = setup(|c| c.detection.detection_capture_enabled = true);
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock()).await;

    assert!(images(&night.capture).is_empty(), "no aurora → no image");
    let events = session_events(&night.capture);
    // Watch interval 60 s during 30 min
    assert!((25..=31).contains(&events.len()), "{} watch frames", events.len());
    assert!(events.iter().all(|e| e["phase"] == "Watch" && e["aurora_detected"] == false));
    // Non-regression: the session of a night without aurora keeps its log
    // (the gallery used to delete such folders).
    assert!(night.capture.join("sessions").read_dir().unwrap().count() == 1);
}

#[tokio::test(start_paused = true)]
async fn time_range_mode_waits_for_start_and_stops_at_end() {
    let clock = clock();
    let now = clock.now_local();
    let (night, _) = setup(|c| {
        c.time_range.duration_hours = None;
        c.time_range.start = plus_secs(&now, 20 * 60).time();
        c.time_range.end = plus_secs(&now, 50 * 60).time();
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock.clone()).await;

    let files = images(&night.capture);
    assert!((170..=182).contains(&files.len()), "30 min window → ~180 frames, got {}", files.len());
    let elapsed = secs_between(&now, &clock.now_local());
    assert!((50 * 60..53 * 60).contains(&elapsed), "ended after {} s", elapsed);
    // No frame taken before the start of the window
    let first_ts = CivilDateTime::strptime("%Y%m%d_%H%M%S", &files[0][7..22]).unwrap();
    assert!(first_ts >= plus_secs(&now, 20 * 60 - 1).datetime());
}

#[tokio::test(start_paused = true)]
async fn camera_failures_are_retried_and_the_night_continues() {
    let (night, _) = setup(|_| {});
    let storage = StorageMock::new(night.capture.clone());
    // Calibration (all its frames) + 7 more captures fail → one short recovery pause
    let fails = aurion::core::exposure::CALIBRATION_MAX_FRAMES + 7;
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark).fail_next(fails), storage, clock()).await;
    let files = images(&night.capture);
    assert!(files.len() > 100, "capture must resume after camera errors, got {}", files.len());
    let logs = night.state.log_buffer.read().await.join("\n");
    assert!(logs.contains("erreurs consecutives (JPG) - pause 30 s"), "the recovery pause is logged");
}

#[tokio::test(start_paused = true)]
async fn missing_camera_never_crashes() {
    let (night, _) = setup(|c| c.time_range.duration_hours = Some(0.2));
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::disconnected(), storage, clock()).await;
    assert!(images(&night.capture).is_empty());
    assert_eq!(night.system.shutdown_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn full_disk_stops_the_session_safely() {
    let (night, _) = setup(|c| c.time_range.duration_hours = Some(8.0));
    let storage = StorageMock::will_fill(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock()).await;
    let files = images(&night.capture);
    assert!(files.len() < 8 * 360, "must stop before the end of the 8 h timer");
    let logs = night.state.log_buffer.read().await.join("\n");
    assert!(logs.contains("Stockage critique"), "{}", logs);
    assert_eq!(night.system.shutdown_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_small_key_keeps_its_room_for_the_raw_of_the_auroras() {
    // RAW all night fills this key after 1 h 45, when the aurora starts
    let run = |total: u64| async move {
        let (night, _) = setup(|c| {
            c.capture.output_format = OutputFormat::RawDng;
            c.capture.capture_interval_secs = 30;
            c.time_range.duration_hours = Some(2.0);
        });
        let storage = StorageMock::with_capacity(night.capture.clone(), total);
        let camera = CameraMock::with_pattern(SkyPattern::Burst { from: 208, to: 228 }).with_dng_output();
        run_night(&night, camera, storage, clock()).await;
        let files = images(&night.capture);
        let logs = night.state.log_buffer.read().await.join("\n");
        let report = aurion::core::night_report::NightReport::load(&night.state.paths.night_report).unwrap();
        (files, logs, report)
    };
    let (files, logs, report) = run(82_000_000).await;
    assert_eq!(report.stop, aurion::core::night_report::StopReason::TimeUp, "{:?} {} files", report, files.len());
    assert_eq!(files.iter().filter(|f| f.ends_with("_AURORA.dng")).count(), 20, "every aurora in RAW");
    assert!(files.iter().any(|f| f.ends_with(".jpg")) && !files.iter().any(|f| f.ends_with("_AURORA.jpg")));
    // One photo per frame number, without a gap, and the first ones are still there
    let numbers: Vec<&str> = files.iter().map(|f| &f[23..28]).collect();
    assert!(numbers.iter().enumerate().all(|(i, n)| n.parse() == Ok(i)), "no gap, no double");
    assert!(files[0].ends_with(".dng"));
    assert_eq!(logs.matches("RAW réservé aux aurores").count(), 1);
    assert!(report.problems().iter().any(|p| p.contains("seules les aurores ont été gardées en RAW")), "{:?}", report.problems());

    // A key with room for the night: RAW only, nothing to report
    let (files, _, report) = run(2_000_000_000).await;
    assert!(files.iter().all(|f| f.ends_with(".dng")));
    assert_eq!(report.raw_for_auroras_epoch_ms, None);
}

#[tokio::test(start_paused = true)]
async fn an_aurora_all_night_on_a_small_key_does_not_stop_the_camera() {
    // An aurora from start to end (or a town taken for one): the RAW alone
    // fill this key before the end
    let (night, _) = setup(|c| {
        c.capture.output_format = OutputFormat::RawDng;
        c.capture.capture_interval_secs = 30;
        c.time_range.duration_hours = Some(2.0);
    });
    let storage = StorageMock::with_capacity(night.capture.clone(), 60_000_000);
    let camera = CameraMock::with_pattern(SkyPattern::Burst { from: 0, to: 100_000 }).with_dng_output();
    run_night(&night, camera, storage, clock()).await;
    let files = images(&night.capture);
    let report = aurion::core::night_report::NightReport::load(&night.state.paths.night_report).unwrap();
    assert_eq!(report.stop, aurion::core::night_report::StopReason::TimeUp, "{:?} {} files", report, files.len());
    assert!(files.iter().any(|f| f.ends_with("_AURORA.dng")) && files.last().unwrap().ends_with("_AURORA.jpg"), "{:?}", files.last());
    assert!(report.problems().iter().any(|p| p.contains("aurores comprises")), "{:?}", report.problems());
}

#[tokio::test(start_paused = true)]
async fn raw_mode_saves_dng_files() {
    let (night, _) = setup(|c| {
        c.capture.output_format = OutputFormat::RawAndJpg;
        c.time_range.duration_hours = Some(0.1);
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock()).await;
    let files = images(&night.capture);
    let dng = files.iter().filter(|f| f.ends_with(".dng")).count();
    let jpg = files.iter().filter(|f| f.ends_with(".jpg")).count();
    assert!(dng > 0 && dng == jpg, "RAW+JPG pairs: {} dng / {} jpg", dng, jpg);
}

#[tokio::test(start_paused = true)]
async fn raw_night_dngs_are_readable_and_camera_metadata_is_logged() {
    let (mut night, _) = setup(|c| {
        c.capture.output_format = OutputFormat::RawDng;
        c.time_range.duration_hours = Some(0.1);
    });
    night.system = SystemMock::new().with_temperature(55.0);
    let storage = StorageMock::new(night.capture.clone());
    let camera = CameraMock::with_pattern(SkyPattern::Aurora).with_dng_output().with_reported_metadata(28.0);
    run_night(&night, camera, storage, clock()).await;

    // Every saved DNG is a real CFA image that the RAW chain can read
    let dngs: Vec<_> = image_paths(&night.capture).into_iter().filter(|p| p.extension().unwrap() == "dng").collect();
    assert!(!dngs.is_empty());
    for p in &dngs {
        let mut r = aurion::core::dng::DngReader::open(p).unwrap();
        let info = r.info().clone();
        assert_eq!((info.width, info.height, info.bayer_pattern().as_deref()), (320, 240, Some("RGGB")));
        let mut row = vec![0u16; 320];
        r.read_rows(10, 1, &mut row).unwrap();
        assert!(row.iter().all(|&v| (256..=4095).contains(&v)));
    }
    // event.jsonl carries what the camera reported
    let events = session_events(&night.capture);
    assert!(events.iter().all(|e| e["sensor_temp_c"] == 28.0 && e["digital_gain"] == 1.0), "{:?}", events.first());
    assert!(events.iter().all(|e| e["exposure_applied_us"] == e["exposure_us"]));
    // The darks reminder uses the sensor temperature, not the processor one
    let r = aurion::core::dark_reminder::DarkReminder::load(&night.state.paths.dark_reminder).unwrap();
    assert_eq!(r.temp_c, Some(28.0));
    assert_eq!(r.temp_source.as_deref(), Some("capteur"));
    // Siril script of the night, pointing to the master dark to make
    let name = std::fs::read_dir(night.capture.join("sessions")).unwrap().next().unwrap().unwrap().file_name();
    let script = std::fs::read_to_string(night.capture.join("sessions").join(&name).join("calibrer.ssf")).unwrap();
    let dark = format!("master_dark_ISO{}_{}_T30.fits", r.iso, aurion::core::master_dark::shutter_label(r.shutter_us));
    assert!(script.contains(&format!("-dark=../../../darks/master/{} -cc=dark -cfa", dark)), "{}", script);
    assert!(script.contains("n'existe pas encore"), "{}", script);
}

#[tokio::test(start_paused = true)]
async fn hot_reload_of_capture_interval() {
    let (night, _) = setup(|c| c.time_range.duration_hours = Some(1.0));
    let storage = StorageMock::new(night.capture.clone());
    let state = night.state.clone();
    // After 30 min the user slows the timelapse down to one frame per minute
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(30 * 60)).await;
        state.config.write().await.capture.capture_interval_secs = 60;
    });
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock()).await;
    let n = images(&night.capture).len();
    // ~180 frames in the first half hour + ~30 in the second
    assert!((200..=220).contains(&n), "got {} frames", n);
}

#[tokio::test(start_paused = true)]
async fn shutdown_signal_before_disconnect_exits_immediately() {
    let (night, _) = setup(|_| {});
    let storage = StorageMock::new(night.capture.clone());
    *night.state.phase.write().await = Phase::Shutdown;
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock());
    tokio::time::timeout(std::time::Duration::from_secs(5), orch.run()).await.unwrap().unwrap();
    assert!(images(&night.capture).is_empty());
    assert_eq!(night.system.shutdown_count(), 0, "a service stop must not power the Pi off");
}

#[tokio::test(start_paused = true)]
async fn hotspot_is_switched_off_when_the_night_starts() {
    let (night, _) = setup(|c| c.time_range.duration_hours = Some(0.05));
    let network = NetworkMock::new();
    network.start_ap("Aurion", "aurora2024", 6).await.unwrap();
    let storage = StorageMock::new(night.capture.clone());
    storage.mount().await.unwrap();
    *night.state.phase.write().await = Phase::Disconnect;

    let shared = Arc::new(network);
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock())
        .with_network(Box::new(Shared(shared.clone())));
    orch.run().await.unwrap();
    assert!(!shared.is_ap_active());
}

// ─── Photo quality: Pi-like captures (full JPEG + EXIF thumbnail) ────

fn saved_jpeg(capture: &Path, name: &str) -> Vec<u8> {
    std::fs::read(image_path(capture, name)).unwrap()
}

#[tokio::test(start_paused = true)]
async fn pi_captures_are_saved_untouched_with_exif_thumbnail() {
    let (night, _) = setup(|c| {
        c.capture.output_format = OutputFormat::RawAndJpg;
        c.time_range.duration_hours = Some(0.02);
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Aurora).with_jpeg_output(), storage, clock()).await;

    let files = images(&night.capture);
    let jpg = files.iter().find(|f| f.ends_with(".jpg")).expect("a JPEG");
    let data = saved_jpeg(&night.capture, jpg);
    let full = image::load_from_memory(&data).unwrap();
    assert_eq!((full.width(), full.height()), (1280, 960), "full resolution kept");
    let thumb = aurion::core::jpeg::exif_thumbnail(&data).expect("EXIF thumbnail kept");
    // Gallery thumbnail = the EXIF thumbnail itself (no re-encoding)
    assert_eq!(std::fs::read(thumb_path(&night.capture, jpg)).unwrap(), thumb);
    assert!(files.iter().any(|f| f.ends_with(".dng")));
}

#[tokio::test(start_paused = true)]
async fn hot_pixel_correction_on_jpeg_keeps_exif() {
    let (night, _) = setup(|c| {
        c.capture.denoise.hot_pixels = true;
        c.time_range.duration_hours = Some(0.01);
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark).with_jpeg_output(), storage, clock()).await;
    let files = images(&night.capture);
    let data = saved_jpeg(&night.capture, &files[0]);
    assert!(aurion::core::jpeg::exif_thumbnail(&data).is_some(), "EXIF must survive re-encoding");
    let rgb = image::load_from_memory(&data).unwrap().to_rgb8();
    let saturated = rgb.pixels().filter(|p| p.0.iter().all(|&v| v > 240)).count();
    assert!(saturated < aurion::adapters::pc::camera_mock::MOCK_HOT_PIXELS / 5, "{} hot pixels left", saturated);
}

#[tokio::test(start_paused = true)]
async fn stacking_produces_one_extra_image_every_n_frames() {
    let (night, _) = setup(|c| {
        c.capture.denoise.stack_frames = 4;
        c.time_range.duration_hours = Some(0.05); // 3 min → ~18 frames
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Aurora).with_jpeg_output(), storage, clock()).await;
    let files = images(&night.capture);
    let stacks: Vec<_> = files.iter().filter(|f| f.contains("_STACK4")).collect();
    let singles = files.iter().filter(|f| !f.contains("_STACK")).count();
    assert_eq!(stacks.len(), singles / 4, "{} stacks for {} frames", stacks.len(), singles);
    let img = image::load_from_memory(&saved_jpeg(&night.capture, stacks[0])).unwrap();
    assert_eq!(img.width(), 1280);
    // The mock sky has no stars: every stack is built without alignment,
    // and session.log says why
    let name = std::fs::read_dir(night.capture.join("sessions")).unwrap().next().unwrap().unwrap().file_name();
    let log = std::fs::read_to_string(night.capture.join("sessions").join(&name).join("session.log")).unwrap();
    assert!(log.contains("étoiles (8 minimum), pile empilée sans recalage"), "{}", log);
    assert!(log.contains("_STACK4_AURORA.jpg : 4 images sur 4"), "{}", log);
}

#[tokio::test(start_paused = true)]
async fn exposure_lock_keeps_the_timelapse_flicker_free() {
    let (night, _) = setup(|c| {
        c.exposure.lock_in_run = true;
        c.time_range.duration_hours = Some(0.1);
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Intermittent), storage, clock()).await;
    let events = session_events(&night.capture);
    let run: Vec<_> = events.iter().filter(|e| e["phase"] == "Run").collect();
    assert!(run.len() > 20);
    assert!(run.windows(2).all(|w| w[0]["exposure_us"] == w[1]["exposure_us"] && w[0]["iso"] == w[1]["iso"]),
        "exposure must not change during RUN");
}

#[tokio::test(start_paused = true)]
async fn strongest_auroras_are_ranked_from_the_night_log() {
    let (night, _) = setup(|c| {
        c.capture.output_format = OutputFormat::RawAndJpg;
        c.time_range.duration_hours = Some(0.05);
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Intermittent), storage, clock()).await;
    let events = session_events(&night.capture);
    assert!(events.iter().all(|e| e["frame_number"].is_u64()), "every saved frame is numbered");

    let best = aurion::web::gallery::best_auroras(&night.capture, 5);
    assert!(!best.is_empty() && best.len() <= 5);
    assert!(best.windows(2).all(|w| w[0].score >= w[1].score), "sorted by score");
    assert!(best.iter().all(|b| b.score > 0.0 && b.dng.is_some() && b.jpg.is_some()));
}

// ─── Resume after a power cut ───────────────────────────────

use aurion::core::night::{NightMarker, RESUME_DELAY_SECS};

fn interrupted_marker(night: &Night, clock: &TokioClock, started_hours_ago: f64, duration: f64) -> PathBuf {
    let started = plus_secs(&clock.now_local(), -((started_hours_ago * 3600.0) as i64));
    let path = night.state.paths.night_marker.clone();
    NightMarker::new(started, Some(duration)).save(&path).unwrap();
    path
}

#[tokio::test(start_paused = true)]
async fn interrupted_night_resumes_alone_for_the_remaining_time() {
    let (night, _) = setup(|_| {});
    let clock = clock();
    let marker = interrupted_marker(&night, &clock, 1.0, 2.0); // 1 h left
    let storage = StorageMock::new(night.capture.clone());
    storage.mount().await.unwrap();
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock.clone());
    let run = tokio::spawn(async move { orch.run().await });

    // Nobody touches the phone: the hotspot waits, then the night resumes
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    assert_eq!(night.state.current_phase().await, Phase::Arm);
    let left = night.state.resume_at.read().await.expect("resume pending");
    assert!(left.saturating_duration_since(tokio::time::Instant::now()).as_secs() <= RESUME_DELAY_SECS - 60);

    tokio::time::timeout(std::time::Duration::from_secs(48 * 3600), run).await.unwrap().unwrap().unwrap();
    let files = images(&night.capture);
    // The planned end does not move: 1 h left minus the 5 min wait = 55 min
    // at one frame every 10 s (not the configured 0.5 h, not the full 2 h)
    assert!((310..=332).contains(&files.len()), "got {} frames", files.len());
    assert_eq!(night.system.shutdown_count(), 1);
    assert!(!marker.exists(), "finished night leaves no marker");
}

#[tokio::test(start_paused = true)]
async fn interrupted_night_can_be_cancelled_from_the_phone() {
    let (night, _) = setup(|_| {});
    let clock = clock();
    let marker = interrupted_marker(&night, &clock, 1.0, 6.0);
    let storage = StorageMock::new(night.capture.clone());
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock.clone());
    let run = tokio::spawn(async move { orch.run().await });

    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
    let server = axum_test::TestServer::new(aurion::web::build_router(night.state.clone())).unwrap();
    let pf: serde_json::Value = server.get("/api/preflight").await.json();
    assert!(pf["resume_in_secs"].as_u64().unwrap() > 200, "{}", pf);
    server.post("/api/night/resume/cancel").await.assert_status_ok();
    server.post("/api/night/resume/cancel").await.assert_status(axum::http::StatusCode::CONFLICT);

    tokio::time::sleep(std::time::Duration::from_secs(2 * RESUME_DELAY_SECS)).await;
    assert_eq!(night.state.current_phase().await, Phase::Arm, "back to normal: waits for the user");
    assert!(!marker.exists());
    assert!(images(&night.capture).is_empty());
    run.abort();
}

#[tokio::test(start_paused = true)]
async fn finished_night_marker_is_ignored() {
    let (night, _) = setup(|_| {});
    let clock = clock();
    let marker = interrupted_marker(&night, &clock, 7.0, 6.0); // ended 1 h ago
    let storage = StorageMock::new(night.capture.clone());
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock.clone());
    let run = tokio::spawn(async move { orch.run().await });
    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
    assert!(night.state.resume_at.read().await.is_none());
    assert!(!marker.exists());
    assert_eq!(night.state.current_phase().await, Phase::Arm);
    run.abort();
}

#[tokio::test(start_paused = true)]
async fn night_marker_exists_during_the_night_only() {
    let (night, _) = setup(|_| {});
    let marker = night.state.paths.night_marker.clone();
    let storage = StorageMock::new(night.capture.clone());
    storage.mount().await.unwrap();
    *night.state.phase.write().await = Phase::Disconnect;
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock());
    let run = tokio::spawn(async move { orch.run().await });
    tokio::time::sleep(std::time::Duration::from_secs(600)).await;
    assert!(marker.exists(), "written when the night starts");
    tokio::time::timeout(std::time::Duration::from_secs(48 * 3600), run).await.unwrap().unwrap().unwrap();
    assert!(!marker.exists(), "removed at the normal end");
}

// ─── Night folders, aurora index, RAW during auroras ────────

#[tokio::test(start_paused = true)]
async fn each_night_has_its_folder_with_raw_jpg_and_aurora_index() {
    let (night, _) = setup(|c| {
        c.capture.output_format = OutputFormat::RawAndJpg;
        c.time_range.duration_hours = Some(0.05);
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Aurora), storage, clock()).await;

    let nights: Vec<PathBuf> = std::fs::read_dir(night.capture.join("sessions")).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(nights.len(), 1);
    let dir = &nights[0];
    let jpg = std::fs::read_dir(dir.join("JPG")).unwrap().count();
    let raw = std::fs::read_dir(dir.join("RAW")).unwrap().count();
    assert!(jpg > 10 && jpg == raw, "{} JPG / {} RAW", jpg, raw);
    assert_eq!(std::fs::read_dir(dir.join("thumbs")).unwrap().count(), jpg);
    let csv = std::fs::read_to_string(dir.join("aurores.csv")).expect("aurora index written at the end of the night");
    assert_eq!(csv.lines().next(), Some("image;heure;score;couleur;jpg;raw"));
    assert_eq!(csv.lines().count(), jpg + 1, "one line per aurora frame");
    assert!(csv.lines().nth(1).unwrap().ends_with(".dng"));
}

#[tokio::test(start_paused = true)]
async fn raw_only_during_auroras_saves_the_key() {
    let (night, _) = setup(|c| c.capture.output_format = OutputFormat::JpgAuroraRaw); // 30 min
    let storage = StorageMock::new(night.capture.clone());
    // 3 calibration frames, then an aurora on camera frames 10..20 only
    run_night(&night, CameraMock::with_pattern(SkyPattern::Burst { from: 10, to: 20 }), storage, clock()).await;

    let files = images(&night.capture);
    let jpgs: Vec<&String> = files.iter().filter(|f| f.ends_with(".jpg")).collect();
    let dngs: Vec<&String> = files.iter().filter(|f| f.ends_with(".dng")).collect();
    assert!((170..=182).contains(&jpgs.len()), "JPEG all night: {}", jpgs.len());
    // RAW from the first aurora frame until 10 min (60 frames) after the last one
    assert!((60..=75).contains(&dngs.len()), "{} RAW", dngs.len());
    let first_dng = aurion::core::layout::parse_frame_number(dngs[0]).unwrap();
    let first_aurora = jpgs.iter().find(|f| f.contains("_AURORA")).map(|f| aurion::core::layout::parse_frame_number(f).unwrap()).unwrap();
    assert_eq!(first_dng, first_aurora, "no RAW before the aurora");
    assert!(dngs.iter().all(|d| jpgs.iter().any(|j| j.trim_end_matches(".jpg") == d.trim_end_matches(".dng"))),
        "every RAW has its JPEG twin (same name)");
}

#[tokio::test(start_paused = true)]
async fn resumed_night_continues_in_the_same_folder_and_numbering() {
    let (night, _) = setup(|_| {});
    let clock = clock();
    // Names in local time, like the camera writes them (any TZ of the machine)
    let now = clock.now_local();
    let started = plus_secs(&now, -3600);
    let session = started.strftime("%Y-%m-%d_%H-%M").to_string();
    let saved = plus_secs(&now, -60).strftime("%Y%m%d_%H%M%S").to_string();
    let partial = plus_secs(&now, -50).strftime("%Y%m%d_%H%M%S").to_string();
    let previous = night.capture.join("sessions").join(&session);
    std::fs::create_dir_all(previous.join("JPG")).unwrap();
    std::fs::write(previous.join(format!("JPG/aurora_{saved}_00041.jpg")), b"x").unwrap();
    std::fs::write(previous.join(format!("JPG/.aurora_{partial}_00042.jpg.part")), b"half").unwrap();
    let mut marker = NightMarker::new(started, Some(1.5));
    marker.session = Some(session);
    marker.save(&night.state.paths.night_marker).unwrap();

    let storage = StorageMock::new(night.capture.clone());
    storage.mount().await.unwrap();
    *night.state.phase.write().await = Phase::Disconnect; // "Reprendre maintenant"
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock.clone());
    tokio::time::timeout(std::time::Duration::from_secs(48 * 3600), orch.run()).await.unwrap().unwrap();

    assert_eq!(std::fs::read_dir(night.capture.join("sessions")).unwrap().count(), 1, "no second folder");
    assert!(!previous.join(format!("JPG/.aurora_{partial}_00042.jpg.part")).exists(), "power-cut leftovers cleaned");
    let files = images(&night.capture);
    let numbers: Vec<u64> = files.iter().map(|f| aurion::core::layout::parse_frame_number(f).unwrap()).collect();
    assert_eq!(numbers[0], 41);
    assert_eq!(numbers[1], 42, "numbering continues after the last saved frame");
    assert!(numbers.windows(2).all(|w| w[1] == w[0] + 1), "no duplicate or gap");
}

// ─── Expedition: nights without anyone touching the camera ──

fn range_from(clock: &TokioClock, start_in_min: i64, len_min: i64) -> (Time, Time) {
    let now = clock.now_local();
    (plus_secs(&now, start_in_min * 60).time(), plus_secs(&now, (start_in_min + len_min) * 60).time())
}

#[tokio::test(start_paused = true)]
async fn expedition_starts_alone_once_nobody_uses_the_interface() {
    let (night, _) = setup(|c| c.expedition.enabled = true);
    night.state.time_synced.store(true, std::sync::atomic::Ordering::Relaxed); // a phone set the clock
    let storage = StorageMock::new(night.capture.clone());
    storage.mount().await.unwrap();
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock());
    let run = tokio::spawn(async move { orch.run().await });

    tokio::time::sleep(std::time::Duration::from_secs(240)).await;
    assert_eq!(night.state.current_phase().await, Phase::Arm);
    assert!(matches!(*night.state.auto_start.read().await, aurion::web::AutoStart::At(_)));
    night.state.touch(); // the photographer checks the framing once more
    tokio::time::sleep(std::time::Duration::from_secs(240)).await;
    assert_eq!(night.state.current_phase().await, Phase::Arm, "activity postpones the start");
    tokio::time::sleep(std::time::Duration::from_secs(90)).await;
    assert_ne!(night.state.current_phase().await, Phase::Arm, "5 min without activity: the night starts");

    tokio::time::timeout(std::time::Duration::from_secs(48 * 3600), run).await.unwrap().unwrap().unwrap();
    assert!((170..=182).contains(&images(&night.capture).len()));
    assert_eq!(night.system.shutdown_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn expedition_never_starts_alone_with_an_unknown_clock() {
    let (night, _) = setup(|c| c.expedition.enabled = true);
    let storage = StorageMock::new(night.capture.clone());
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock());
    let run = tokio::spawn(async move { orch.run().await });
    tokio::time::sleep(std::time::Duration::from_secs(1800)).await;
    assert_eq!(night.state.current_phase().await, Phase::Arm);
    assert!(matches!(*night.state.auto_start.read().await, aurion::web::AutoStart::Blocked(_)));
    // The phone connects and sets the clock (an API request): the countdown starts
    night.state.time_synced.store(true, std::sync::atomic::Ordering::Relaxed);
    night.state.touch();
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert!(matches!(*night.state.auto_start.read().await, aurion::web::AutoStart::At(_)));
    run.abort();
}

#[tokio::test(start_paused = true)]
async fn expedition_waits_for_the_camera() {
    let (night, _) = setup(|c| c.expedition.enabled = true);
    night.state.time_synced.store(true, std::sync::atomic::Ordering::Relaxed);
    *night.state.camera_check.write().await = Some((std::time::Instant::now(), false));
    let storage = StorageMock::new(night.capture.clone());
    storage.mount().await.unwrap();
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock());
    let run = tokio::spawn(async move { orch.run().await });
    tokio::time::sleep(std::time::Duration::from_secs(1800)).await;
    assert_eq!(night.state.current_phase().await, Phase::Arm, "no camera: no night, the Wi-Fi stays on");
    assert!(matches!(*night.state.auto_start.read().await, aurion::web::AutoStart::Blocked(_)));
    // Cable pushed back in
    *night.state.camera_check.write().await = Some((std::time::Instant::now(), true));
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    assert_ne!(night.state.current_phase().await, Phase::Arm);
    run.abort();
}

#[tokio::test(start_paused = true)]
async fn pi5_expedition_programs_its_wake_up_for_the_next_night() {
    let clock = clock();
    let (start, end) = range_from(&clock, 0, 30);
    let (mut night, _) = setup(|c| {
        c.expedition.enabled = true;
        c.time_range.duration_hours = None;
        c.time_range.start = start;
        c.time_range.end = end;
    });
    night.system = SystemMock::with_wake();
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock.clone()).await;
    assert!(!images(&night.capture).is_empty());
    let wakes = night.system.wakes();
    assert_eq!(wakes.len(), 1, "one wake-up programmed");
    let expected = plus_secs(&clock.now_local(), -30 * 60 + 24 * 3600 - 10 * 60).timestamp();
    assert!((wakes[0].as_second() - expected.as_second()).abs() <= 120, "tomorrow, 10 min before the start: {} vs {}", wakes[0], expected);
    assert_eq!(night.system.shutdown_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn pi5_sleeps_until_the_night_then_resumes_by_itself() {
    let clock = clock();
    let (start, end) = range_from(&clock, 5 * 60, 30); // night in 5 h
    let (mut night, _) = setup(|c| {
        c.time_range.duration_hours = None;
        c.time_range.start = start;
        c.time_range.end = end;
    });
    night.system = SystemMock::with_wake();
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock.clone()).await;
    assert!(images(&night.capture).is_empty(), "nothing captured before the night");
    assert_eq!(night.system.shutdown_count(), 1, "powered off instead of idling for 5 h");
    let wake = night.system.wakes()[0];
    assert!(night.state.paths.night_marker.exists(), "the marker brings the night back");

    // The RTC switches the board on: boot, resume window, night
    let until_wake = (wake.as_second() - clock.now_local().timestamp().as_second()) as u64;
    tokio::time::sleep(std::time::Duration::from_secs(until_wake)).await;
    *night.state.phase.write().await = Phase::Arm;
    let storage = StorageMock::new(night.capture.clone());
    storage.mount().await.unwrap();
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock.clone());
    tokio::time::timeout(std::time::Duration::from_secs(48 * 3600), orch.run()).await.unwrap().unwrap();
    let n = images(&night.capture).len();
    assert!((170..=182).contains(&n), "30 min night captured after waking: {}", n);
    assert_eq!(night.system.shutdown_count(), 2);
    assert!(!night.state.paths.night_marker.exists());
}

// ─── RAW only, back to back, watching without RAW ───────────

#[tokio::test(start_paused = true)]
async fn raw_only_back_to_back_follows_the_exposure_time() {
    let (night, _) = setup(|c| {
        c.capture.output_format = OutputFormat::RawDng;
        c.capture.capture_interval_secs = 0;
        c.exposure.shutter_min_us = 5_000_000;
        c.exposure.shutter_max_us = 5_000_000; // fixed 5 s exposure
        c.time_range.duration_hours = Some(0.25);
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark).with_real_exposure(), storage, clock()).await;

    let files = images(&night.capture);
    assert!(files.iter().all(|f| f.ends_with(".dng")), "RAW only: no JPEG saved");
    // 15 min of 5 s exposures back to back: about 180 frames, no pause

    assert!((170..=181).contains(&files.len()), "{} frames", files.len());
    assert!(thumb_path(&night.capture, &files[0]).exists(), "a RAW-only night still has gallery previews");
    let events = session_events(&night.capture);
    let run: Vec<_> = events.iter().filter(|e| e["phase"] == "Run").collect();
    assert!(run.iter().all(|e| e["capture_ms"].as_u64().unwrap() >= 5000), "real capture time logged");
}

#[tokio::test(start_paused = true)]
async fn watching_the_sky_never_captures_raw() {
    let (night, _) = setup(|c| {
        c.capture.output_format = OutputFormat::RawDng;
        c.detection.detection_capture_enabled = true; // FILTER: watch, 1 frame / min
    });
    let storage = StorageMock::new(night.capture.clone());
    let camera = CameraMock::with_pattern(SkyPattern::Dark);
    let raw_calls = camera.raw_calls();
    run_night(&night, camera, storage, clock()).await;
    assert_eq!(raw_calls.load(std::sync::atomic::Ordering::SeqCst), 0, "no RAW readout while nothing is saved");
    assert!(images(&night.capture).is_empty());
}

#[tokio::test(start_paused = true)]
async fn night_power_profiles_follow_the_phase() {
    use aurion::ports::system::PowerProfile;
    let (night, _) = setup(|c| c.detection.detection_capture_enabled = true);
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Intermittent), storage, clock()).await;
    let p = night.system.profiles();
    assert_eq!(p.first(), Some(&PowerProfile::Watch), "watching: CPU at minimum");
    assert!(p.contains(&PowerProfile::Capture), "aurora confirmed: normal CPU for the captures");
}

// ─── Darks reminder (Q2) ───────────────────────────────────

#[tokio::test(start_paused = true)]
async fn end_of_night_writes_the_darks_reminder_with_the_average_settings() {
    let (mut night, _) = setup(|_| {});
    night.system = SystemMock::new().with_temperature(41.3);
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock()).await;

    let r = aurion::core::dark_reminder::DarkReminder::load(&night.state.paths.dark_reminder)
        .expect("reminder written at the end of the night");
    let events: Vec<_> = session_events(&night.capture).into_iter().filter(|e| e["phase"] == "Run").collect();
    assert_eq!(r.frames as usize, events.len(), "one entry per saved frame");
    let avg = |k: &str| events.iter().map(|e| e[k].as_u64().unwrap()).sum::<u64>() as f64 / events.len() as f64;
    assert_eq!(r.iso, avg("iso").round() as u32);
    assert!((r.shutter_us as f64 - avg("exposure_us")).abs() <= 500.0, "{} vs {}", r.shutter_us, avg("exposure_us"));
    assert_eq!(r.temp_c, Some(41.3));
    assert_eq!(r.temp_source.as_deref(), Some("processeur"), "no camera metadata: processor fallback");
    let name = std::fs::read_dir(night.capture.join("sessions")).unwrap().next().unwrap().unwrap().file_name();
    assert_eq!(r.night.as_deref(), name.to_str());
    // The settings are also in session.log, readable on a computer
    let log = std::fs::read_to_string(night.capture.join("sessions").join(&name).join("session.log")).unwrap();
    assert!(log.contains("Darks à faire : ISO"), "{}", log);
}

#[tokio::test(start_paused = true)]
async fn night_without_saved_frame_asks_for_no_darks() {
    let (night, _) = setup(|c| c.detection.detection_capture_enabled = true);
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock()).await;
    assert!(!night.state.paths.dark_reminder.exists(), "no aurora → no RAW to calibrate");
}

// ─── 1.18.0: surface score, Sun/Moon gates, pre-trigger buffer ──────────

/// Night folder of the simulation (one night).
fn night_dir(capture: &Path) -> PathBuf {
    std::fs::read_dir(capture.join("sessions")).unwrap().next().expect("one session").unwrap().path()
}

#[tokio::test(start_paused = true)]
async fn blue_twilight_without_aurora_never_triggers() {
    // A sky purple all over has no contrast: not an aurora, even without a
    // place (before, it triggered)...
    let (night, _) = setup(|c| {
        c.detection.detection_capture_enabled = true;
        c.time_range.duration_hours = Some(0.25);
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Twilight), storage, clock()).await;
    assert!(session_events(&night.capture).iter().all(|e| e["phase"] == "Watch"), "no gate: still no aurora");

    // ...with a place where the Sun is at -3.5° then -8° (latitude 60° N,
    // longitude 75° W, 15/01/2026 21:00 to 21:30 UTC): the gate is in force.
    let (night, _) = setup(|c| {
        c.detection.detection_capture_enabled = true;
        c.location = Some(aurion::core::config::LocationConfig { name: "Test".into(), latitude: 60.0, longitude: -75.0 });
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Twilight), storage, clock()).await;
    assert!(images(&night.capture).is_empty(), "no image saved");
    let events = session_events(&night.capture);
    assert!(events.iter().all(|e| e["phase"] == "Watch" && e["aurora_detected"] == false));
    let sun: Vec<f64> = events.iter().map(|e| e["sun_alt_deg"].as_f64().expect("sun altitude logged")).collect();
    assert!(sun[0] > -6.0 && *sun.last().unwrap() < -6.0, "{:?}", sun);
    assert!(events[0]["detection_suspended"] == true, "bright twilight: suspended");
    assert!(events.last().unwrap()["gate_factor"].as_f64().unwrap() >= 2.0, "nautical twilight: thresholds raised");
    // The reason of the gate is in session.log and in the shared state
    let log = std::fs::read_to_string(night_dir(&night.capture).join("session.log")).unwrap();
    assert!(log.contains("Porte de détection : Soleil à") && log.contains("détection suspendue"), "{}", log);
    assert!(log.contains("Seuils relevés ×2"), "{}", log);
    assert!(night.state.detection_gate.read().await.as_deref().unwrap().contains("crépuscule"));
}

#[tokio::test(start_paused = true)]
async fn faint_aurora_low_on_the_horizon_is_detected_and_captured() {
    let (night, _) = setup(|c| c.detection.detection_capture_enabled = true);
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::LowBand), storage, clock()).await;
    let events = session_events(&night.capture);
    let first = &events[0];
    assert_eq!(first["aurora_detected"], true, "{}", first);
    assert!(first["aurora_score"].as_f64().unwrap() > 1.0, "{}", first);
    assert!(events.iter().any(|e| e["phase"] == "Run"), "confirmed, then captured");
    assert!(images(&night.capture).iter().any(|f| f.contains("_AURORA")));
}

#[tokio::test(start_paused = true)]
async fn aurora_only_mode_keeps_the_frames_before_the_confirmation() {
    // Aurora from the 4th camera frame (index 3; the first ones are the
    // calibration), confirmation after 2 watch frames
    let (night, _) = setup(|c| {
        c.detection.detection_capture_enabled = true;
        c.detection.consecutive_required = 2;
        c.detection.pretrigger_frames = 3;
        c.capture.output_format = OutputFormat::RawDng;
    });
    let storage = StorageMock::new(night.capture.clone());
    let calib = aurion::core::exposure::CALIBRATION_MAX_FRAMES as usize;
    let from = calib + 3;
    run_night(&night, CameraMock::with_pattern(SkyPattern::Burst { from, to: from + 200 }), storage, clock()).await;

    let events = session_events(&night.capture);
    let first_run = events.iter().position(|e| e["phase"] == "Run").expect("RUN after the confirmation");
    // The pre-trigger lines repeat the last watch frames, numbered from 0
    let pre: Vec<&serde_json::Value> = events.iter().filter(|e| e["pretrigger"] == true).collect();
    assert_eq!(pre.len(), 3, "the 3 frames kept in memory");
    let numbers: Vec<u64> = pre.iter().map(|e| e["frame_number"].as_u64().unwrap()).collect();
    assert_eq!(numbers, [0, 1, 2]);
    assert_eq!(events[first_run]["frame_number"], 3, "RUN continues the numbering");
    assert!(pre[1]["aurora_detected"] == true && pre[2]["aurora_detected"] == true);
    // Written on the key as JPEG (the watch reads no RAW), before the first RUN frame
    let files = images(&night.capture);
    let jpgs: Vec<&String> = files.iter().filter(|f| f.ends_with(".jpg")).collect();
    assert_eq!(jpgs.len(), 3, "{:?}", files);
    assert!(jpgs.iter().filter(|f| f.contains("_AURORA")).count() == 2);
    let first_dng = files.iter().filter(|f| f.ends_with(".dng")).min().expect("RAW in RUN");
    assert!(jpgs.iter().all(|j| j[7..22] <= first_dng[7..22]), "earlier: {:?} {}", jpgs, first_dng);
    assert!(thumb_path(&night.capture, jpgs[0]).exists(), "gallery thumbnail");
    let log = std::fs::read_to_string(night_dir(&night.capture).join("session.log")).unwrap();
    assert!(log.contains("Pré-déclenchement : 3 image(s)"), "{}", log);
}

#[tokio::test(start_paused = true)]
async fn watch_thumbnails_and_scores_are_collected_for_the_data_set() {
    let (night, _) = setup(|c| c.detection.detection_capture_enabled = true);
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock()).await;
    let dir = night_dir(&night.capture);
    let events = session_events(&night.capture);
    let thumbs: Vec<String> = events.iter().filter_map(|e| e["watch_thumb"].as_str().map(str::to_string)).collect();
    assert_eq!(thumbs.len(), events.len(), "one per watch frame (every 60 s)");
    for t in &thumbs {
        assert!(t.starts_with("watch/watch_2026"), "{}", t);
        let bytes = std::fs::read(dir.join(t)).unwrap();
        assert!(image::load_from_memory(&bytes).is_ok());
    }
    assert!(events.iter().all(|e| e["area_percent"].is_number() && e["sky_background"].is_number()));
    // Nothing in the gallery: watch thumbnails are not images of the night
    assert!(images(&night.capture).is_empty());
}

#[tokio::test(start_paused = true)]
async fn dusk_to_dawn_follows_the_sun_at_the_chosen_place() {
    // Tromsø, 15/01/2026 from 12:00 UTC: the night starts when the Sun
    // goes below -12° and ends when it comes back above
    let start = utc(jiff::civil::date(2026, 1, 15).at(12, 0, 0, 0));
    let clock = Arc::new(TokioClock::new(start));
    let place = aurion::core::config::LocationConfig { name: "Tromsø (Norvège)".into(), latitude: 69.65, longitude: 18.96 };
    let (night, _) = setup(|c| {
        c.detection.detection_capture_enabled = true;
        c.capture.watch_interval_secs = 600;
        c.time_range.duration_hours = None;
        c.time_range.auto_twilight = true;
        c.location = Some(place.clone());
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock.clone()).await;

    // The night is planned once the 15 s of the disconnection are over
    let from = plus_secs(&start.to_zoned_datetime(aurion::core::time::local_tz()), 15);
    let (dusk, dawn) = aurion::core::sky::night_between(&from, place.place(), -12.0).unwrap();
    let logs = night.state.log_buffer.read().await.join("\n");
    assert!(logs.contains(&format!("Du crépuscule à l'aube (Tromsø (Norvège)) : {} -> {}",
        dusk.strftime("%H:%M"), dawn.strftime("%H:%M"))), "{}", logs);
    let events = session_events(&night.capture);
    let first = CivilDateTime::strptime("%Y-%m-%dT%H:%M:%S", events[0]["timestamp"].as_str().unwrap()).unwrap();
    let last = CivilDateTime::strptime("%Y-%m-%dT%H:%M:%S", events.last().unwrap()["timestamp"].as_str().unwrap()).unwrap();
    // Minutes: the range is kept to the minute
    assert!(first >= plus_secs(&dusk, -60).datetime(), "{} before dusk {}", first, dusk);
    assert!(last <= plus_secs(&dawn, 700).datetime(), "{} after dawn {}", last, dawn);
    assert!(events.iter().all(|e| e["sun_alt_deg"].as_f64().unwrap() < -11.5), "dark sky only");
}

/// Tromsø on 31 March 2027, launched at `hour`:25 UTC, ends around sunrise.
fn sunrise_night(hour: i8) -> (Night, Arc<TokioClock>) {
    let clock = Arc::new(TokioClock::new(utc(jiff::civil::date(2027, 3, 31).at(hour, 25, 0, 0))));
    let (night, _) = setup(|c| {
        c.capture.capture_interval_secs = 120;
        c.capture.watch_interval_secs = 120;
        c.time_range.duration_hours = None;
        c.time_range.auto_twilight = true;
        c.time_range.sunrise_end = true;
        c.location = Some(aurion::core::config::LocationConfig { name: "Tromsø".into(), latitude: 69.65, longitude: 18.96 });
    });
    (night, clock)
}

#[tokio::test(start_paused = true)]
async fn the_night_ends_after_sunrise_when_the_battery_lasts() {
    // Sunrise at 03:50 UTC. Launched at 20:25: 8 h at 7 W, the battery lasts.
    // At 16:25 it does not: 30 min before sunrise.
    for (hour, end, sun) in [(20, "après", 0.0..4.0), (16, "avant", -6.0..-1.5)] {
        let (night, clock) = sunrise_night(hour);
        let storage = StorageMock::new(night.capture.clone());
        run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock.clone()).await;
        let logs = night.state.log_buffer.read().await.join("\n");
        assert!(logs.contains(&format!("30 min {} le lever du soleil", end)), "{}", logs);
        let events = session_events(&night.capture);
        let last = events.last().unwrap()["sun_alt_deg"].as_f64().unwrap();
        assert!(sun.contains(&last), "{} h: Sun at {}", hour, last);
        assert_eq!(night.system.shutdown_count(), 1);
        assert!(!night.state.paths.night_marker.exists());
    }
}

#[tokio::test(start_paused = true)]
async fn a_cut_after_the_planned_end_does_not_wait_for_the_next_evening() {
    let (night, clock) = sunrise_night(20);
    let mut marker = NightMarker::new(plus_secs(&clock.now_local(), -9 * 3600), None);
    marker.end_epoch_ms = Some(plus_secs(&clock.now_local(), -600).timestamp().as_millisecond());
    marker.save(&night.state.paths.night_marker).unwrap();
    let storage = StorageMock::new(night.capture.clone());
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock);
    let run = tokio::spawn(async move { orch.run().await });
    tokio::time::sleep(std::time::Duration::from_secs(1200)).await;
    assert_eq!(night.state.current_phase().await, Phase::Arm, "the page stays reachable");
    assert!(night.state.resume_at.read().await.is_none());
    run.abort();
}

/// Light of a logged frame (exposure × ISO).
fn event_light(e: &serde_json::Value) -> f64 {
    e["exposure_us"].as_f64().unwrap() * e["iso"].as_f64().unwrap()
}

#[tokio::test(start_paused = true)]
async fn aurora_priority_shortens_the_exposure_at_once_then_gives_it_back_slowly() {
    use aurion::core::exposure::{AURORA_CEILING_WEAK_US, CEILING_STEP};
    // Dark sky (the exposure climbs to 30 s and the gain to its maximum),
    // an aurora on 80 camera frames, then the dark sky again
    let (night, _) = setup(|c| c.time_range.duration_hours = Some(0.6));
    let calib = aurion::core::exposure::CALIBRATION_MAX_FRAMES as usize;
    let (from, to) = (calib + 30, calib + 110);
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Burst { from, to }), storage, clock()).await;

    let events = session_events(&night.capture);
    let run: Vec<&serde_json::Value> = events.iter().filter(|e| e["phase"] == "Run").collect();
    assert!(run.len() > 180, "{} frames", run.len());
    let shutter = |e: &serde_json::Value| e["exposure_us"].as_u64().unwrap();
    // The aurora frames (the calibration ends as soon as it converges)
    let first = run.iter().position(|e| e["aurora_detected"] == true).expect("aurora detected");
    let last = run.iter().rposition(|e| e["aurora_detected"] == true).unwrap();
    assert!(last - first + 1 >= 75 && first >= 20, "{}..{}", first, last);
    // Before the aurora: the long exposure, no ceiling logged
    assert_eq!(shutter(run[first]), 30_000_000);
    assert!(run[..first].iter().all(|e| e["shutter_ceiling_us"].is_null()));
    // During the aurora: 8 s or less from the very next frame, ceiling and
    // target logged
    assert!(shutter(run[first + 1]) <= AURORA_CEILING_WEAK_US, "{}", run[first + 1]);
    let aurora = &run[first + 1..=last];
    assert!(aurora.iter().all(|e| e["aurora_detected"] == true));
    let shortest = aurora.iter().map(|e| shutter(e)).min().unwrap();
    assert!(shortest <= AURORA_CEILING_WEAK_US, "shortest {} µs", shortest);
    assert!(aurora[10]["shutter_ceiling_us"].as_u64().unwrap() < 30_000_000);
    assert!(aurora[10]["shutter_ceiling_target_us"].as_u64().unwrap() <= AURORA_CEILING_WEAK_US);
    // After: back to the long exposure
    assert_eq!(shutter(run.last().unwrap()), 30_000_000, "{}", run.last().unwrap());
    assert!(run.last().unwrap()["shutter_ceiling_us"].is_null());
    // No other jump: a third of a stop of exposure, the RUN limits of light
    // (+3 % / -5 % per frame by default)
    for (i, w) in run.windows(2).enumerate() {
        if i == first {
            continue; // the start of the aurora
        }
        let s = shutter(w[1]) as f64 / shutter(w[0]) as f64;
        assert!((1.0 / CEILING_STEP - 1e-3..=CEILING_STEP + 1e-3).contains(&s), "exposure ×{:.3}: {} -> {}", s, w[0], w[1]);
        let l = event_light(w[1]) / event_light(w[0]);
        assert!((0.95 - 1e-3..=1.03 + 1e-3).contains(&l), "light ×{:.3}: {} -> {}", l, w[0], w[1]);
    }
    // The reasons are in session.log
    let log = std::fs::read_to_string(night_dir(&night.capture).join("session.log")).unwrap();
    for line in ["Priorité aurore : active, pose longue jusqu'à 30 s", "Priorité aurore : aurore détectée",
        "Priorité aurore : plus d'aurore détectée, retour progressif vers la pose de 30 s", "Priorité aurore : pose longue retrouvée"] {
        assert!(log.contains(line), "{} missing:\n{}", line, log);
    }
    assert!(night.state.exposure_program.read().await.is_none(), "nothing on the home screen after the night");

    // Turned off: the exposure never leaves 30 s
    let (night, _) = setup(|c| {
        c.time_range.duration_hours = Some(0.6);
        c.exposure.aurora_priority = false;
    });
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Burst { from, to }), storage, clock()).await;
    let events = session_events(&night.capture);
    assert!(events.iter().filter(|e| e["phase"] == "Run").all(|e| shutter(e) == 30_000_000 && e["shutter_ceiling_us"].is_null()));
}

#[tokio::test(start_paused = true)]
async fn twilight_ramp_starts_at_the_nautical_twilight_and_locks_once_the_sun_is_low() {
    // Grenoble, 15/01/2026 from 15:00 UTC: sunset, then the night
    let start = utc(jiff::civil::date(2026, 1, 15).at(15, 0, 0, 0));
    let dusk_clock = Arc::new(TokioClock::new(start));
    let place = aurion::core::config::LocationConfig { name: "Grenoble".into(), latitude: 45.19, longitude: 5.72 };
    let from = plus_secs(&start.to_zoned_datetime(aurion::core::time::local_tz()), 15);
    let (dusk, _) = aurion::core::sky::night_between(&from, place.place(), -6.0).unwrap();
    let (low, _) = aurion::core::sky::night_between(&from, place.place(), aurion::core::sky::LOCK_SUN_DEG).unwrap();
    // The simulated light falls until the Sun reaches -15°, then stays
    let dark_after_secs = secs_between(&dusk, &low) as u64;
    let (night, _) = setup(|c| {
        c.exposure.lock_in_run = true;
        c.capture.capture_interval_secs = 120;
        c.capture.watch_interval_secs = 600;
        c.time_range.duration_hours = None;
        c.time_range.auto_twilight = true;
        c.time_range.nautical_start = true;
        c.location = Some(place.clone());
    });
    let storage = StorageMock::new(night.capture.clone());
    let camera = CameraMock::with_pattern(SkyPattern::Dusk { halving_secs: 900, dark_after_secs });
    run_night(&night, camera, storage, dusk_clock).await;

    let logs = night.state.log_buffer.read().await.join("\n");
    assert!(logs.contains(&format!("Du crépuscule nautique à l'aube (Grenoble) : {}", dusk.strftime("%H:%M"))), "{}", logs);
    let events = session_events(&night.capture);
    let sun = |e: &serde_json::Value| e["sun_alt_deg"].as_f64().unwrap();
    assert!((-6.5..=-5.5).contains(&sun(&events[0])), "starts at -6°: {}", events[0]);
    // The ramp lasts while the Sun is above -15°, never again after
    let end = events.iter().position(|e| e["twilight_ramp"] != true).expect("the ramp ends");
    assert!(end > 5, "{} ramp frames", end);
    assert!(events[..end].iter().all(|e| sun(e) > -15.0));
    assert!(sun(&events[end]) <= -15.0, "{}", events[end]);
    assert!(events[end..].iter().all(|e| e["twilight_ramp"].is_null()));
    // The exposure follows the falling light during the ramp (the lock waits)...
    let ramp_light: Vec<f64> = events[..end].iter().map(event_light).collect();
    assert!(ramp_light.last().unwrap() / ramp_light[0] > 4.0, "{:?}", ramp_light);
    // ...then the lock freezes it for the rest of the night
    let locked = &events[end + 3..];
    assert!(locked.len() > 100);
    assert!(locked.windows(2).all(|w| w[0]["exposure_us"] == w[1]["exposure_us"] && w[0]["iso"] == w[1]["iso"]), "frozen after the ramp");
    let log = std::fs::read_to_string(night_dir(&night.capture).join("session.log")).unwrap();
    assert!(log.contains("Rampe crépusculaire : l'exposition suit la baisse de lumière") && log.contains("Rampe crépusculaire terminée"), "{}", log);
    assert!(log.contains("Priorité aurore : sans effet, l'exposition est verrouillée"), "{}", log);

    // Without a place: no ramp, as before
    let (night, _) = setup(|c| c.exposure.lock_in_run = true);
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock()).await;
    assert!(session_events(&night.capture).iter().all(|e| e["twilight_ramp"].is_null() && e["sun_alt_deg"].is_null()));
}

// ─── 1.21.0: key lost, frozen night, morning report, back to watching ───

use aurion::core::models::StorageInfo;
use aurion::core::night_report::{NightReport, StopReason};
use aurion::ports::storage::StorageError;
use std::time::Duration;
use tokio::time::Instant;

/// What the key does during its fault.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    /// Pulled out: no longer mounted.
    Unplugged,
    /// Still mounted, but every write fails until it is mounted again.
    Refuses,
    /// Turned read-only by Linux: mounted but unusable, until unmounted.
    ReadOnly,
}

/// A key with a fault from `from` to `to` (since the creation).
struct FaultyKey {
    inner: StorageMock,
    fault: Fault,
    start: Instant,
    from: Duration,
    to: Duration,
    unmounted: std::sync::atomic::AtomicBool,
}

impl FaultyKey {
    fn new(night: &Night, fault: Fault, from: u64, to: u64) -> Self {
        let inner = StorageMock::new(night.capture.clone());
        Self { inner, fault, start: Instant::now(), from: Duration::from_secs(from), to: Duration::from_secs(to), unmounted: false.into() }
    }
    fn faulty(&self) -> bool {
        if self.fault == Fault::ReadOnly {
            return self.start.elapsed() >= self.from && !self.unmounted.load(std::sync::atomic::Ordering::Relaxed);
        }
        (self.from..self.to).contains(&self.start.elapsed())
    }
}

#[async_trait::async_trait]
impl StoragePort for FaultyKey {
    async fn mount(&self) -> Result<(), StorageError> {
        if self.faulty() && self.fault == Fault::Unplugged {
            return Err(StorageError::MountFailed("aucune clé USB".into()));
        }
        self.inner.mount().await
    }
    async fn unmount(&self) -> Result<(), StorageError> {
        if self.start.elapsed() >= self.to {
            self.unmounted.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.inner.unmount().await
    }
    fn info(&self) -> Result<StorageInfo, StorageError> {
        self.inner.info()
    }
    async fn save_file(&self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        if self.faulty() {
            return Err(StorageError::WriteFailed("clé en panne".into()));
        }
        self.inner.save_file(path, data).await
    }
    async fn sync(&self) -> Result<(), StorageError> {
        Ok(())
    }
    fn is_available(&self) -> bool {
        !(self.faulty() && self.fault != Fault::Refuses) && self.inner.is_available()
    }
}

/// Run a night from the "Lancer la nuit" click; returns how long it lasted.
async fn run_with(night: &Night, camera: CameraMock, storage: impl StoragePort + 'static) -> Duration {
    storage.mount().await.unwrap();
    *night.state.phase.write().await = Phase::Disconnect;
    let start = Instant::now();
    let orch = Orchestrator::new(night.state.clone(), camera, storage, night.system.clone()).with_clock(clock());
    tokio::time::timeout(Duration::from_secs(48 * 3600), orch.run()).await.expect("the night must end").unwrap();
    start.elapsed()
}

fn report(night: &Night) -> NightReport {
    NightReport::load(&night.state.paths.night_report).expect("night report")
}

#[tokio::test(start_paused = true)]
async fn a_key_pulled_out_then_back_continues_the_same_night() {
    for fault in [Fault::Unplugged, Fault::Refuses, Fault::ReadOnly] {
        let (night, _) = setup(|_| {});
        let key = FaultyKey::new(&night, fault, 600, 900); // 5 min
        run_with(&night, CameraMock::with_pattern(SkyPattern::Dark), key).await;

        let files = images(&night.capture);
        assert!((130..=160).contains(&files.len()), "5 min lost out of 30: {} photos", files.len());
        let numbers: std::collections::BTreeSet<u64> =
            files.iter().map(|f| aurion::core::layout::parse_frame_number(f).unwrap()).collect();
        assert_eq!(numbers.len(), files.len(), "no frame number used twice");
        assert_eq!(std::fs::read_dir(night.capture.join("sessions")).unwrap().count(), 1, "same night folder");
        let log = std::fs::read_to_string(night_dir(&night.capture).join("session.log")).unwrap();
        assert!(log.contains("Clé USB retrouvée"), "{log}");

        let r = report(&night);
        assert_eq!(r.stop, StopReason::TimeUp);
        assert_eq!(r.photos, files.len() as u64);
        assert!(r.remounts >= 1);
        assert_eq!(r.view().level, "warn");
        assert_eq!(night.system.shutdown_count(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn a_dead_key_ends_the_night_instead_of_emptying_the_battery() {
    for fault in [Fault::Unplugged, Fault::Refuses] {
        let (night, _) = setup(|c| c.time_range.duration_hours = Some(8.0));
        let key = FaultyKey::new(&night, fault, 600, 1_000_000);
        let lasted = run_with(&night, CameraMock::with_pattern(SkyPattern::Dark), key).await;
        assert!((2300..3000).contains(&lasted.as_secs()), "10 min of photos, 30 min of attempts: {lasted:?}");
        let r = report(&night);
        assert_eq!(r.stop, StopReason::KeyLost);
        assert_eq!(r.photos, images(&night.capture).len() as u64);
        assert_eq!(night.system.shutdown_count(), 1);
        assert!(!night.state.paths.night_marker.exists(), "nothing to resume");
    }
}

#[tokio::test(start_paused = true)]
async fn without_a_key_nothing_is_written_in_its_folder() {
    // The folder without a key is on the SD card: neither photo nor log
    let (night, _) = setup(|c| c.time_range.duration_hours = Some(2.0));
    let key = FaultyKey { from: Duration::ZERO, ..FaultyKey::new(&night, Fault::Unplugged, 0, 1_000_000) };
    *night.state.phase.write().await = Phase::Disconnect;
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), key, night.system.clone())
        .with_clock(clock());
    tokio::time::timeout(Duration::from_secs(48 * 3600), orch.run()).await.unwrap().unwrap();
    assert_eq!(std::fs::read_dir(&night.capture).unwrap().count(), 0);
    assert_eq!(report(&night).stop, StopReason::KeyLost);
}

#[tokio::test(start_paused = true)]
async fn the_watchdog_is_fed_only_while_the_night_moves_on() {
    /// A key that never answers again after a while.
    struct Frozen(StorageMock, Instant);
    #[async_trait::async_trait]
    impl StoragePort for Frozen {
        async fn mount(&self) -> Result<(), StorageError> { self.0.mount().await }
        async fn unmount(&self) -> Result<(), StorageError> { self.0.unmount().await }
        fn info(&self) -> Result<StorageInfo, StorageError> { self.0.info() }
        async fn save_file(&self, p: &str, d: &[u8]) -> Result<(), StorageError> { self.0.save_file(p, d).await }
        async fn sync(&self) -> Result<(), StorageError> {
            std::future::pending::<()>().await;
            unreachable!()
        }
        fn is_available(&self) -> bool { self.0.is_available() && self.1.elapsed().as_secs() < 1_000_000 }
    }
    let (night, _) = setup(|c| c.capture.capture_interval_secs = 60);
    assert!(night.state.night_is_alive(), "no night: always fed");
    let storage = Frozen(StorageMock::new(night.capture.clone()), Instant::now());
    storage.mount().await.unwrap();
    *night.state.phase.write().await = Phase::Disconnect;
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock());
    let run = tokio::spawn(async move { orch.run().await });
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert!(night.state.night_is_alive(), "normal night");
    }
    // The end of the night freezes on the key
    tokio::time::sleep(Duration::from_secs(1200)).await;
    assert!(!run.is_finished());
    assert!(!night.state.night_is_alive(), "frozen: systemd restarts the service");
    run.abort();
}

#[tokio::test(start_paused = true)]
async fn a_failing_camera_is_not_a_frozen_night() {
    let (night, _) = setup(|c| c.time_range.duration_hours = Some(2.0));
    let state = night.state.clone();
    let check = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            assert!(state.night_is_alive());
        }
    });
    run_with(&night, CameraMock::disconnected(), StorageMock::new(night.capture.clone())).await;
    assert!(!check.is_finished(), "always alive");
    check.abort();
    assert!(report(&night).camera_failures > 10);
}

#[tokio::test(start_paused = true)]
async fn the_first_photo_follows_the_confirmation_at_once() {
    let (night, _) = setup(|c| {
        c.detection.detection_capture_enabled = true;
        c.capture.watch_interval_secs = 300;
        c.time_range.duration_hours = Some(1.0);
    });
    let phase_change = {
        let state = night.state.clone();
        tokio::spawn(async move {
            loop {
                if state.current_phase().await == Phase::Run {
                    return Instant::now();
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        })
    };
    let capture = night.capture.clone();
    let first_photo = tokio::spawn(async move {
        loop {
            if capture.join("sessions").exists() && images(&capture).iter().any(|f| f.contains("_00003")) {
                return Instant::now();
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    });
    run_with(&night, CameraMock::with_pattern(SkyPattern::Aurora), StorageMock::new(night.capture.clone())).await;
    let wait = first_photo.await.unwrap() - phase_change.await.unwrap();
    assert!(wait < Duration::from_secs(60), "before 1.21.0 it waited for the watch interval: {wait:?}");
}

#[tokio::test(start_paused = true)]
async fn no_more_aurora_goes_back_to_watching() {
    for (minutes, back) in [(15, true), (0, false)] {
        let (night, _) = setup(|c| {
            c.detection.detection_capture_enabled = true;
            c.detection.watch_again_minutes = minutes;
            c.capture.capture_interval_secs = 60;
            c.time_range.duration_hours = Some(1.5);
        });
        let camera = CameraMock::with_pattern(SkyPattern::Burst { from: 10, to: 25 });
        run_with(&night, camera, StorageMock::new(night.capture.clone())).await;
        let events = session_events(&night.capture);
        let run = events.iter().position(|e| e["phase"] == "Run").expect("aurora photographed");
        let watch_after = events[run..].iter().filter(|e| e["phase"] == "Watch").count();
        assert_eq!(watch_after > 30, back, "{minutes} min: {watch_after} watch frames after the aurora");
        use aurion::ports::system::PowerProfile;
        assert_eq!(night.system.profiles().last() == Some(&PowerProfile::Watch), back);
        let r = report(&night);
        assert_eq!((r.stop, r.view().level), (StopReason::TimeUp, "ok"));
        assert!(r.auroras > 0 && r.photos >= r.auroras);
    }
}

#[tokio::test(start_paused = true)]
async fn a_forgotten_camera_powers_off() {
    let (night, _) = setup(|c| c.power.idle_off_minutes = 30);
    let state = night.state.clone().with_system_actions(true);
    let storage = StorageMock::new(night.capture.clone());
    let orch = Orchestrator::new(state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock());
    let run = tokio::spawn(async move { orch.run().await });
    tokio::time::sleep(Duration::from_secs(1500)).await;
    state.touch(); // someone opens the page
    tokio::time::sleep(Duration::from_secs(1500)).await;
    assert_eq!(night.system.shutdown_count(), 0);
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(night.system.shutdown_count(), 1);
    assert!(run.is_finished());
    assert!(!night.state.paths.night_marker.exists());
}

#[tokio::test(start_paused = true)]
async fn an_expedition_never_powers_off_without_a_way_to_wake_up() {
    let clock = clock();
    let (start, end) = range_from(&clock, 8 * 60, 60);
    for (system, off) in [(SystemMock::new(), 0), (SystemMock::with_wake(), 1)] {
        let (night, _) = setup(|c| {
            c.expedition.enabled = true;
            c.time_range.duration_hours = None;
            c.time_range.start = start;
            c.time_range.end = end;
        });
        let state = night.state.clone().with_system_actions(true);
        state.time_synced.store(true, std::sync::atomic::Ordering::Relaxed);
        // Busy (darks error aside): the automatic start is blocked by the key
        state.config.write().await.storage.mount_point = "/nonexistent/key".into();
        let orch = Orchestrator::new(state, CameraMock::with_pattern(SkyPattern::Dark), StorageMock::new(night.capture.clone()), system.clone())
            .with_clock(clock.clone());
        let run = tokio::spawn(async move { orch.run().await });
        tokio::time::sleep(Duration::from_secs(2 * 3600)).await;
        assert_eq!(system.shutdown_count(), off);
        assert_eq!(system.wakes().len(), off, "the wake-up is programmed first");
        run.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn an_interrupted_night_keeps_its_report() {
    let (night, _) = setup(|c| {
        c.time_range.duration_hours = Some(3.0);
        c.capture.capture_interval_secs = 60;
    });
    let storage = StorageMock::new(night.capture.clone());
    storage.mount().await.unwrap();
    *night.state.phase.write().await = Phase::Disconnect;
    let c = clock();
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(c.clone());
    let run = tokio::spawn(async move { orch.run().await });
    tokio::time::sleep(Duration::from_secs(4000)).await;
    run.abort(); // power cut
    let before = report(&night);
    assert_eq!(before.stop, StopReason::Running);
    assert!(before.photos > 20, "written during the night: {}", before.photos);
    assert_eq!(before.view().title, "Nuit interrompue");

    // Power back: the night resumes and its report goes on
    *night.state.phase.write().await = Phase::Arm;
    let storage = StorageMock::new(night.capture.clone());
    storage.mount().await.unwrap();
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(c);
    tokio::time::timeout(Duration::from_secs(48 * 3600), orch.run()).await.unwrap().unwrap();
    let r = report(&night);
    assert_eq!((r.stop, r.resumes), (StopReason::TimeUp, 1));
    assert!(r.photos > before.photos + 20);
    assert!(r.view().problems[0].contains("a repris seule"));
}

#[tokio::test(start_paused = true)]
async fn a_wifi_that_failed_at_power_on_is_tried_again() {
    let (night, _) = setup(|_| {});
    *night.state.hotspot_error.lock().unwrap() = Some("puce Wi-Fi occupée".into()); // seen by main at boot
    let network = Arc::new(NetworkMock::failing(3));
    let storage = StorageMock::new(night.capture.clone());
    storage.mount().await.unwrap();
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone())
        .with_clock(clock())
        .with_network(Box::new(Shared(network.clone())));
    let run = tokio::spawn(async move { orch.run().await });
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    assert!(!network.is_ap_active() && night.state.hotspot_error.lock().unwrap().is_some());
    tokio::time::sleep(std::time::Duration::from_secs(120)).await;
    assert!(network.is_ap_active(), "the only way in must come back by itself");
    assert!(night.state.hotspot_error.lock().unwrap().is_none(), "a version on trial can be confirmed");
    assert_eq!(night.state.current_phase().await, Phase::Arm);
    run.abort();
}

#[tokio::test(start_paused = true)]
async fn regular_timelapse_keeps_its_beat_through_an_aurora() {
    use aurion::core::exposure::AURORA_CEILING_WEAK_US;
    let (night, _) = setup(|c| {
        c.capture.regular_secs = Some(12);
        c.capture.foreground_secs = 0;
        c.time_range.duration_hours = Some(0.5);
    });
    let calib = aurion::core::exposure::CALIBRATION_MAX_FRAMES as usize;
    let storage = StorageMock::new(night.capture.clone());
    let camera = CameraMock::with_pattern(SkyPattern::Burst { from: calib + 30, to: calib + 70 }).with_real_exposure();
    run_night(&night, camera, storage, clock()).await;

    let events = session_events(&night.capture);
    let run: Vec<&serde_json::Value> = events.iter().filter(|e| e["phase"] == "Run").collect();
    let shutter = |e: &serde_json::Value| e["exposure_us"].as_u64().unwrap();
    assert!(run.len() > 120, "{} photos", run.len());
    assert!(run.iter().all(|e| shutter(e) <= 9_000_000), "every exposure fits the beat");
    let first = run.iter().position(|e| e["aurora_detected"] == true).expect("aurora detected");
    assert!(shutter(run[first + 1]) <= AURORA_CEILING_WEAK_US, "still sharp at once");
    // An event is dated at the end of its photo: take the exposure off
    let starts: Vec<f64> = run.iter().map(|e| {
        let t = CivilDateTime::strptime("%Y-%m-%dT%H:%M:%S", e["timestamp"].as_str().unwrap()).unwrap();
        (t.hour() as f64 * 60.0 + t.minute() as f64) * 60.0 + t.second() as f64 - shutter(e) as f64 / 1e6
    }).collect();
    for w in starts.windows(2) {
        let gap = (w[1] - w[0]).rem_euclid(86_400.0);
        assert!((gap - 12.0).abs() <= 1.01, "{} s between two photos", gap); // whole seconds in the log
    }
}

#[tokio::test(start_paused = true)]
async fn photos_come_closer_during_an_aurora_and_spread_out_after_it() {
    let (night, _) = setup(|c| {
        c.capture.capture_interval_secs = 0;
        c.capture.calm_secs = 20;
        c.exposure.shutter_max_us = 10_000_000;
        c.time_range.duration_hours = Some(1.0);
    });
    let calib = aurion::core::exposure::CALIBRATION_MAX_FRAMES as usize;
    let camera = CameraMock::with_pattern(SkyPattern::Burst { from: calib + 30, to: calib + 70 }).with_real_exposure();
    run_night(&night, camera, StorageMock::new(night.capture.clone()), clock()).await;

    let events = session_events(&night.capture);
    let run: Vec<&serde_json::Value> = events.iter().filter(|e| e["phase"] == "Run").collect();
    // An event is dated at the end of its photo: take the exposure off
    let start = |e: &serde_json::Value| {
        let t = CivilDateTime::strptime("%Y-%m-%dT%H:%M:%S", e["timestamp"].as_str().unwrap()).unwrap();
        (t.hour() as f64 * 60.0 + t.minute() as f64) * 60.0 + t.second() as f64 - e["exposure_us"].as_u64().unwrap() as f64 / 1e6
    };
    let gaps: Vec<f64> = run.windows(2).map(|w| start(w[1]) - start(w[0])).collect();
    let aurora = |e: &&serde_json::Value| e["aurora_detected"] == true;
    let first = run.iter().position(&aurora).expect("aurora detected");
    let last = run.iter().rposition(aurora).unwrap();
    assert!(gaps[..first].iter().all(|g| (g - 20.0).abs() <= 1.01), "calm: {:?}", &gaps[..first]);
    assert!(gaps[first..last].iter().all(|g| *g < 12.0), "from the first photo of the aurora: {:?}", &gaps[first..last]);
    assert!((gaps[gaps.len() - 5] - 20.0).abs() <= 1.01, "calm again: {:?}", &gaps[last..]);
}

/// Files of the long exposure of the landscape.
fn foregrounds(capture: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(night_dir(capture).join("PREMIER_PLAN")).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
    v.sort();
    v
}

#[tokio::test(start_paused = true)]
async fn the_landscape_gets_one_long_exposure_apart_from_the_night() {
    let calib = aurion::core::exposure::CALIBRATION_MAX_FRAMES as usize;
    for (pattern, fail) in [
        (SkyPattern::Dark, false),
        (SkyPattern::Burst { from: calib + 30, to: calib + 150 }, false),
        (SkyPattern::Aurora, false),
        (SkyPattern::Dark, true),
    ] {
        let (night, _) = setup(|c| {
            c.capture.output_format = OutputFormat::RawDng;
            c.time_range.duration_hours = Some(2.0);
            c.capture.foreground_secs = if fail { 0 } else { 60 };
        });
        run_night(&night, CameraMock::with_pattern(pattern).with_dng_output(), StorageMock::new(night.capture.clone()), clock()).await;
        let f = foregrounds(&night.capture);
        if fail {
            assert!(f.is_empty(), "switched off");
            continue;
        }
        assert_eq!(f.len(), 2, "one RAW and its JPEG: {:?}", f);
        assert!(f.iter().all(|n| n.starts_with("premier_plan_20260115_2") && !n.contains("AURORA")));
        let hour: u32 = f[0][22..26].parse().unwrap();
        let expected = match pattern {
            SkyPattern::Dark => 2120..=2122,
            SkyPattern::Aurora => 2215..=2216, // never stops: three quarters of an hour before the end
            _ => 2134..=2138,                  // ten minutes after the aurora
        };
        assert!(expected.contains(&hour), "{:?} at {}", pattern, hour);
        assert!(images(&night.capture).iter().all(|n| n.starts_with("aurora_")), "no sequence holds it");
        let aurora = images(&night.capture).iter().filter(|n| n.contains("_AURORA")).count();
        assert_eq!(aurora > 0, pattern != SkyPattern::Dark, "the auroras keep their mark, first to be sent in the morning");
    }
}

/// Maker and model as the camera wrote them.
fn names_its_camera(file: &[u8]) -> bool {
    [&b"ZWO\0"[..], b"ZWO ASI294MC\0"].iter().all(|t| file.windows(t.len()).any(|w| w == *t))
}

#[tokio::test(start_paused = true)]
async fn the_landscape_names_the_same_camera_as_the_other_photos() {
    // Sorted by camera name once copied: a landscape without it would be lost
    use aurion::core::orientation::Orientation;
    for orientation in [Orientation::Couchee, Orientation::DeboutDroite] {
        let (night, _) = setup(|c| {
            c.capture.output_format = OutputFormat::RawAndJpg;
            c.capture.orientation = orientation;
            c.capture.foreground_secs = 60;
            c.capture.calm_secs = 60;
            c.time_range.duration_hours = Some(0.5);
        });
        run_night(&night, CameraMock::with_pattern(SkyPattern::Dark).with_jpeg_output().with_dng_output(), StorageMock::new(night.capture.clone()), clock()).await;
        let f = foregrounds(&night.capture);
        assert!(f.iter().any(|n| n.ends_with(".dng")) && f.iter().any(|n| n.ends_with(".jpg")), "{:?}", f);
        for name in &f {
            assert!(names_its_camera(&std::fs::read(night_dir(&night.capture).join("PREMIER_PLAN").join(name)).unwrap()), "{}", name);
        }
        for name in images(&night.capture) {
            assert!(names_its_camera(&std::fs::read(image_path(&night.capture, &name)).unwrap()), "{}", name);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn photos_of_a_standing_camera_come_out_upright() {
    use aurion::core::orientation::Orientation;
    let (night, _) = setup(|c| {
        c.capture.output_format = OutputFormat::RawAndJpg;
        c.capture.orientation = Orientation::DeboutGauche;
        c.time_range.duration_hours = Some(0.1);
    });
    run_night(&night, CameraMock::with_pattern(SkyPattern::Aurora).with_jpeg_output().with_dng_output(), StorageMock::new(night.capture.clone()), clock()).await;
    let files = images(&night.capture);
    assert!(files.iter().any(|f| f.contains("_AURORA")), "aurora still seen");
    let orientation = |bytes: &[u8]| {
        use image::ImageDecoder;
        image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(bytes)).unwrap().orientation().unwrap().to_exif()
    };
    for name in files.iter().filter(|f| f.ends_with(".jpg")) {
        assert_eq!(orientation(&std::fs::read(image_path(&night.capture, name)).unwrap()), 8);
        assert_eq!(orientation(&std::fs::read(thumb_path(&night.capture, name)).unwrap()), 8);
    }
    for name in files.iter().filter(|f| f.ends_with(".dng")) {
        let dng = std::fs::read(image_path(&night.capture, name)).unwrap();
        // Tag 274, SHORT, 1 value: 8 (little endian)
        assert!(dng.windows(10).any(|w| w == [0x12, 0x01, 3, 0, 1, 0, 0, 0, 8, 0]), "{}", name);
        assert!(aurion::core::dng::DngReader::new(std::io::Cursor::new(&dng[..])).is_ok());
    }
}

// ─── Leaving: the first photo is proven before the Wi-Fi goes off ───

async fn launch(night: &Night, camera: CameraMock, storage: StorageMock) -> tokio::task::JoinHandle<anyhow::Result<()>> {
    storage.mount().await.unwrap();
    *night.state.departure.write().await = Departure::Taking;
    *night.state.phase.write().await = Phase::Disconnect;
    let orch = Orchestrator::new(night.state.clone(), camera, storage, night.system.clone()).with_clock(clock());
    tokio::spawn(async move { orch.run().await })
}

#[tokio::test(start_paused = true)]
async fn the_first_photo_is_on_the_key_before_the_person_leaves() {
    let (night, _) = setup(|_| {});
    let run = launch(&night, CameraMock::with_pattern(SkyPattern::Dark), StorageMock::new(night.capture.clone())).await;
    tokio::time::sleep(std::time::Duration::from_secs(12)).await;
    assert_eq!(*night.state.departure.read().await, Departure::Saved, "told while the phone is still connected");
    assert_eq!(night.state.current_phase().await, Phase::Disconnect);
    assert!(night.capture.join(FIRST_PHOTO_FILE).metadata().unwrap().len() > 100);
    run.await.unwrap().unwrap();
    assert_eq!(night.system.lights(), [Light::Blink, Light::Off, Light::On], "dark all night, lit while the key is closed");
    assert!((170..=182).contains(&images(&night.capture).len()));
}

#[tokio::test(start_paused = true)]
async fn a_night_that_would_photograph_nothing_does_not_start() {
    let (night, _) = setup(|_| {});
    let camera = CameraMock::with_pattern(SkyPattern::Dark).fail_next(4);
    let run = launch(&night, camera, StorageMock::new(night.capture.clone())).await;
    tokio::time::sleep(std::time::Duration::from_secs(120)).await;
    assert_eq!(night.state.current_phase().await, Phase::Arm, "back to the home screen, Wi-Fi kept");
    assert!(matches!(&*night.state.departure.read().await, Departure::Failed(w) if w.contains("caméra")));
    assert!(night.system.lights().is_empty(), "the light only answers for a camera that works");
    // Cable plugged back, launched again
    *night.state.departure.write().await = Departure::Taking;
    *night.state.phase.write().await = Phase::Disconnect;
    run.await.unwrap().unwrap();
    assert!((170..=182).contains(&images(&night.capture).len()));
}

// ─── The key plugged into an iPad between two nights ───────

/// What a tablet or a computer may leave on a key.
fn leave_tablet_files(capture: &Path) {
    for f in [".DS_Store", "._sessions", ".Trashes/501/aurora_20260115_210000_00000.jpg", "sessions/.DS_Store"] {
        let p = capture.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"tablet").unwrap();
    }
}

/// The next evening on the same key: a new night, complete.
async fn next_evening(night: Night, config: AppConfig) {
    let tomorrow = Arc::new(TokioClock::new(utc(jiff::civil::date(2026, 1, 16).at(21, 0, 0, 0))));
    let state = AppState::with_paths(config, night.state.paths.as_ref().clone()).with_system_actions(false);
    let night = Night { state, system: SystemMock::new(), ..night };
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), StorageMock::new(night.capture.clone()), tomorrow).await;
    let new: Vec<_> = images(&night.capture).into_iter().filter(|f| f.starts_with("aurora_20260116")).collect();
    assert!((170..=182).contains(&new.len()), "got {} frames", new.len());
    assert!(night.capture.join("sessions/2026-01-16_21-00/JPG").is_dir());
    assert_eq!(report(&night).save_failures, 0);
    let sessions = aurion::web::gallery::compute_sessions(&night.capture);
    assert_eq!(sessions[0].name, "2026-01-16_21-00");
    assert_eq!(sessions[0].image_count, new.len(), "the files of the tablet are not photos");
}

async fn first_evening() -> (Night, AppConfig) {
    let (night, config) = setup(|_| {});
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), StorageMock::new(night.capture.clone()), clock()).await;
    assert!(night.capture.join("sessions/2026-01-15_21-00").is_dir());
    (night, config)
}

#[tokio::test(start_paused = true)]
async fn a_night_folder_deleted_on_the_tablet_does_not_stop_the_next_one() {
    let (night, config) = first_evening().await;
    std::fs::remove_dir_all(night.capture.join("sessions/2026-01-15_21-00")).unwrap();
    leave_tablet_files(&night.capture);
    next_evening(night, config).await;
}

#[tokio::test(start_paused = true)]
async fn a_key_emptied_completely_does_not_stop_the_next_night() {
    let (night, config) = first_evening().await;
    for e in std::fs::read_dir(&night.capture).unwrap().flatten() {
        if e.path().is_dir() { std::fs::remove_dir_all(e.path()).unwrap() } else { std::fs::remove_file(e.path()).unwrap() }
    }
    next_evening(night, config).await;
}

#[tokio::test(start_paused = true)]
async fn photos_deleted_one_by_one_leave_a_usable_key() {
    let (night, config) = first_evening().await;
    for name in images(&night.capture) {
        std::fs::remove_file(image_path(&night.capture, &name)).unwrap();
    }
    leave_tablet_files(&night.capture);
    next_evening(night, config).await;
}

#[tokio::test(start_paused = true)]
async fn an_interrupted_night_whose_folder_was_deleted_still_resumes() {
    // Battery empty at 21:30; in the morning its folder is moved to the tablet;
    // the camera is switched on again before the end of its night
    let (night, _) = setup(|_| {});
    let clock = clock();
    let marker = interrupted_marker(&night, &clock, 0.5, 1.0);
    let mut m = aurion::core::night::NightMarker::load(&marker).unwrap();
    m.session = Some("2026-01-15_20-30".into());
    m.save(&marker).unwrap();
    leave_tablet_files(&night.capture);
    let storage = StorageMock::new(night.capture.clone());
    storage.mount().await.unwrap();
    let orch = Orchestrator::new(night.state.clone(), CameraMock::with_pattern(SkyPattern::Dark), storage, night.system.clone()).with_clock(clock);
    tokio::time::timeout(std::time::Duration::from_secs(3 * 3600), orch.run()).await.expect("ends").unwrap();
    assert!(images(&night.capture).len() > 100, "got {}", images(&night.capture).len());
}

// ─── Alone outside: clock, repeated power cuts, silent camera ───────────

/// Power back on: the orchestrator finds the marker, waits, then resumes.
async fn resume_with(night: &Night, camera: CameraMock) {
    *night.state.phase.write().await = Phase::Arm;
    let storage = StorageMock::new(night.capture.clone());
    storage.mount().await.unwrap();
    let orch = Orchestrator::new(night.state.clone(), camera, storage, night.system.clone()).with_clock(clock());
    tokio::time::timeout(Duration::from_secs(48 * 3600), orch.run()).await.expect("the night must end").unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_clock_behind_after_a_power_cut_is_put_forward() {
    let (night, _) = setup(|_| {});
    let path = interrupted_marker(&night, &clock(), 0.0, 6.0);
    let mut marker = NightMarker::load(&path).unwrap();
    let seen = plus_secs(&clock().now_local(), 3 * 3600).timestamp();
    marker.seen_epoch_ms = Some(seen.as_millisecond());
    marker.save(&path).unwrap();
    resume_with(&night, CameraMock::with_pattern(SkyPattern::Dark)).await;
    assert_eq!(night.system.clocks(), [seen]);
}

#[tokio::test(start_paused = true)]
async fn a_night_that_resumed_well_can_resume_again_and_again() {
    let (night, _) = setup(|_| {});
    let path = interrupted_marker(&night, &clock(), 1.0, 5.0);
    let mut marker = NightMarker::load(&path).unwrap();
    marker.resumes = 2; // one more and the night would be lost
    marker.save(&path).unwrap();
    let during = {
        let path = path.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(20 * 60)).await;
            let early = NightMarker::load(&path).unwrap();
            tokio::time::sleep(Duration::from_secs(40 * 60)).await;
            (early, NightMarker::load(&path).unwrap())
        })
    };
    resume_with(&night, CameraMock::with_pattern(SkyPattern::Dark)).await;
    let (early, later) = during.await.unwrap();
    assert_eq!((early.resumes, later.resumes), (3, 0));
    assert!(later.seen_epoch_ms.unwrap() - early.seen_epoch_ms.unwrap() >= 30 * 60_000, "the time is noted");
    assert!(night.system.clocks().is_empty(), "the clock was right");
}

#[tokio::test(start_paused = true)]
async fn a_silent_camera_restarts_the_board_once() {
    let (night, _) = setup(|c| c.time_range.duration_hours = Some(3.0));
    let lasted = run_with(&night, CameraMock::disconnected(), StorageMock::new(night.capture.clone())).await;
    assert!((30..40).contains(&(lasted.as_secs() / 60)), "{lasted:?}");
    assert_eq!((night.system.reboot_count(), night.system.shutdown_count()), (1, 0));
    assert!(NightMarker::load(&night.state.paths.night_marker).unwrap().rebooted);

    // Still silent: no second restart, the camera is asked until the end
    resume_with(&night, CameraMock::disconnected()).await;
    assert_eq!((night.system.reboot_count(), night.system.shutdown_count()), (1, 1));
    assert!(!night.state.paths.night_marker.exists());
}

#[tokio::test(start_paused = true)]
async fn a_restart_that_wakes_the_camera_up_saves_the_night() {
    let (night, _) = setup(|c| c.time_range.duration_hours = Some(3.0));
    run_with(&night, CameraMock::disconnected(), StorageMock::new(night.capture.clone())).await;
    resume_with(&night, CameraMock::with_pattern(SkyPattern::Dark)).await;
    assert!(images(&night.capture).len() > 500);
    let r = report(&night);
    assert_eq!((r.stop, r.resumes), (StopReason::TimeUp, 1));
    assert!(r.camera_failures > 5, "the failures before the restart are still told");
}

#[tokio::test(start_paused = true)]
async fn the_pace_of_the_night_is_kept_for_the_other_key() {
    use aurion::core::night_report::NightPace;
    let (night, config) = setup(|_| {});
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Dark), storage, clock()).await;
    let rate = aurion::web::gallery::recent_night_rate(&night.capture).unwrap();
    let kept = NightPace::load(&night.state.paths.night_pace, config.capture.output_format).unwrap();
    assert!((kept / rate - 1.0).abs() < 0.01, "{} {}", kept, rate);
    assert!(NightPace::load(&night.state.paths.night_pace, OutputFormat::RawDng).is_none(), "another format");
    assert!(night.capture.join(aurion::core::config::USB_SETTINGS_FILE).exists(), "settings on the key");
}

/// A night with a sensor at this temperature; returns its report and photos.
async fn night_at(sensor_c: f64, processor_c: f64) -> (Night, NightReport, usize) {
    let (mut night, _) = setup(|c| c.time_range.duration_hours = Some(0.5));
    night.system = SystemMock::new().with_temperature(processor_c);
    let storage = StorageMock::new(night.capture.clone());
    run_night(&night, CameraMock::with_pattern(SkyPattern::Aurora).with_reported_metadata(sensor_c), storage, clock()).await;
    let report = NightReport::load(&night.state.paths.night_report).expect("night report");
    let n = images(&night.capture).len();
    (night, report, n)
}

#[tokio::test(start_paused = true)]
async fn a_hot_enclosure_spaces_the_photos_out_even_during_an_aurora() {
    let (_, normal, all) = night_at(30.0, 60.0).await;
    let (night, report, spaced) = night_at(57.0, 80.0).await;
    assert_eq!((normal.stop, normal.heat_slowed), (StopReason::TimeUp, false));
    assert_eq!((report.stop, report.heat_slowed), (StopReason::TimeUp, true));
    // 5 min at the usual pace, then one a minute
    assert!(spaced < all / 2 && spaced > all / 6 + 20, "{} against {}", spaced, all);
    assert!(session_events(&night.capture).iter().all(|e| e["sensor_temp_c"] == 57.0 && e["cpu_temp_c"] == 80.0));
}

#[tokio::test(start_paused = true)]
async fn a_burning_sensor_ends_the_night_cleanly_and_for_good() {
    let (night, report, photos) = night_at(61.0, 85.0).await;
    assert_eq!((report.stop, photos), (StopReason::TooHot, 3), "the last photo is kept");
    assert_eq!(night.system.shutdown_count(), 1);
    assert!(!night.state.paths.night_marker.exists(), "not resumed at the next power-on");
}

#[tokio::test(start_paused = true)]
async fn a_wrong_thermometer_never_ends_a_night() {
    // Hotter than the processor that heats the box
    let (_, report, photos) = night_at(90.0, 40.0).await;
    assert_eq!((report.stop, report.heat_slowed, report.sensor_max_c), (StopReason::TimeUp, false, None));
    assert!(photos > 100, "{}", photos);
}
