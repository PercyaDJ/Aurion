use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::time::{sleep, Duration};
use tracing::{info, warn, error};

use crate::core::config::{AppConfig, DenoiseConfig};
use crate::core::align::AlignedStack;
use crate::core::detection::AuroraDetector;
use crate::core::exposure::{ExposureController, compute_histogram, CALIBRATION_MAX_FRAMES};
use crate::core::models::{
    CaptureFrame, DetectionResult, ExposureSettings, OutputFormat, Phase, SessionEvent, StorageStatus, TimeRange,
};
use crate::core::time::{plus_secs, secs_between, Time, Timestamp, ZonedDateTime};
use crate::core::dark_reminder::{DarkReminder, NightStats};
use crate::core::layout::{self, NightLayout};
use crate::core::night_report::{self, NightReport, StopReason};
use crate::core::night::{
    morning_end, next_occurrence, NightMarker, ResumePlan, AUTO_START_IDLE_SECS, MAX_RESUMES, RESUME_DELAY_SECS,
    SLEEP_IF_START_IN_SECS, WAKE_LEAD_SECS,
};
use crate::core::session_logger::SessionLogger;
use crate::core::state_machine::StateMachine;
use crate::core::foreground;
use crate::core::heat::{self, HeatChange, HeatWatch};
use crate::core::orientation::Orientation;
use crate::ports::camera::{CameraPort, Pace};
use crate::ports::clock::ClockPort;
use crate::ports::network::NetworkApPort;
use crate::ports::storage::StoragePort;
use crate::ports::system::{Light, PowerProfile, SystemPort};
use crate::web::{AppState, AutoStart};

/// Orchestrator — autonomous night capture loop.
///
/// Runs as a background task alongside the web server.
/// Watches `AppState.phase` for transitions triggered by the UI (Disconnect).
/// Drives the full lifecycle: Calibration → Watch/Run → Shutdown.
pub struct Orchestrator<C: CameraPort, S: StoragePort, Sys: SystemPort> {
    state: AppState,
    camera: C,
    storage: S,
    system: Sys,
    clock: Arc<dyn ClockPort>,
    network: Option<Box<dyn NetworkApPort>>,
}

/// Delay between the "Déconnexion" click and the hotspot shutdown, so the
/// phone receives the answer and the user can walk away.
const DISCONNECT_DELAY: Duration = Duration::from_secs(15);

/// Photos taken at most to find the exposure of the first one.
const FIRST_PHOTO_FRAMES: u32 = 4;
/// Hidden, written again every evening: a proof, not a photo of the night.
pub const FIRST_PHOTO_FILE: &str = ".aurion-depart.jpg";

/// Nothing at all in the photo, not even the glow of a moonless sky.
fn is_black(hist: &[u32; 256]) -> bool {
    let total: u32 = hist.iter().sum();
    let lit: u32 = hist[4..].iter().sum();
    lit as f64 <= total as f64 * 0.001
}

/// `JpgAuroraRaw`: RAW kept this long after the last aurora detection, so
/// the end of an aurora (often faint but beautiful) is in RAW too.
pub const AURORA_RAW_HOLD_SECS: i64 = 600;
/// The photos stay close together this long after the last detection: an
/// aurora fades and comes back within minutes.
pub const AURORA_PACE_HOLD_SECS: i64 = 300;

/// Margin given to one step of the night before it counts as frozen (see
/// `AppState::night_is_alive`): recovery pause of the camera (5 min), slow
/// key, remount. The exposure and the pause between photos come on top.
const STEP_BUDGET: Duration = Duration::from_secs(15 * 60);

/// Aurion Wi-Fi that did not start at power-on: new attempt this often.
pub const HOTSPOT_RETRY: Duration = Duration::from_secs(30);

/// One file written on the key: beyond, the key is considered faulty.
const SAVE_TIMEOUT: Duration = Duration::from_secs(120);

/// Key lost during the night: new attempt this often...
pub const KEY_RETRY: Duration = Duration::from_secs(30);
/// ...then the night stops, rather than emptying the battery for nothing.
pub const KEY_GIVE_UP: Duration = Duration::from_secs(30 * 60);
/// Camera silent for this long: the board is restarted, once per night.
pub const CAMERA_SILENT: Duration = Duration::from_secs(30 * 60);
/// The night marker notes the time this often (one small file on the SD card).
const MARKER_EVERY: Duration = Duration::from_secs(5 * 60);
/// A resumed night that took photos for this long is a good one.
pub const RESUME_PROVEN: Duration = Duration::from_secs(30 * 60);
/// Failed photos in a row before the key is unmounted and mounted again.
pub const KEY_MAX_FAILURES: u32 = 3;

impl<C: CameraPort, S: StoragePort, Sys: SystemPort> Orchestrator<C, S, Sys> {
    pub fn new(state: AppState, camera: C, storage: S, system: Sys) -> Self {
        Self {
            state,
            camera,
            storage,
            system,
            clock: Arc::new(crate::adapters::pc::ClockReal::new()),
            network: None,
        }
    }

    /// Use another clock (tests / simulation with virtual time).
    pub fn with_clock(mut self, clock: Arc<dyn ClockPort>) -> Self {
        self.clock = clock;
        self
    }

    /// Hotspot to switch off when the night starts.
    pub fn with_network(mut self, network: Box<dyn NetworkApPort>) -> Self {
        self.network = Some(network);
        self
    }

    fn now(&self) -> ZonedDateTime {
        self.clock.now_local()
    }

    /// Main entry point — run the full autonomous loop.
    /// This blocks until shutdown.
    ///
    /// The night is a sequence of steps, each in its own method below:
    /// resume or ARM, disconnect, night marker, wait for the time range,
    /// key check, night folder, calibration, capture loop, end of night.
    pub async fn run(&self) -> anyhow::Result<()> {
        info!("Orchestrator: starting autonomous loop");

        // ─── Interrupted night (power cut): resume on its own ─
        let resume = self.resume_window().await;

        // ─── ARM phase: wait for the user (or the automatic start) ─
        loop {
            if resume.is_none() {
                self.wait_for_start().await;
            }
            if self.is_shutdown().await {
                return Ok(());
            }
            self.state.expect_progress_within(STEP_BUDGET);
            if resume.is_some() || self.first_photo().await {
                break;
            }
            // Launched from the phone, and nothing would have been
            // photographed: back to the home screen, which says why
            if let Ok(mut d) = self.state.progress_deadline.lock() {
                *d = None;
            }
            self.set_phase(Phase::Arm).await;
        }
        self.disconnect().await;

        // ─── Load config snapshot ───────────────────────────
        let mut config: AppConfig = self.state.config.read().await.clone();
        let marker_path = self.state.paths.night_marker.clone();
        let resumed_session = self.mark_night(&mut config, resume, &marker_path).await;
        self.log_start_clock().await;

        self.plan_twilight_night(&mut config).await;
        self.plan_night_end(&mut config, &marker_path).await;
        if !self.wait_for_night(&config).await {
            return Ok(());
        }

        self.set_phase(Phase::Calibration).await;
        self.log("Phase: CALIBRATION").await;

        // ─── Initialize core components ─────────────────────
        let mut sm = StateMachine::new(config.detection.consecutive_required);
        sm.set_phase(Phase::Calibration);
        let mut exposure = exposure_controller(&config);
        let detector = AuroraDetector::from_config(&config.detection);

        let storage_path = PathBuf::from(&config.storage.mount_point);
        self.check_key_writable(&config, &storage_path).await;
        // Each key carries the settings of its last night (spare SD card)
        if self.storage.is_available() {
            let _ = self.state.config.read().await.save_usb_backup();
        }
        // Restarts after a power cut (not the planned wake-up of a Pi 5, whose
        // marker has no folder yet)
        let resumes = match resumed_session {
            Some(_) => NightMarker::load(&marker_path).map(|m| m.resumes).unwrap_or(0),
            None => 0,
        };
        let mut files = self.open_night_files(&storage_path, resumed_session.as_deref(), &marker_path).await;

        let is_safe_mode = !config.detection.detection_capture_enabled;
        let mode = if is_safe_mode { "SAFE" } else { "FILTER" };
        self.log_effective_config(&config, &mut files, mode).await;
        self.calibrate(&config, &mut exposure, &mut files).await;
        self.log_exposure_program(&config, &exposure, &mut files).await;
        self.enter_first_phase(is_safe_mode, &mut sm, &mut files).await;
        self.log_night_mode(&config, &mut files).await;

        // ─── Main capture loop ──────────────────────────────
        let range = TimeRange { start: config.time_range.start, end: config.time_range.end };
        let files_name = files.name.clone();
        let mut night = NightLoop {
            sm,
            exposure,
            detector,
            confirmation: AuroraConfirmation::new(config.detection.consecutive_required),
            stacker: None,
            iterations: 0,
            // A resumed night continues the numbering (timelapse order kept)
            frame_number: files.path.as_deref().and_then(layout::max_frame_number).map(|n| n + 1).unwrap_or(0),
            // Settings of the saved frames: the darks are taken at the usual ones
            stats: NightStats::new(),
            last_aurora_at: None,
            failures: CameraFailures::default(),
            window: NightWindow::new(config.time_range.duration_hours, range, self.now()),
            beat: Beat::default(),
            wait_iters: 0,
            gate_reason: None,
            pretrigger: PretriggerBuffer::new(config.detection.pretrigger_frames),
            last_watch_thumb: None,
            program: ProgramState::default(),
            key: KeyWatch::default(),
            report: self.start_report(files_name.as_deref(), resumes),
            report_saved_at: tokio::time::Instant::now(),
            started_at: tokio::time::Instant::now(),
            marker_saved_at: tokio::time::Instant::now(),
            photo_at: tokio::time::Instant::now(),
            photographed: false,
            dng_bytes: 0,
            raw_for_auroras: false,
            jpeg_bytes: 0,
            jpeg_only: false,
            daylight: false,
            heat: HeatWatch::default(),
            foreground: ForegroundState {
                // Taken before the power cut
                done: files.path.as_deref().is_some_and(|d| std::fs::read_dir(d.join(layout::FOREGROUND_DIR))
                    .is_ok_and(|rd| rd.flatten().any(|e| e.file_name().to_string_lossy().ends_with(".dng")))),
                ..Default::default()
            },
        };
        let stop = self.capture_loop(&config, &mut files, &mut night, mode).await;

        *self.state.exposure_program.write().await = None;
        if stop == StopReason::Restart {
            return Ok(());
        }
        self.finish_night(&config, files, night, &marker_path, stop).await;
        Ok(())
    }

    /// One photo taken and written on the key while the person is still here:
    /// the phone says so, and the light blinks. `false`: launched from the
    /// phone, and it failed. A night that starts by itself goes on anyway, it
    /// knows how to wait for its camera and its key.
    async fn first_photo(&self) -> bool {
        use crate::web::Departure;
        let by_hand = *self.state.departure.read().await == Departure::Taking;
        if !by_hand && !self.state.config.read().await.expedition.enabled {
            return true;
        }
        let result = self.take_first_photo().await;
        match &result {
            Ok(()) => {
                self.log("Première photo enregistrée sur la clé").await;
                self.set_light(Light::Blink).await;
                *self.state.departure.write().await = Departure::Saved;
            }
            Err(why) => {
                self.log(&format!("Première photo : {}", why)).await;
                if by_hand {
                    *self.state.departure.write().await = Departure::Failed(why.clone());
                }
            }
        }
        result.is_ok() || !by_hand
    }

    async fn take_first_photo(&self) -> Result<(), String> {
        let config = self.state.config.read().await.clone();
        self.camera.set_pace(Pace::default()).await;
        let mut exposure = exposure_controller(&config);
        exposure.calibration_start();
        let mut last = None;
        let mut error = String::new();
        for _ in 0..FIRST_PHOTO_FRAMES {
            self.expect_step(&config, Duration::ZERO);
            // Read out as the night does, RAW included
            let shot = if captures_raw_now(Phase::Run, config.capture.output_format) {
                self.camera.capture_raw_and_jpg(&exposure.current(), Path::new("/tmp")).await.map(|(_, jpg)| jpg)
            } else {
                self.camera.capture_jpg(&exposure.current(), Path::new("/tmp")).await
            };
            match shot {
                Ok(mut frame) => {
                    config.capture.orientation.apply(&mut frame);
                    let hist = compute_histogram(&frame.data);
                    last = Some((frame, hist));
                    if exposure.calibration_step(&hist) {
                        break;
                    }
                }
                Err(e) => {
                    error = e.to_string();
                    sleep(Duration::from_secs(2)).await;
                }
            }
        }
        let (frame, hist) = last.ok_or_else(|| format!("la caméra ne répond pas ({})", error))?;
        let jpeg = if frame.raw_bytes.is_empty() {
            encode_jpeg(&frame.data, frame.width, frame.height).unwrap_or_default()
        } else {
            frame.raw_bytes
        };
        if !self.storage.is_available() || !self.store(FIRST_PHOTO_FILE, &jpeg).await {
            return Err("la clé USB n'enregistre pas : retirez-la, remettez-la, puis relancez".into());
        }
        if is_black(&hist) {
            return Err(crate::web::api::BLACK_PHOTO.into());
        }
        Ok(())
    }

    /// The way the camera was put down this evening, on both files.
    async fn orientation(&self, jpg: &mut CaptureFrame, raw: Option<&mut CaptureFrame>) {
        let o = self.state.config.read().await.capture.orientation;
        o.apply(jpg);
        if let Some(raw) = raw {
            o.apply(raw);
        }
    }

    /// Red light at the back (best effort: it is optional).
    async fn set_light(&self, light: Light) {
        if let Err(e) = self.system.set_light(light).await {
            warn!("Orchestrator: light {:?}: {}", light, e);
        }
    }

    /// DISCONNECT: leave the phone time to get the answer, then switch the
    /// hotspot off (best effort).
    async fn disconnect(&self) {
        info!("Orchestrator: disconnect requested, 15s timer...");
        self.set_phase(Phase::Disconnect).await;
        sleep(DISCONNECT_DELAY).await;
        self.set_light(Light::Off).await;

        if let Some(ref network) = self.network {
            if let Err(e) = network.stop_ap().await {
                warn!("Orchestrator: failed to stop AP: {}", e);
            }
        }
    }

    /// Night marker (resume after a power cut): write a new one, or update
    /// the resumed one. A resumed timer night only runs its remaining time.
    /// Returns the folder name of the resumed night, if any.
    async fn mark_night(
        &self,
        config: &mut AppConfig,
        resume: Option<(NightMarker, ResumePlan)>,
        marker_path: &Path,
    ) -> Option<String> {
        let resumed_session = resume.as_ref().and_then(|(m, _)| m.session.clone());
        match resume {
            Some((marker, plan)) => {
                if let ResumePlan::Timer(hours) = plan {
                    config.time_range.duration_hours = Some(hours);
                }
                if let Err(e) = marker.save(marker_path) {
                    warn!("Orchestrator: cannot update night marker: {}", e);
                }
                self.log(&format!("Reprise de la nuit interrompue ({}/{})", marker.resumes, MAX_RESUMES)).await;
            }
            None => {
                if let Err(e) = NightMarker::new(self.now(), config.time_range.duration_hours).save(marker_path) {
                    warn!("Orchestrator: cannot write night marker: {}", e);
                }
            }
        }
        resumed_session
    }

    /// Log the system clock (critical for diagnosis without screen).
    async fn log_start_clock(&self) {
        let sys_now = self.now();
        let clock_msg = format!("Heure systeme au demarrage: {}", sys_now.strftime("%Y-%m-%d %H:%M:%S"));
        info!("Orchestrator: {}", clock_msg);
        self.log(&clock_msg).await;

        // Warn if the clock looks like epoch (Pi without NTP)
        if sys_now.year() < 2024 {
            let warn_msg = "[!] Horloge systeme < 2024 - NTP non synchronise ? La plage horaire peut ne pas fonctionner.";
            warn!("Orchestrator: {}", warn_msg);
            self.log(warn_msg).await;
        }
    }

    /// "Du crépuscule à l'aube": replace the time range by tonight's dusk
    /// and dawn (Sun below -12° at the chosen place). Without a place, or
    /// when the Sun never goes that low (summer at high latitude), the
    /// configured range is kept and the reason is logged.
    async fn plan_twilight_night(&self, config: &mut AppConfig) {
        if !config.time_range.auto_twilight || config.time_range.duration_hours.is_some() {
            return;
        }
        let Some(loc) = config.location.clone() else {
            self.log("Du crépuscule à l'aube : aucun lieu choisi, plage horaire réglée utilisée").await;
            return;
        };
        let night = crate::core::sky::night_between(&self.now(), loc.place(), crate::core::sky::TWILIGHT_GATE_DEG);
        // Twilight ramp (IQ-5): start at the nautical twilight (-6°), the
        // end of the night stays at -12°
        let nautical = if config.time_range.nautical_start {
            crate::core::sky::night_between(&self.now(), loc.place(), crate::core::sky::NAUTICAL_START_DEG)
        } else {
            None
        };
        if let Some((dusk, dawn6)) = nautical {
            let dawn = night.as_ref().map(|(_, d)| d.clone()).unwrap_or(dawn6);
            config.time_range.start = dusk.time();
            config.time_range.end = dawn.time();
            self.log(&format!(
                "Du crépuscule nautique à l'aube ({}) : {} -> {} (Soleil sous {}° au début, sous {}° à la fin ; rampe crépusculaire)",
                loc.name, dusk.strftime("%H:%M"), dawn.strftime("%H:%M"),
                crate::core::sky::NAUTICAL_START_DEG,
                if night.is_some() { crate::core::sky::TWILIGHT_GATE_DEG } else { crate::core::sky::NAUTICAL_START_DEG }
            ))
            .await;
            return;
        }
        match night {
            Some((dusk, dawn)) => {
                config.time_range.start = dusk.time();
                config.time_range.end = dawn.time();
                self.log(&format!(
                    "Du crépuscule à l'aube ({}) : {} -> {} (Soleil sous {}°)",
                    loc.name, dusk.strftime("%H:%M"), dawn.strftime("%H:%M"), crate::core::sky::TWILIGHT_GATE_DEG
                ))
                .await;
            }
            None => {
                self.log(&format!(
                    "Du crépuscule à l'aube : le Soleil ne descend pas sous {}° cette nuit à {}, plage réglée utilisée ({} -> {})",
                    crate::core::sky::TWILIGHT_GATE_DEG, loc.name, config.time_range.start, config.time_range.end
                ))
                .await;
            }
        }
    }

    /// End of a night computed from the Sun: 30 min before or after sunrise
    /// when asked, and kept in the marker. A resumed night keeps the end
    /// chosen at its launch: the battery is no longer full, and past that end
    /// it must not wait for the next evening.
    async fn plan_night_end(&self, config: &mut AppConfig, marker_path: &Path) {
        if !config.time_range.auto_twilight || config.time_range.duration_hours.is_some() || config.location.is_none() {
            return;
        }
        let mut marker = NightMarker::load(marker_path);
        let kept = marker.as_ref().and_then(|m| Timestamp::from_millisecond(m.end_epoch_ms?).ok());
        let now = self.now();
        if let Some(end) = kept {
            config.time_range.end = end.to_zoned_datetime(now.time_zone().clone()).time();
            self.log(&format!("Fin de la nuit gardée : {}", config.time_range.end.strftime("%H:%M"))).await;
            return;
        }
        let range = TimeRange { start: config.time_range.start, end: config.time_range.end };
        let dusk = if range.contains(now.time()) { now.clone() } else { next_occurrence(now.clone(), range.start) };
        let end = match morning_end(&now, &dusk, config) {
            Some(m) => {
                config.time_range.end = m.end.time();
                self.log(&format!(
                    "Fin de la nuit : {}, 30 min {} le lever du soleil (jusqu'à 30 min après, il faudrait {:.0} Wh ; batterie comptée à {:.0} Wh)",
                    m.end.strftime("%H:%M"), if m.after_sunrise { "après" } else { "avant" }, m.needed_wh, config.power.battery_wh
                ))
                .await;
                m.end
            }
            None => next_occurrence(dusk, range.end),
        };
        if let Some(ref mut m) = marker {
            m.end_epoch_ms = Some(end.timestamp().as_millisecond());
            if let Err(e) = m.save(marker_path) {
                warn!("Orchestrator: cannot update night marker: {}", e);
            }
        }
    }

    /// Time-range mode: wait for the start of the night. A Pi that can wake
    /// itself (Pi 5) powers off and wakes up just before, rather than idling
    /// for hours (the marker resumes the night). `false`: nothing more to do
    /// (stop requested, or powered off until the night).
    async fn wait_for_night(&self, config: &AppConfig) -> bool {
        if config.time_range.duration_hours.is_some() {
            return true;
        }
        let range = TimeRange { start: config.time_range.start, end: config.time_range.end };
        let mut logged_wait = false;
        loop {
            if self.is_shutdown().await {
                return false;
            }
            let now = self.now();
            match before_night(now.clone(), &range, self.system.can_wake()) {
                BeforeNight::Start => break,
                BeforeNight::Sleep { wake, hours } => {
                    if self.system.schedule_wake(wake.timestamp()).await.is_ok() {
                        self.log(&format!("Nuit dans {} h : extinction, réveil programmé à {}", hours, wake.strftime("%H:%M"))).await;
                        self.set_phase(Phase::Shutdown).await;
                        let _ = self.storage.sync().await;
                        self.power_off().await;
                        return false;
                    }
                }
                BeforeNight::Wait => {}
            }
            if !logged_wait {
                let msg = format!(
                    "Attente plage horaire ({} -> {}) | heure actuelle: {}",
                    config.time_range.start, config.time_range.end,
                    now.strftime("%H:%M:%S")
                );
                info!("Orchestrator: {}", msg);
                self.log(&msg).await;
                // Nothing to compute until then: processor at minimum
                self.power_profile(PowerProfile::Watch).await;
                logged_wait = true;
            }
            self.state.expect_progress_within(STEP_BUDGET);
            self.touch_marker(false);
            sleep(Duration::from_secs(60)).await;
        }
        let start_msg = format!("Plage horaire atteinte - demarrage capture ({} -> {})",
            config.time_range.start, config.time_range.end);
        self.log(&start_msg).await;
        info!("Orchestrator: {}", start_msg);
        true
    }

    /// USB storage: write-first check with auto-mount. Don't rely on
    /// `mountpoint -q` (can lie): try a real write, and if it fails,
    /// (re)mount and retry. The night goes on either way.
    async fn check_key_writable(&self, config: &AppConfig, configured_path: &Path) {
        let probe = || self.key_writes(configured_path);

        // First attempt: direct write (USB already mounted via fstab/boot)
        if probe() {
            self.log(&format!("USB accessible: {}", config.storage.mount_point)).await;
            return;
        }

        // Second attempt: try to (re)mount then retry
        warn!("Orchestrator: direct write failed, attempting mount...");
        self.log("USB: montage en cours...").await;
        let _ = self.storage.mount().await; // ignore if already mounted
        sleep(Duration::from_secs(3)).await;
        if probe() {
            self.log(&format!("USB monte et accessible: {}", config.storage.mount_point)).await;
            return;
        }

        // The capture loop keeps trying to find the key, then gives up
        let msg = format!(
            "[!] USB ({}) non accessible en ecriture - nouveaux essais pendant {} min",
            config.storage.mount_point,
            KEY_GIVE_UP.as_secs() / 60
        );
        warn!("Orchestrator: {}", msg);
        self.log(&msg).await;
    }

    /// A key is mounted and really takes a file. Without a key the folder is
    /// on the SD card: nothing is tried there.
    fn key_writes(&self, path: &Path) -> bool {
        let probe = path.join(".aurion_probe");
        self.storage.is_available() && std::fs::create_dir_all(path).is_ok() && std::fs::write(&probe, b"ok").is_ok() && {
            let _ = std::fs::remove_file(&probe);
            true
        }
    }

    /// Session logs and night folder on the key (a resumed night continues
    /// in its folder). Leftovers of a power cut are removed.
    async fn open_night_files(&self, storage_path: &Path, resumed_session: Option<&str>, marker_path: &Path) -> NightFiles {
        let opened = match resumed_session {
            // No key: never create the folders on the SD card
            _ if !self.storage.is_available() => {
                Err(crate::core::session_logger::SessionLoggerError::IoError("aucune clé USB".into()))
            }
            Some(name) => SessionLogger::open_named(storage_path, name, self.now()),
            None => SessionLogger::new_at(storage_path, self.now()),
        };
        let logger = match opened {
            Ok(l) => {
                info!("Orchestrator: session logger at {:?}", l.session_path());
                Some(l)
            }
            Err(e) => {
                warn!("Orchestrator: cannot create session logger: {} — continuing without", e);
                None
            }
        };

        let night_name = logger
            .as_ref()
            .and_then(|l| l.session_path().file_name().map(|n| n.to_string_lossy().to_string()));
        let night_layout = night_name.as_deref().map(NightLayout::night).unwrap_or_else(NightLayout::root);
        let night_path = night_name.as_deref().map(|n| layout::night_dir(storage_path, n));
        if let Some(ref dir) = night_path {
            let removed = layout::remove_partial_files(dir) + layout::remove_partial_files(storage_path);
            if removed > 0 {
                self.log(&format!("{} fichier(s) incomplet(s) d'une coupure supprimé(s)", removed)).await;
            }
        }
        // The marker remembers the folder so a resumed night continues in it
        if let (Some(name), Some(mut m)) = (&night_name, NightMarker::load(marker_path)) {
            if m.session.as_deref() != Some(name.as_str()) {
                m.session = Some(name.clone());
                let _ = m.save(marker_path);
            }
        }
        NightFiles { logger, name: night_name, layout: night_layout, path: night_path }
    }

    /// Mode, and the effective config in session.log (checked the next
    /// morning without a screen).
    async fn log_effective_config(&self, config: &AppConfig, files: &mut NightFiles, mode: &str) {
        self.log(&format!("Mode: {}", mode)).await;
        files.text("=== CONFIG EFFECTIVE ===");
        files.text(&format!("Mode: {}", mode));
        files.text(&format!("Format: {:?}", config.capture.output_format));
        files.text(&format!("Intervalle: {}s", config.capture.capture_interval_secs));
        if let Some(n) = config.capture.regular_secs {
            files.text(&format!(
                "Timelapse régulier: une photo toutes les {} s, pose de {} s au plus",
                n, secs_fr(config.longest_shutter_us())
            ));
        }
        files.text(&format!("Plage: {} -> {}", config.time_range.start, config.time_range.end));
        files.text(&format!("Minuteur: {:?}h", config.time_range.duration_hours));
        files.text(&format!("detection_capture_enabled: {}", config.detection.detection_capture_enabled));
        files.text(&format!("Mount point: {}", config.storage.mount_point));
        files.text("=======================");
    }

    /// CALIBRATION: start from the middle of the exposure range and jump
    /// towards the target, up to CALIBRATION_MAX_FRAMES frames, stopping as
    /// soon as it converges (before 1.15.0: 3 frames from the minimum at
    /// +15 % each, so the night started 5 to 6 stops underexposed). Captured
    /// in /tmp (the USB key may be slow at startup), never saved.
    async fn calibrate(&self, config: &AppConfig, exposure: &mut ExposureController, files: &mut NightFiles) {
        let tmp_path = Path::new("/tmp");
        let start = exposure.calibration_start();
        info!("Orchestrator: calibrating exposure from ISO {} / {}µs...", start.iso, start.shutter_us);
        let mut converged = false;
        for i in 0..CALIBRATION_MAX_FRAMES {
            self.expect_step(config, Duration::ZERO);
            match self.camera.capture_jpg(&exposure.current(), tmp_path).await {
                Ok(mut frame) => {
                    config.capture.orientation.apply(&mut frame);
                    let roi_data = crop_roi(&frame.data, frame.width, frame.height, config.detection.roi_top_percent);
                    let hist = compute_histogram(roi_data);
                    converged = exposure.calibration_step(&hist);
                    let settings = exposure.current();
                    info!(
                        "Orchestrator: calibration {}/{} → ISO {} / {}µs",
                        i + 1, CALIBRATION_MAX_FRAMES, settings.iso, settings.shutter_us
                    );
                    if converged {
                        break;
                    }
                }
                Err(e) => {
                    warn!("Orchestrator: calibration capture failed: {}", e);
                    sleep(Duration::from_secs(2)).await;
                }
            }
        }

        let settings = exposure.current();
        let calib_msg = format!(
            "Calibration done: ISO {} / {}µs{}",
            settings.iso,
            settings.shutter_us,
            if converged { "" } else { " (not converged: the exposure keeps adjusting, the lock waits)" }
        );
        self.log(&calib_msg).await;
        files.text(&calib_msg);
    }

    /// Exposure program of the night in session.log: aurora priority (and
    /// why it is off), long ceiling with the NPF rule, twilight ramp.
    async fn log_exposure_program(&self, config: &AppConfig, exposure: &ExposureController, files: &mut NightFiles) {
        let priority = if !config.exposure.aurora_priority {
            "Priorité aurore : désactivée (réglage)".to_string()
        } else if config.exposure.lock_in_run {
            "Priorité aurore : sans effet, l'exposition est verrouillée (Réglages avancés)".to_string()
        } else {
            format!(
                "Priorité aurore : active, pose longue jusqu'à {} s (pose maximale {} s, règle NPF {} s), pendant une aurore {} à {} s avec un gain jusqu'à ISO {}",
                secs_fr(exposure.long_ceiling_us()),
                secs_fr(config.longest_shutter_us()),
                npf_us(config).map(secs_fr).unwrap_or_else(|| "sans limite".into()),
                secs_fr(crate::core::exposure::AURORA_CEILING_WEAK_US),
                secs_fr(crate::core::exposure::AURORA_CEILING_STRONG_US),
                exposure.iso_max()
            )
        };
        self.log(&priority).await;
        files.text(&priority);
        if config.location.is_some() {
            let ramp = format!(
                "Rampe crépusculaire : tant que le Soleil est au-dessus de {}°, l'exposition suit la lumière plus vite et le verrou attend",
                crate::core::sky::LOCK_SUN_DEG
            );
            files.text(&ramp);
        }
    }

    /// Aurora priority and twilight ramp after the analysis of a frame:
    /// moves the exposure ceiling, logs the changes (session.log, home
    /// screen) and returns what goes to event.jsonl.
    async fn exposure_program(&self, files: &mut NightFiles, night: &mut NightLoop, det: &DetectionResult, ramp: bool) -> ProgramEvent {
        let target = night.exposure.aurora_step(det.detected.then_some(det.confidence));
        let long = night.exposure.long_ceiling_us();
        let active = night.exposure.priority_active();
        let priority = if target < long {
            PriorityPhase::Shortening
        } else if active {
            PriorityPhase::Returning
        } else {
            PriorityPhase::Idle
        };
        let mut lines = Vec::new();
        if priority != night.program.priority {
            lines.push(match priority {
                PriorityPhase::Shortening => format!(
                    "Priorité aurore : aurore détectée (score {:.2}), pose ramenée à {} s dès la photo suivante, gain jusqu'à ISO {}",
                    det.aurora_score, secs_fr(target), night.exposure.iso_max()
                ),
                PriorityPhase::Returning => format!(
                    "Priorité aurore : plus d'aurore détectée, retour progressif vers la pose de {} s",
                    secs_fr(long)
                ),
                PriorityPhase::Idle => {
                    let e = night.exposure.current();
                    format!("Priorité aurore : pose longue retrouvée ({} s, ISO {})", secs_fr(e.shutter_us), e.iso)
                }
            });
            night.program.priority = priority;
        }
        if ramp != night.program.ramp {
            lines.push(if ramp {
                format!(
                    "Rampe crépusculaire : l'exposition suit la baisse de lumière, verrou seulement sous {}°",
                    crate::core::sky::LOCK_SUN_DEG
                )
            } else {
                format!("Rampe crépusculaire terminée : Soleil sous {}°", crate::core::sky::LOCK_SUN_DEG)
            });
            night.program.ramp = ramp;
        }
        for line in &lines {
            self.log(line).await;
            files.text(line);
        }
        // Home screen
        let e = night.exposure.current();
        let home = match priority {
            PriorityPhase::Shortening => Some(format!("Priorité aurore : pose raccourcie à {} s (ISO {}) pendant l'aurore", secs_fr(e.shutter_us), e.iso)),
            PriorityPhase::Returning => Some(format!("Priorité aurore : retour vers la pose de {} s (actuellement {} s)", secs_fr(long), secs_fr(e.shutter_us))),
            PriorityPhase::Idle if ramp => Some("Rampe crépusculaire : l'exposition suit la tombée de la nuit".to_string()),
            PriorityPhase::Idle => None,
        };
        if home != night.program.home {
            night.program.home = home.clone();
            *self.state.exposure_program.write().await = home;
        }
        ProgramEvent {
            ceiling_us: active.then_some(night.exposure.ceiling_us()),
            target_us: (target < long || active).then_some(target),
            ramp,
        }
    }

    /// SAFE mode captures all night (RUN), FILTER mode watches for an aurora.
    async fn enter_first_phase(&self, is_safe_mode: bool, sm: &mut StateMachine, files: &mut NightFiles) {
        let phase = first_phase(is_safe_mode);
        sm.set_phase(phase);
        self.set_phase(phase).await;
        if is_safe_mode {
            info!("Orchestrator: SAFE mode → Run directly");
            self.power_profile(PowerProfile::Capture).await;
            self.log("Phase: RUN (SAFE mode — capture toute la nuit)").await;
            files.text("Phase: RUN (SAFE mode)");
        } else {
            info!("Orchestrator: FILTER mode → Watch");
            self.power_profile(PowerProfile::Watch).await;
            self.log("Phase: WATCH (FILTER mode — attente détection)").await;
            files.text("Phase: WATCH (FILTER mode)");
        }
    }

    /// End of the night: timer (N hours from now) or time range.
    async fn log_night_mode(&self, config: &AppConfig, files: &mut NightFiles) {
        let msg = if let Some(hours) = config.time_range.duration_hours {
            let end = plus_secs(&self.now(), (hours * 3600.0) as i64);
            format!("Mode minuteur: {}h → fin prévue à {}", hours, end.strftime("%H:%M:%S"))
        } else {
            format!("Mode plage horaire: {} → {}", config.time_range.start, config.time_range.end)
        };
        self.log(&msg).await;
        files.text(&msg);
    }

    /// The next step of the night must end within its exposure, this pause
    /// and [`STEP_BUDGET`].
    fn expect_step(&self, config: &AppConfig, pause: Duration) {
        // The capture itself gives up after 3 exposures and 20 s
        let exposure = Duration::from_micros(config.longest_shutter_us()) * 4;
        self.state.expect_progress_within(STEP_BUDGET + exposure + pause);
    }

    /// The report of this night: a new one, or the one of the same night
    /// written before a power cut.
    fn start_report(&self, night: Option<&str>, resumes: u32) -> NightReport {
        let previous = NightReport::load(&self.state.paths.night_report)
            .filter(|r| resumes > 0 && night.is_some() && r.night.as_deref() == night);
        let mut report = previous.unwrap_or_else(|| NightReport {
            night: night.map(str::to_string),
            started_epoch_ms: self.now().timestamp().as_millisecond(),
            ..Default::default()
        });
        // The count of the marker starts again once a resumed night works
        report.resumes = if resumes > 0 { (report.resumes + 1).max(resumes) } else { 0 };
        report.stop = StopReason::Running;
        self.save_report(&mut report);
        report
    }

    /// Write the report next to the config (best effort).
    fn save_report(&self, report: &mut NightReport) {
        report.ended_epoch_ms = self.now().timestamp().as_millisecond();
        if let Err(e) = report.save(&self.state.paths.night_report) {
            warn!("Orchestrator: cannot write the night report: {}", e);
        }
    }

    /// Note the room taken per hour by this night: the key plugged in tomorrow
    /// may be another one. Read from the key, on a blocking thread.
    fn save_pace(&self, config: &AppConfig) -> tokio::task::JoinHandle<()> {
        let (mount, path) = (PathBuf::from(&config.storage.mount_point), self.state.paths.night_pace.clone());
        let format = config.capture.output_format;
        let key = self.storage.is_available();
        tokio::task::spawn_blocking(move || {
            if let Some(bytes_per_hour) = key.then(|| crate::web::gallery::recent_night_rate(&mount)).flatten() {
                let _ = night_report::NightPace { bytes_per_hour, format }.save(&path);
            }
        })
    }

    /// The key is gone, or refuses the photos: try to get it back. Nothing is
    /// photographed meanwhile (there is nowhere to write). `false` once
    /// [`KEY_GIVE_UP`] is over.
    async fn recover_key(&self, config: &AppConfig, files: &mut NightFiles, night: &mut NightLoop) -> bool {
        if night.key.lost() {
            warn!("Orchestrator: USB key lost");
            self.log("[!] Clé USB perdue : nouvel essai toutes les 30 s, aucune photo en attendant").await;
        }
        if night.key.gave_up() {
            self.log("Clé USB introuvable ou défectueuse depuis 30 min : fin de la nuit").await;
            return false;
        }
        // Open files would prevent the key from being unmounted
        files.logger = None;
        // Also when it is "not available": a damaged key is turned read-only by
        // Linux and stays mounted, and only comes back once unmounted
        if night.key.needs_remount() || !self.storage.is_available() {
            let _ = self.storage.unmount().await;
        }
        let path = PathBuf::from(&config.storage.mount_point);
        if !self.storage.is_available() {
            if let Err(e) = self.storage.mount().await {
                warn!("Orchestrator: remount failed: {}", e);
            }
        }
        if self.key_writes(&path) {
            let marker_path = self.state.paths.night_marker.clone();
            let session = files.name.clone().or_else(|| NightMarker::load(&marker_path).and_then(|m| m.session));
            let reopened = self.open_night_files(&path, session.as_deref(), &marker_path).await;
            if reopened.logger.is_some() {
                *files = reopened;
                if let Some(last) = files.path.as_deref().and_then(layout::max_frame_number) {
                    night.frame_number = night.frame_number.max(last + 1);
                }
                night.report.night = files.name.clone();
                night.report.remounts += 1;
                night.key.recovered();
                // Perhaps another key, with more room
                night.raw_for_auroras = false;
                night.jpeg_only = false;
                let msg = "Clé USB retrouvée : la nuit continue";
                self.log(msg).await;
                files.text(msg);
                return true;
            }
        }
        sleep(KEY_RETRY).await;
        true
    }

    /// Note in the night marker that the night is running at this time.
    /// `proven`: this start took photos for a while, so the count of the
    /// restarts begins again (it only stops a board that keeps falling).
    fn touch_marker(&self, proven: bool) {
        let path = &self.state.paths.night_marker;
        let Some(mut marker) = NightMarker::load(path) else { return };
        let now = self.clock.now().as_millisecond();
        if !proven && marker.seen_epoch_ms.is_some_and(|seen| now - seen < MARKER_EVERY.as_millis() as i64) {
            return;
        }
        marker.seen_epoch_ms = Some(now);
        if proven {
            marker.resumes = 0;
        }
        if let Err(e) = marker.save(path) {
            warn!("Orchestrator: cannot update night marker: {}", e);
        }
    }

    /// The camera has been silent for [`CAMERA_SILENT`], even after the resets of
    /// its USB link: restart the board, once per night. The marker resumes
    /// the night. `false`: already done, or refused.
    async fn restart_board(&self, files: &mut NightFiles, night: &mut NightLoop) -> bool {
        let path = &self.state.paths.night_marker;
        let Some(mut marker) = NightMarker::load(path).filter(|m| !m.rebooted) else { return false };
        marker.rebooted = true;
        marker.seen_epoch_ms = Some(self.clock.now().as_millisecond());
        // Written first: never a loop of restarts
        if let Err(e) = marker.save(path) {
            warn!("Orchestrator: no restart, night marker not written: {}", e);
            return false;
        }
        let msg = "Caméra muette depuis 30 min : redémarrage du Raspberry Pi, la nuit reprendra seule";
        self.log(msg).await;
        files.text(msg);
        if let Some(ref mut sl) = files.logger {
            let _ = sl.flush();
        }
        night.report.stop = StopReason::Restart;
        night.report.camera_failures += night.failures.total();
        self.save_report(&mut night.report);
        self.camera.set_pace(Pace::default()).await;
        let _ = self.storage.sync().await;
        match self.system.reboot().await {
            Ok(()) => {
                self.set_phase(Phase::Shutdown).await;
                true
            }
            Err(e) => {
                night.report.stop = StopReason::Running;
                night.report.camera_failures -= night.failures.total();
                self.log(&format!("Redémarrage impossible ({}) : la nuit continue", e)).await;
                false
            }
        }
    }

    /// Write one file on the key. A key that no longer answers counts as a
    /// failure instead of freezing the night.
    async fn store(&self, path: &str, data: &[u8]) -> bool {
        let error = match tokio::time::timeout(SAVE_TIMEOUT, self.storage.save_file(path, data)).await {
            Ok(Ok(())) => return true,
            Ok(Err(e)) => e.to_string(),
            Err(_) => format!("la clé ne répond pas après {} s", SAVE_TIMEOUT.as_secs()),
        };
        error!("Orchestrator: {} not saved: {}", path, error);
        false
    }

    /// The capture loop, until the end of the night.
    async fn capture_loop(&self, config: &AppConfig, files: &mut NightFiles, night: &mut NightLoop, mode: &str) -> StopReason {
        loop {
            // Check for external shutdown signal
            if self.is_shutdown().await {
                info!("Orchestrator: shutdown signal received");
                return StopReason::Interrupted;
            }
            if night.heat.stop() {
                return StopReason::TooHot;
            }
            let pause = config.capture.watch_interval_secs.max(config.capture.capture_interval_secs as u64);
            self.expect_step(config, Duration::from_secs(pause.max(300)));
            if night.report_saved_at.elapsed() >= Duration::from_secs(night_report::SAVE_EVERY_SECS) {
                self.save_report(&mut night.report);
                self.save_pace(config);
                night.report_saved_at = tokio::time::Instant::now();
            }

            if night.marker_saved_at.elapsed() >= MARKER_EVERY {
                self.touch_marker(night.photographed && night.started_at.elapsed() >= RESUME_PROVEN);
                night.marker_saved_at = tokio::time::Instant::now();
            }

            let now = self.now();
            let window = night.window.check(now.clone());
            if window == WindowState::Wait {
                if night.wait_iters.is_multiple_of(30) {
                    let wait_msg = format!(
                        "Attente du début de plage (actuel: {}, début: {})",
                        now.strftime("%H:%M:%S"), config.time_range.start
                    );
                    info!("Orchestrator: {}", wait_msg);
                    self.log(&wait_msg).await;
                    files.text(&wait_msg);
                }
                night.wait_iters += 1;
                sleep(Duration::from_secs(10)).await;
                continue;
            }

            // Log each loop iteration so we can trace from session.log
            let should_stop = window == WindowState::Stop;
            let iter_msg = format!(
                "[loop] heure={} phase={:?} should_stop={}",
                now.strftime("%H:%M:%S"), night.sm.phase(), should_stop
            );
            info!("Orchestrator: {}", iter_msg);
            files.text(&iter_msg);

            if should_stop {
                let stop_msg = format!("Heure de fin de plage atteinte ({}) — arret capture", now.strftime("%H:%M:%S"));
                info!("Orchestrator: {}", stop_msg);
                self.log(&stop_msg).await;
                files.text(&stop_msg);
                return StopReason::TimeUp;
            }

            if !self.storage.is_available() || night.key.needs_recovery() {
                night.photo_at = tokio::time::Instant::now(); // the camera is not asked
                if !self.recover_key(config, files, night).await {
                    return StopReason::KeyLost;
                }
                continue;
            }
            if !self.check_storage(config, files).await {
                return StopReason::KeyFull;
            }
            self.spare_key(config, files, night).await;

            self.foreground_step(config, files, night).await;

            let current_phase = night.sm.phase();
            let exposure = night.exposure.current();
            let (mut live_capture_interval, live_watch_interval) = self.live_intervals(&mut night.detector).await;
            if night.daylight {
                live_capture_interval = live_capture_interval.max(DAYLIGHT_INTERVAL_SECS);
            }

            // Too hot: at least a minute between two photos, aurora or not
            let cooling = night.heat.interval_secs();
            let regular_secs = config.capture.regular_secs.map(|n| n.max(cooling));
            let calm = calm_secs(&config.capture, night.last_aurora_at.clone(), self.now()).max(cooling);
            let wants_raw = captures_raw_now(current_phase, config.capture.output_format);
            self.camera.set_pace(night_pace(current_phase, regular_secs.unwrap_or(live_capture_interval.max(calm)), &config.capture)).await;
            let capture_started = tokio::time::Instant::now();
            if current_phase == Phase::Run {
                night.beat.start(capture_started);
            }
            let Some((analysis_frame, raw_frame)) = self.capture(current_phase, wants_raw, &exposure, &mut night.failures, files).await else {
                if night.photo_at.elapsed() >= CAMERA_SILENT && self.restart_board(files, night).await {
                    return StopReason::Restart;
                }
                continue;
            };
            night.photo_at = tokio::time::Instant::now();
            night.photographed = true;
            let capture_ms = capture_started.elapsed().as_millis() as u64;
            if let Some(n) = analysis_frame.metadata.retaken {
                night.report.retaken += n as u64;
                files.text(&format!("Pose perdue par la liaison USB de la caméra, refaite aussitôt ({} depuis le début)", night.report.retaken));
            }
            let cpu_temp_c = self.system.temperature_c();
            self.watch_heat(config, files, night, analysis_frame.metadata.sensor_temp_c, cpu_temp_c).await;

            let sky = self.update_gate(config, files, night).await;
            // Morning of a night that ends around sunrise: no aurora can be
            // seen any more, a photo from time to time is enough
            night.daylight = config.time_range.sunrise_end
                && sky.as_ref().is_some_and(|s| s.sun_alt_deg > crate::core::sky::SUN_SUSPEND_DEG);
            night.exposure.set_daylight(night.daylight);
            let ramp = night.twilight_ramp(sky.as_ref());
            night.foreground.sun_near = sky.as_ref().is_some_and(|s| s.sun_alt_deg > crate::core::sky::LOCK_SUN_DEG);
            night.foreground.light = foreground::landscape_light(
                &analysis_frame.data, analysis_frame.width, analysis_frame.height, config.detection.roi_top_percent,
            ).map(|l| (exposure, l));
            let det_result = night.analyze(&analysis_frame, config, current_phase, ramp);
            let program = self.exposure_program(files, night, &det_result, ramp).await;
            let watch_thumb = if current_phase == Phase::Watch {
                self.save_watch_thumbnail(config, files, night, &analysis_frame).await
            } else {
                None
            };

            // ─── Session logging ────────────────────────────
            let mut event = night_event(NightEventInput {
                timestamp: self.now().strftime("%Y-%m-%dT%H:%M:%S").to_string(),
                config,
                mode,
                phase: current_phase,
                exposure: &exposure,
                detection: &det_result,
                consecutive_hits: night.confirmation.hits(),
                frame_number: night.frame_number,
                capture_ms,
                reported: &analysis_frame.metadata,
            });
            if let Some(s) = sky {
                event.sun_alt_deg = Some(round2(s.sun_alt_deg));
                event.moon_alt_deg = Some(round2(s.moon_alt_deg));
                event.moon_illumination = Some(round2(s.moon_illumination));
            }
            event.cpu_temp_c = cpu_temp_c.map(round2);
            event.watch_thumb = watch_thumb;
            event.shutter_ceiling_us = program.ceiling_us;
            event.shutter_ceiling_target_us = program.target_us;
            event.twilight_ramp = program.ramp;
            if let Some(ref mut logger) = files.logger {
                if let Err(e) = logger.log_event(&event) {
                    warn!("Orchestrator: log event failed: {}", e);
                }
            }

            // ─── Power-cut safety: push the logs to the USB key every ~6 frames ─
            night.iterations += 1;
            if night.iterations.is_multiple_of(6) {
                if let Some(ref mut sl) = files.logger {
                    if let Err(e) = sl.flush() {
                        warn!("Orchestrator: session log sync failed: {}", e);
                    }
                }
            }

            // ─── Phase-specific logic ───────────────────────
            match current_phase {
                Phase::Watch => {
                    night.report.watched += 1;
                    night.pretrigger.push(analysis_frame, self.now(), det_result.detected, event, &exposure);
                    self.watch_step(config, files, night, &det_result, live_watch_interval.max(cooling as u64)).await
                }
                Phase::Run => {
                    night.report.add_timing(capture_ms, exposure.shutter_us);
                    let shot = Shot { frame: &analysis_frame, raw: raw_frame.as_ref(), detected: det_result.detected, exposure: &exposure };
                    self.run_step(config, files, night, shot).await;
                    if watches_again(config, night.last_aurora_at.clone(), self.now()) {
                        self.watch_again(config, files, night).await;
                    }
                    if night.heat.stop() {
                        continue; // this photo was the last one
                    }
                    if let Some(n) = regular_secs {
                        let missed = night.beat.wait(n).await;
                        if missed > 0 {
                            files.text(&format!("Timelapse régulier: photo trop longue, {} image(s) manquante(s)", missed));
                        }
                    } else {
                        // Read again: this photo may be the first of an aurora
                        let calm = calm_secs(&config.capture, night.last_aurora_at.clone(), self.now()).max(night.heat.interval_secs());
                        let spent = capture_started.elapsed();
                        // Configured pause (hot-reloadable)
                        let pause = run_pause(live_capture_interval, spent).unwrap_or_default();
                        sleep(pause.max(Duration::from_secs(calm as u64).saturating_sub(spent))).await;
                    }
                }
                _ => {
                    // Should not happen but handle gracefully
                    sleep(Duration::from_secs(1)).await;
                }
            }
        }
    }

    /// Heat of the enclosure, read at every photo (`core::heat`).
    async fn watch_heat(&self, config: &AppConfig, files: &mut NightFiles, night: &mut NightLoop, sensor_c: Option<f64>, processor_c: Option<f64>) {
        crate::web::api::note_sensor_temp(&self.state, heat::plausible(sensor_c, processor_c)).await;
        let Some(change) = night.heat.observe(tokio::time::Instant::now(), sensor_c, processor_c, &config.heat) else { return };
        let msg = match change {
            HeatChange::Warm(t) => format!("La caméra chauffe : capteur à {:.0} °C", t),
            HeatChange::Slowed(t) => {
                night.report.heat_slowed = true;
                format!("Capteur à {:.0} °C depuis 5 min : une photo par minute, le temps de refroidir", t)
            }
            HeatChange::Released(t) => format!("Capteur redescendu à {:.0} °C : rythme normal", t),
            HeatChange::Stop(t) => format!("Capteur à {:.0} °C : fin de la nuit pour protéger l'objectif", t),
        };
        warn!("Orchestrator: heat: {:?}", change);
        self.log(&msg).await;
        files.text(&msg);
    }

    /// The long exposure of the landscape, once per night, when its moment
    /// has come (`core::foreground`). Never looked at by the detection.
    async fn foreground_step(&self, config: &AppConfig, files: &mut NightFiles, night: &mut NightLoop) {
        let secs = config.capture.foreground_secs;
        let Some((last, light)) = night.foreground.light else { return };
        if secs == 0 || night.sm.phase() != Phase::Run || night.foreground.done || night.foreground.tries >= foreground::MAX_TRIES
            || night.foreground.retry_at.is_some_and(|t| tokio::time::Instant::now() < t)
        {
            return;
        }
        let (sun_near, dark_seen) = (night.foreground.sun_near, night.program.ramp_over);
        let moment = foreground::Moment {
            since_start_secs: night.started_at.elapsed().as_secs(),
            since_aurora_secs: night.last_aurora_at.as_ref().map(|t| secs_between(t, &self.now())),
            hours_left: night.window.hours_left(self.now()),
            dusk: sun_near && !dark_seen,
            dawn: sun_near && dark_seen,
            daylight: night.daylight,
        };
        if !foreground::is_the_moment(&moment) {
            return;
        }
        night.foreground.tries += 1;
        let settings = foreground::exposure(&last, light, secs, config.exposure.iso_min, night.exposure.iso_max());
        self.expect_step(config, Duration::from_secs(secs as u64 * 4));
        self.camera.set_pace(Pace::default()).await;
        let shot = self.camera.capture_raw_and_jpg(&settings, Path::new("/tmp")).await;
        let msg = match shot {
            Ok((mut raw, mut jpg)) => {
                self.orientation(&mut jpg, Some(&mut raw)).await;
                let base = format!("{}{}", layout::FOREGROUND_PREFIX, self.now().strftime("%Y%m%d_%H%M%S"));
                let dng = if raw.raw_bytes.is_empty() { &raw.data } else { &raw.raw_bytes };
                let saved = self.store(&files.layout.foreground(&format!("{}.dng", base)), dng).await;
                if let Some(jpeg) = Some(jpg.raw_bytes).filter(|b| !b.is_empty()).or_else(|| encode_jpeg(&jpg.data, jpg.width, jpg.height)) {
                    self.store(&files.layout.foreground(&format!("{}.jpg", base)), &jpeg).await;
                }
                night.foreground.done = saved;
                if saved { format!("Pose longue du paysage enregistrée : {} s, ISO {}", secs_fr(settings.shutter_us), settings.iso) }
                else { "Pose longue du paysage non enregistrée".into() }
            }
            Err(e) => format!("Pose longue du paysage ratée : {}", e),
        };
        if !night.foreground.done {
            night.foreground.retry_at = Some(tokio::time::Instant::now() + Duration::from_secs(foreground::RETRY_SECS));
        }
        self.log(&msg).await;
        files.text(&msg);
    }

    /// Free space on the key: logged every frame; `false` stops the night
    /// before the file system gets full.
    async fn check_storage(&self, config: &AppConfig, files: &mut NightFiles) -> bool {
        let Ok(info) = self.storage.info() else {
            // df failed — USB may not be mounted, log it
            let msg = "[storage] df echoue - USB inaccessible ?";
            files.text(msg);
            warn!("Orchestrator: {}", msg);
            return true;
        };
        let status = info.status(
            config.storage.warning_percent as f64,
            config.storage.critical_percent as f64,
        );
        let storage_msg = format!("[storage] libre={:.1}% ({} octets) statut={:?}", info.free_percent(), info.free_bytes, status);
        files.text(&storage_msg);

        let msg = match storage_verdict(info.free_bytes, status) {
            StorageVerdict::Continue => return true,
            StorageVerdict::StopNearlyFull => "Stockage critique (< 50Mo restants) — Arrêt système immédiat",
            StorageVerdict::StopCritical => "Stockage critique (seuil %) — Arrêt session",
        };
        self.log(msg).await;
        files.text(msg);
        false
    }

    /// RAW all night on a key too small for it: from the moment what is left
    /// is only enough for the auroras of the next hours, the photos without
    /// aurora are kept as JPEG. Nothing already written is touched. Stays so
    /// until the end of the night: a timelapse that switches back and forth
    /// is worse than one that switches once.
    async fn spare_key(&self, config: &AppConfig, files: &mut NightFiles, night: &mut NightLoop) {
        if night.jpeg_only || night.dng_bytes == 0 || night.sm.phase() != Phase::Run
            || !matches!(config.capture.output_format, OutputFormat::RawDng | OutputFormat::RawAndJpg)
        {
            return;
        }
        let Ok(info) = self.storage.info() else { return };
        let usable = usable_bytes(info.total_bytes, info.free_bytes, config.storage.critical_percent as f64);
        let left = night.window.hours_left(self.now());
        if usable < jpeg_reserve_bytes(&config.capture, night.jpeg_bytes, left) {
            // An aurora all night (or a town taken for one): JPEG until the
            // morning rather than a camera stopped in the middle of the night
            night.jpeg_only = true;
            night.report.jpeg_only_epoch_ms = Some(self.now().timestamp().as_millisecond());
            let msg = "Clé presque pleine : JPEG pour toutes les photos, pour tenir plus longtemps";
            self.log(msg).await;
            files.text(msg);
            return;
        }
        if night.raw_for_auroras || usable >= aurora_reserve_bytes(&config.capture, night.dng_bytes, left) {
            return;
        }
        night.raw_for_auroras = true;
        night.report.raw_for_auroras_epoch_ms = Some(self.now().timestamp().as_millisecond());
        let msg = "Clé bientôt pleine : RAW réservé aux aurores, JPEG pour les autres photos jusqu'à la fin de la nuit";
        self.log(msg).await;
        files.text(msg);
    }

    /// Live config (hot-reload of mutable params): capture and watch
    /// intervals, detection thresholds (sensitivity, ROI…). Immutable params
    /// (mount_point, output_format, time_range) use the snapshot.
    async fn live_intervals(&self, detector: &mut AuroraDetector) -> (u32, u64) {
        let live_cfg: AppConfig = self.state.config.read().await.clone();
        detector.update_config(&live_cfg.detection);
        // 0 = next photo right after this one (the exposure sets the pace)
        (live_cfg.capture.capture_interval_secs, live_cfg.capture.watch_interval_secs.max(5))
    }

    /// One capture, format-aware. With RAW: a single capture returns the DNG
    /// (saved) and the JPEG (analysis). Temp files go to /tmp, not the key.
    /// `None` after a failure (logged, with a 5 min pause after 5 in a row).
    async fn capture(
        &self,
        phase: Phase,
        wants_raw: bool,
        exposure: &ExposureSettings,
        failures: &mut CameraFailures,
        files: &mut NightFiles,
    ) -> Option<(CaptureFrame, Option<CaptureFrame>)> {
        let result = if wants_raw {
            self.camera.capture_raw_and_jpg(exposure, Path::new("/tmp")).await.map(|(raw, jpg)| (jpg, Some(raw)))
        } else if phase == Phase::Watch {
            self.camera.capture_watch(exposure, Path::new("/tmp")).await.map(|f| (f, None))
        } else {
            self.camera.capture_jpg(exposure, Path::new("/tmp")).await.map(|f| (f, None))
        };
        let e = match result {
            Ok((mut jpg, mut raw)) => {
                failures.success();
                self.orientation(&mut jpg, raw.as_mut()).await;
                return Some((jpg, raw));
            }
            Err(e) => e,
        };
        let n = failures.failure();
        let (kind, label) = if wants_raw { ("RAW", "Capture RAW echouee") } else { ("JPG", "Capture echouee") };
        let fail_msg = format!("CAPTURE ECHEC {}: {} ({}/{})", kind, e, n, MAX_CAMERA_FAILURES);
        error!("Orchestrator: {}", fail_msg);
        self.log(&format!("{}: {} ({}/{})", label, e, n, MAX_CAMERA_FAILURES)).await;
        files.text(&fail_msg);
        if failures.needs_pause() {
            let pause = failures.start_pause();
            let pause_msg = format!("{} erreurs consecutives ({}) - pause {} s", MAX_CAMERA_FAILURES, kind, pause.as_secs());
            self.log(&pause_msg).await;
            files.text(&pause_msg);
            warn!("Orchestrator: {}", pause_msg);
            sleep(pause).await;
        }
        sleep(Duration::from_secs(5)).await;
        None
    }

    /// WATCH (FILTER mode): switch to RUN once the aurora is confirmed on
    /// consecutive frames, and photograph at once (before 1.21.0 the first
    /// photo waited for the watch interval). Otherwise wait for that interval.
    async fn watch_step(
        &self,
        config: &AppConfig,
        files: &mut NightFiles,
        night: &mut NightLoop,
        det: &DetectionResult,
        interval_secs: u64,
    ) {
        let confirmed = night.confirmation.observe(det.detected);
        if det.detected {
            info!(
                "Orchestrator: aurora detected ({}/{}) score={:.2} color={}",
                night.confirmation.hits(), config.detection.consecutive_required,
                det.aurora_score, det.aurora_color
            );
        }
        if confirmed {
            info!("Orchestrator: aurora CONFIRMED → RUN");
            night.sm.set_phase(Phase::Run);
            self.set_phase(Phase::Run).await;
            self.power_profile(PowerProfile::Capture).await;
            self.log("🌌 Aurore confirmée → capture intensive!").await;
            night.last_aurora_at = Some(self.now());
            self.save_pretrigger(files, night).await;
            return;
        }
        sleep(Duration::from_secs(interval_secs)).await;
    }

    /// *Aurores seulement*: no aurora for a while, back to WATCH (one frame per
    /// minute, nothing saved, CPU at minimum) until the next one.
    async fn watch_again(&self, config: &AppConfig, files: &mut NightFiles, night: &mut NightLoop) {
        night.sm.set_phase(Phase::Watch);
        night.confirmation = AuroraConfirmation::new(config.detection.consecutive_required);
        night.stacker = None;
        self.set_phase(Phase::Watch).await;
        self.power_profile(PowerProfile::Watch).await;
        let msg = format!(
            "Phase: WATCH (plus d'aurore depuis {} min : retour en surveillance)",
            config.detection.watch_again_minutes
        );
        self.log(&msg).await;
        files.text(&msg);
    }

    /// Sun and Moon at the place of the camera, gate of the detector for
    /// this frame. A new reason (or its end) goes to session.log and to the
    /// home screen. `None` without a place: no gate, as before 1.18.0.
    async fn update_gate(
        &self,
        config: &AppConfig,
        files: &mut NightFiles,
        night: &mut NightLoop,
    ) -> Option<crate::core::sky::SkyState> {
        let loc = config.location.as_ref()?;
        let sky = crate::core::sky::sky_state(self.clock.now(), loc.place());
        let gate = crate::core::sky::gate(&sky);
        night.detector.set_gate(gate.detection());
        if gate.reason != night.gate_reason {
            let msg = match &gate.reason {
                Some(r) => format!("Porte de détection : {}", r),
                None => "Porte de détection levée : seuils normaux".to_string(),
            };
            self.log(&msg).await;
            files.text(&msg);
            night.gate_reason = gate.reason.clone();
            *self.state.detection_gate.write().await = gate.reason;
        }
        Some(sky)
    }

    /// Watch thumbnail (data set): the analysis thumbnail of the frame in
    /// `watch/`, at most one every [`WATCH_THUMB_MIN_SECS`]. Returns its
    /// path relative to the night folder, for event.jsonl.
    async fn save_watch_thumbnail(
        &self,
        config: &AppConfig,
        files: &NightFiles,
        night: &mut NightLoop,
        frame: &CaptureFrame,
    ) -> Option<String> {
        if !config.detection.watch_thumbnails || files.path.is_none() {
            return None;
        }
        let now = self.now();
        if night.last_watch_thumb.as_ref().is_some_and(|t| secs_between(t, &now) < WATCH_THUMB_MIN_SECS) {
            return None;
        }
        let bytes = thumbnail_bytes(frame, config.capture.orientation)?;
        let name = format!("watch_{}.jpg", now.strftime("%Y%m%d_%H%M%S"));
        let saved = self.store(&files.layout.watch(&name), &bytes).await;
        night.key.saved(saved);
        if !saved {
            return None;
        }
        night.last_watch_thumb = Some(now);
        Some(format!("{}/{}", layout::WATCH_DIR, name))
    }

    /// Aurora confirmed (*Aurores seulement*): write the watch frames kept
    /// in memory, so the start of the aurora is on the key. JPEG only (the
    /// watch never reads the RAW), numbered before the first RUN frame.
    async fn save_pretrigger(&self, files: &mut NightFiles, night: &mut NightLoop) {
        let frames = night.pretrigger.drain();
        if frames.is_empty() {
            return;
        }
        let count = frames.len();
        let mut saved = 0;
        for b in frames {
            let suffix = if b.detected { "_AURORA" } else { "" };
            let name = format!("aurora_{}_{:05}{}.jpg", b.at.strftime("%Y%m%d_%H%M%S"), night.frame_number, suffix);
            let jpeg = if !b.frame.raw_bytes.is_empty() {
                Some(b.frame.raw_bytes.clone())
            } else {
                encode_jpeg(&b.frame.data, b.frame.width, b.frame.height)
            };
            let Some(jpeg) = jpeg else { continue };
            let stored = self.store(&files.layout.image(&name), &jpeg).await;
            night.key.saved(stored);
            night.report.count_photo(stored, b.detected);
            if !stored {
                continue;
            }
            self.save_thumbnail(&files.layout, &b.frame, &name).await;
            let mut event = b.event;
            event.frame_number = Some(night.frame_number);
            event.pretrigger = true;
            if let Some(ref mut logger) = files.logger {
                let _ = logger.log_event(&event);
            }
            night.stats.add_frame(b.exposure.iso, b.exposure.shutter_us, b.detected, b.frame.metadata.sensor_temp_c, self.system.temperature_c());
            night.frame_number += 1;
            saved += 1;
        }
        let msg = format!("Pré-déclenchement : {} image(s) de surveillance d'avant la confirmation enregistrée(s) sur {}", saved, count);
        self.log(&msg).await;
        files.text(&msg);
    }

    /// RUN: save the frame already captured (no second capture). A drop in
    /// detection never stops the capture (momentary gaps are common).
    async fn run_step(
        &self,
        config: &AppConfig,
        files: &mut NightFiles,
        night: &mut NightLoop,
        shot: Shot<'_>,
    ) {
        if shot.detected {
            night.last_aurora_at = Some(self.now());
        }
        if let Some(r) = shot.raw {
            night.dng_bytes = r.raw_bytes.len().max(r.data.len()) as u64;
            // Not told by the simulated camera: a quarter of the RAW
            let jpeg = shot.frame.raw_bytes.len() as u64;
            night.jpeg_bytes = if jpeg > 0 { jpeg } else { night.dng_bytes / 4 };
        }
        let format = if night.raw_for_auroras { OutputFormat::JpgAuroraRaw } else { config.capture.output_format };
        let raw = shot.raw.filter(|_| !night.jpeg_only && keeps_raw(format, night.last_aurora_at.clone(), self.now()));
        let (saved, lines) = self.save_frame(config, &files.layout, shot.frame, raw, night.frame_number, shot.detected, &mut night.stacker).await;
        for line in lines {
            files.text(&line);
        }
        night.frame_number += 1;
        night.key.saved(saved);
        night.report.count_photo(saved, shot.detected);
        if !saved {
            return;
        }
        // Sensor temperature from the camera metadata, processor as fallback
        let sensor = shot.raw.map(|r| &r.metadata).unwrap_or(&shot.frame.metadata).sensor_temp_c;
        night.stats.add_frame(shot.exposure.iso, shot.exposure.shutter_us, shot.detected, sensor, self.system.temperature_c());
        if let Some(t) = heat::plausible(sensor, self.system.temperature_c()) {
            let before = night.report.sensor_max_c.unwrap_or(f64::MIN);
            night.report.sensor_max_c = Some(before.max(t));
            let limit = crate::core::night_report::SENSOR_HOT_C;
            if t > limit && before <= limit {
                let msg = format!("Capteur à {:.0} °C, au-dessus de {:.0} °C : photos plus bruitées, boîtier trop fermé", t, limit);
                self.log(&msg).await;
                files.text(&msg);
            }
        }
    }

    /// SHUTDOWN: close the logs, write the aurora index, forget or keep the
    /// marker, leave the darks reminder, program the next wake-up (expedition),
    /// sync and power off.
    async fn finish_night(&self, config: &AppConfig, files: NightFiles, night: NightLoop, marker_path: &Path, stop: StopReason) {
        self.state.expect_progress_within(STEP_BUDGET);
        self.camera.set_pace(Pace::default()).await; // frees the camera
        // The key is written for the last time: lit until it can be removed
        self.set_light(Light::On).await;
        let interrupted = stop == StopReason::Interrupted;
        let NightLoop { stats, mut report, failures, .. } = night;
        report.stop = stop;
        report.camera_failures += failures.total();
        self.save_report(&mut report);
        let _ = tokio::time::timeout(Duration::from_secs(30), self.save_pace(config)).await;
        info!("Orchestrator: entering shutdown sequence");
        self.set_phase(Phase::Shutdown).await;
        self.log("Phase: SHUTDOWN").await;

        let NightFiles { mut logger, name, path, .. } = files;

        // Darks reminder shown on the home screen at the next power-on
        let dark_path = self.state.paths.dark_reminder.clone();
        if let Some(reminder) = stats.reminder(name, self.now().timestamp().as_millisecond()) {
            // Siril script of the night, with the master dark of its settings
            if let Some(dir) = path.as_deref() {
                let (iso, shutter_us, temp_c) = (reminder.iso, reminder.shutter_us, reminder.temp_c);
                match crate::core::siril_script::write_for_night(dir, iso, shutter_us, temp_c) {
                    Ok(Some(choice)) => {
                        let line = format!("Script Siril : {} (master dark {})", crate::core::siril_script::SCRIPT_NAME, choice.file());
                        if let Some(ref mut sl) = logger {
                            sl.log_text(&line);
                        }
                    }
                    Ok(None) => {}
                    Err(e) => warn!("Orchestrator: Siril script: {}", e),
                }
            }
            let reminder = reminder.merge(DarkReminder::load(&dark_path));
            let summary = reminder.summary();
            if let Err(e) = reminder.save(&dark_path) {
                warn!("Orchestrator: cannot write the darks reminder: {}", e);
            }
            if let Some(ref mut sl) = logger {
                sl.log_text(&summary);
            }
            self.log(&summary).await;
        }

        if let Some(mut sl) = logger {
            for line in report.text().lines() {
                sl.log_text(line);
            }
            sl.log_text("Fin de session");
            let _ = sl.flush();
        }

        // Spreadsheet of the auroras of the night (rewritten after a resume)
        if let Some(ref dir) = path {
            match layout::write_aurora_index(dir) {
                Ok(n) => self.log(&format!("aurores.csv : {} image(s) avec aurore", n)).await,
                Err(e) => warn!("Orchestrator: aurores.csv: {}", e),
            }
        }

        // Night finished normally: nothing to resume at next boot. An
        // external stop (power watch, systemd) keeps the marker.
        if !interrupted {
            NightMarker::remove(marker_path);
        }

        // Expedition: a Raspberry Pi 5 wakes itself up for the next night
        if !interrupted && config.expedition.enabled {
            if config.time_range.duration_hours.is_none() && self.system.can_wake() {
                let wake = wake_before(self.now(), config.time_range.start);
                match self.system.schedule_wake(wake.timestamp()).await {
                    Ok(()) => self.log(&format!("Expédition : réveil programmé le {}", wake.strftime("%d/%m à %H:%M"))).await,
                    Err(e) => self.log(&format!("Expédition : réveil automatique impossible ({})", e)).await,
                }
            } else {
                self.log("Expédition : rebranchez l'alimentation ce soir, la nuit démarrera seule").await;
            }
        }

        // Sync and unmount storage
        if let Err(e) = self.storage.sync().await {
            warn!("Orchestrator: sync failed: {}", e);
        }

        info!("Orchestrator: shutdown complete");

        self.power_off().await;
    }

    /// Power off, trying again when it fails: a Pi left on until the morning
    /// empties the battery.
    async fn power_off(&self) -> bool {
        for attempt in 1..=3 {
            match self.system.shutdown().await {
                Ok(()) => return true,
                Err(e) => error!("Orchestrator: system shutdown failed ({}/3): {}", attempt, e),
            }
            sleep(Duration::from_secs(10)).await;
        }
        self.log("[!] Extinction impossible : débranchez Aurion quand la LED de la clé est éteinte").await;
        false
    }

    /// Save a captured frame to storage.
    /// `analysis_frame` is the JPG frame used for analysis (always present);
    /// its `raw_bytes` hold the original full-resolution JPEG on the Pi.
    /// `raw_frame` is the pre-captured DNG (Some for RawDng/RawAndJpg).
    /// `is_aurora` controls whether `_AURORA` is appended to the filename.
    /// `stacker` accumulates frames when stacking is enabled. Returns whether
    /// the photo is on the key, and the lines to write in `session.log`
    /// (alignment of the stack).
    #[allow(clippy::too_many_arguments)]
    async fn save_frame(
        &self,
        config: &AppConfig,
        night: &NightLayout,
        analysis_frame: &CaptureFrame,
        raw_frame: Option<&CaptureFrame>,
        frame_num: u64,
        is_aurora: bool,
        stacker: &mut Option<AlignedStack>,
    ) -> (bool, Vec<String>) {
        let mut saved = true;
        let timestamp = self.now().strftime("%Y%m%d_%H%M%S");
        let suffix = if is_aurora { "_AURORA" } else { "" };
        let base = format!("aurora_{}_{:05}{}", timestamp, frame_num, suffix);
        let denoise = &config.capture.denoise;
        info!("Orchestrator: save_frame frame={} format={:?} aurora={}", frame_num, config.capture.output_format, is_aurora);

        // Full-resolution processing only when a treatment is enabled.
        let processed = self.process_jpeg(analysis_frame, denoise).await;

        // RAW only, and no RAW for this one: the key fills up (`spare_key`)
        if config.capture.output_format.saves_jpg() || raw_frame.is_none() {
            let filename = format!("{}.jpg", base);
            match &processed {
                Some(p) if !p.jpeg.is_empty() => {
                    if !self.store(&night.image(&filename), &p.jpeg).await {
                        saved = false;
                    } else {
                        self.save_thumbnail(night, analysis_frame, &filename).await;
                        if p.hot_pixels_fixed > 0 {
                            info!("Orchestrator: {} ({} pixels chauds corrigés)", filename, p.hot_pixels_fixed);
                        }
                    }
                }
                _ => error!("Orchestrator: no JPEG data to save for frame {}", frame_num),
            }
        }

        if let Some(raw) = raw_frame {
            let dng_bytes = if !raw.raw_bytes.is_empty() { &raw.raw_bytes } else { &raw.data };
            let dng_name = format!("{}.dng", base);
            if !self.store(&night.image(&dng_name), dng_bytes).await {
                saved = false;
            } else if !config.capture.output_format.saves_jpg() {
                // RAW only: the gallery still gets a preview of each frame
                self.save_thumbnail(night, analysis_frame, &dng_name).await;
            }
        }

        // ─── Stacking: one extra, less noisy image every N frames ───
        // Frames are aligned on the stars of the first one of the stack
        // (core::align); a frame that cannot be aligned is left out, so a
        // stack is closed every N frames offered, with the frames it holds.
        let mut lines = Vec::new();
        if denoise.stack_frames >= 2 {
            if let Some((w, h, rgb)) = processed.and_then(|p| p.full) {
                let roi = config.detection.roi_top_percent;
                let mut st = match stacker.take() {
                    Some(st) if st.dimensions() == (w, h) && st.roi_top_percent() == roi => st,
                    _ => AlignedStack::new(w, h, roi),
                };
                let target = denoise.stack_frames;
                let joined = tokio::task::spawn_blocking(move || {
                    let outcome = st.add_frame(&rgb);
                    let mut done = None;
                    if st.seen() >= target {
                        let n = st.count();
                        done = Some((n, if n >= 2 { st.result() } else { None }));
                        st.reset();
                    }
                    (st, outcome, done)
                })
                .await;
                let Ok((st, outcome, done)) = joined else {
                    error!("Orchestrator: stacking task failed");
                    return (saved, lines);
                };
                *stacker = Some(st);
                info!("Orchestrator: {}", outcome.describe(frame_num));
                lines.push(outcome.describe(frame_num));
                match done {
                    Some((n, Some(stacked))) => {
                        let name = format!("aurora_{}_{:05}_STACK{}{}.jpg", timestamp, frame_num, n, suffix);
                        let original = analysis_frame.raw_bytes.clone();
                        let jpeg = tokio::task::spawn_blocking(move || {
                            encode_jpeg(&stacked, w, h).map(|j| crate::core::jpeg::transplant_exif(&original, j))
                        })
                        .await
                        .ok()
                        .flatten();
                        match jpeg {
                            Some(j) => {
                                if self.store(&night.image(&name), &j).await {
                                    self.save_thumbnail(night, analysis_frame, &name).await;
                                    info!("Orchestrator: saved {} ({} images empilées)", name, n);
                                    lines.push(format!("EMPILEMENT {} : {} images sur {}", name, n, target));
                                }
                            }
                            None => error!("Orchestrator: stack encoding failed"),
                        }
                    }
                    Some((n, None)) => lines.push(format!(
                        "EMPILEMENT abandonné : {} image(s) recalée(s) sur {}, 2 au minimum",
                        n, target
                    )),
                    None => {}
                }
            }
        }
        (saved, lines)
    }

    /// Prepare the JPEG to save: the original bytes when no treatment is
    /// enabled (no decode at all, lowest CPU use), otherwise decode the full
    /// image, remove hot pixels, re-encode (quality 92) and keep the EXIF.
    async fn process_jpeg<'a>(&self, frame: &'a CaptureFrame, denoise: &DenoiseConfig) -> Option<ProcessedJpeg<'a>> {
        // Default settings: the capture is saved as is, borrowed (no copy of
        // the ~5 MB JPEG nor of the pixels for every frame)
        if !frame.raw_bytes.is_empty() && !denoise.needs_full_decode() {
            return Some(ProcessedJpeg { jpeg: std::borrow::Cow::Borrowed(&frame.raw_bytes), full: None, hot_pixels_fixed: 0 });
        }
        let original = frame.raw_bytes.clone();
        let fallback_rgb = (frame.data.clone(), frame.width, frame.height);
        let denoise = denoise.clone();
        tokio::task::spawn_blocking(move || {
            // Mock / test frames have no original JPEG: use the RGB pixels.
            let (mut rgb, w, h) = if original.is_empty() {
                fallback_rgb
            } else {
                match image::load_from_memory_with_format(&original, image::ImageFormat::Jpeg) {
                    Ok(img) => {
                        let rgb = img.to_rgb8();
                        let (w, h) = rgb.dimensions();
                        (rgb.into_raw(), w, h)
                    }
                    // Undecodable: keep the original file untouched
                    Err(_) => return Some(ProcessedJpeg { jpeg: original.into(), full: None, hot_pixels_fixed: 0 }),
                }
            };
            let fixed = if denoise.hot_pixels {
                crate::core::denoise::remove_hot_pixels(&mut rgb, w, h, denoise.hot_pixel_threshold)
            } else {
                0
            };
            let jpeg = if denoise.hot_pixels || original.is_empty() {
                let encoded = encode_jpeg(&rgb, w, h)?;
                crate::core::jpeg::transplant_exif(&original, encoded)
            } else {
                original
            };
            let full = (denoise.stack_frames >= 2).then_some((w, h, rgb));
            Some(ProcessedJpeg { jpeg: jpeg.into(), full, hot_pixels_fixed: fixed })
        })
        .await
        .ok()
        .flatten()
    }

    /// Gallery thumbnail (thumbs/<name>): the EXIF thumbnail of the capture
    /// when available (no encoding at all), otherwise a 320×240 resize of the
    /// analysis pixels.
    async fn save_thumbnail(&self, night: &NightLayout, frame: &CaptureFrame, filename: &str) {
        let orientation = self.state.config.read().await.capture.orientation;
        if let Some(buf) = thumbnail_bytes(frame, orientation) {
            self.store(&night.thumb(filename), &buf).await;
        }
    }

    /// If the previous night was interrupted, keep the hotspot up for
    /// [`RESUME_DELAY_SECS`] (the phone can cancel or resume at once), then
    /// return the marker and the plan to resume. `None`: normal ARM.
    async fn resume_window(&self) -> Option<(NightMarker, ResumePlan)> {
        let path = self.state.paths.night_marker.clone();
        let marker = NightMarker::load(&path)?;
        // Before any decision on the time (a phone can still correct it)
        if let Some(seen) = marker.clock_floor(self.clock.now()) {
            match self.system.set_clock(seen).await {
                Ok(()) => self.log(&format!("Horloge en retard après la coupure : remise à {}, dernière heure connue de la nuit",
                    crate::core::time::to_local(seen).strftime("%H:%M"))).await,
                Err(e) => warn!("Orchestrator: clock behind the interrupted night: {}", e),
            }
        }
        let config = self.state.config.read().await.clone();
        let range = TimeRange { start: config.time_range.start, end: config.time_range.end };
        if marker.resume_plan(self.now(), &range).is_none() {
            NightMarker::remove(&path);
            return None;
        }

        let deadline = tokio::time::Instant::now() + Duration::from_secs(RESUME_DELAY_SECS);
        *self.state.resume_at.write().await = Some(deadline);
        self.log(&format!(
            "Nuit interrompue (coupure de courant ?) : reprise automatique dans {} min",
            RESUME_DELAY_SECS / 60
        ))
        .await;
        let mut hotspot_tried = tokio::time::Instant::now();
        let by_user = loop {
            self.retry_hotspot(&mut hotspot_tried).await;
            let phase = *self.state.phase.read().await;
            if phase == Phase::Shutdown {
                *self.state.resume_at.write().await = None;
                return None;
            }
            if phase == Phase::Disconnect {
                break true; // "Reprendre maintenant"
            }
            if self.state.resume_at.read().await.is_none() {
                NightMarker::remove(&path); // cancelled from the phone
                return None;
            }
            if tokio::time::Instant::now() >= deadline {
                break false;
            }
            sleep(Duration::from_millis(500)).await;
        };
        *self.state.resume_at.write().await = None;

        // A phone may have corrected the clock meanwhile: decide again.
        let range = {
            let c = self.state.config.read().await;
            TimeRange { start: c.time_range.start, end: c.time_range.end }
        };
        match marker.resume_plan(self.now(), &range) {
            Some(plan) => {
                let mut marker = marker;
                marker.resumes += 1;
                self.set_phase(Phase::Disconnect).await;
                Some((marker, plan))
            }
            None => {
                NightMarker::remove(&path);
                if !by_user {
                    self.log("La nuit interrompue est terminée : pas de reprise").await;
                }
                // User asked to start: a fresh night (phase already DISCONNECT)
                None
            }
        }
    }

    /// The Aurion Wi-Fi did not start at power-on (chip not ready, driver):
    /// try again every [`HOTSPOT_RETRY`] until the night starts. It is the
    /// only way in, a phone cannot fix it. Called from the waiting loops, so
    /// never at the same time as the switch-off of the night.
    async fn retry_hotspot(&self, last: &mut tokio::time::Instant) {
        let failed = self.state.hotspot_error.lock().unwrap().is_some();
        let Some(network) = self.network.as_ref().filter(|_| failed && last.elapsed() >= HOTSPOT_RETRY) else { return };
        let net = self.state.config.read().await.network.clone();
        let result = network.start_ap(&net.ssid, &net.password, net.channel).await;
        *last = tokio::time::Instant::now();
        match result {
            Ok(()) => {
                *self.state.hotspot_error.lock().unwrap() = None;
                *self.state.hotspot_ready_at.lock().unwrap() = crate::sys::uptime_secs();
                self.log("Wi-Fi Aurion démarré après un nouvel essai").await;
            }
            Err(e) => {
                warn!("Orchestrator: Wi-Fi Aurion: {}", e);
                *self.state.hotspot_error.lock().unwrap() = Some(e.to_string());
            }
        }
    }

    /// ARM phase: wait for "Lancer la nuit". In expedition mode the night
    /// also starts on its own once nobody has used the interface for
    /// [`AUTO_START_IDLE_SECS`], provided the clock is reliable, the key
    /// is present and the camera answers.
    async fn wait_for_start(&self) {
        let idle_needed = Duration::from_secs(AUTO_START_IDLE_SECS);
        let mut announced = false;
        let mut camera_missing = false;
        let mut hotspot_tried = tokio::time::Instant::now();
        loop {
            self.retry_hotspot(&mut hotspot_tried).await;
            let phase = *self.state.phase.read().await;
            if phase != Phase::Arm {
                break;
            }
            let (enabled, mount) = {
                let c = self.state.config.read().await;
                (c.expedition.enabled, c.storage.mount_point.clone())
            };
            let health = crate::sys::storage_health(Path::new(&mount));
            let key_ok = health.writable && (health.is_mountpoint || !cfg!(feature = "rpi"));
            let next = if !enabled {
                AutoStart::Off
            } else if !self.state.clock_trusted() {
                AutoStart::Blocked("heure à confirmer : ouvrez cette page une fois depuis le téléphone")
            } else if !key_ok {
                AutoStart::Blocked("clé USB absente")
            } else if let Some(busy) = crate::web::api::night_blocker(&self.state).await {
                AutoStart::Blocked(busy)
            } else {
                let left = idle_needed.saturating_sub(self.state.idle_for());
                if left.is_zero() && !crate::web::api::camera_detected(&self.state).await {
                    // Wi-Fi kept: the person can still come back and see why
                    if !camera_missing {
                        self.log("Expédition : caméra absente, la nuit ne démarre pas. Vérifiez son câble").await;
                    }
                    camera_missing = true;
                    AutoStart::Blocked("caméra absente : vérifiez son câble")
                } else if left.is_zero() {
                    self.log("Expédition : démarrage automatique de la nuit").await;
                    self.set_phase(Phase::Disconnect).await;
                    break;
                } else {
                    if !announced {
                        self.log("Expédition : la nuit démarrera seule 5 min après la dernière utilisation de l'interface").await;
                        announced = true;
                    }
                    AutoStart::At(tokio::time::Instant::now() + left)
                }
            };
            *self.state.auto_start.write().await = next;
            if self.idle_power_off().await {
                break;
            }
            sleep(Duration::from_secs(1)).await;
        }
        *self.state.auto_start.write().await = AutoStart::Off;
    }

    /// Nobody has used the interface for `power.idle_off_minutes` and no night
    /// is in progress: power off, a forgotten camera empties its battery in
    /// the bag. In expedition mode only when the board can wake itself up for
    /// the night (Pi 5). `true` when the Pi is powering off.
    async fn idle_power_off(&self) -> bool {
        if !self.state.system_actions {
            return false;
        }
        let mut config = self.state.config.read().await.clone();
        let minutes = config.power.idle_off_minutes as u64;
        if minutes == 0
            || self.state.idle_for() < Duration::from_secs(minutes * 60)
            || crate::web::api::night_blocker(&self.state).await.is_some()
        {
            return false;
        }
        if config.expedition.enabled {
            if config.time_range.duration_hours.is_some() || !self.state.clock_trusted() || !self.system.can_wake() {
                return false;
            }
            self.plan_twilight_night(&mut config).await;
            let range = TimeRange { start: config.time_range.start, end: config.time_range.end };
            let BeforeNight::Sleep { wake, .. } = before_night(self.now(), &range, true) else {
                self.state.touch(); // night too close: look again later
                return false;
            };
            if self.system.schedule_wake(wake.timestamp()).await.is_err() {
                self.state.touch();
                return false;
            }
        }
        self.log(&format!("Aucune utilisation depuis {} min : extinction automatique", minutes)).await;
        let _ = self.storage.sync().await;
        self.set_phase(Phase::Shutdown).await;
        if self.power_off().await {
            return true;
        }
        self.set_phase(Phase::Arm).await;
        self.state.touch(); // next attempt after another idle period
        false
    }

    /// Apply a night power profile (best effort: never stops the night).
    async fn power_profile(&self, profile: PowerProfile) {
        if let Err(e) = self.system.set_power_profile(profile).await {
            warn!("Orchestrator: power profile {:?}: {}", profile, e);
        }
    }

    /// Set the shared phase (visible to web UI).
    async fn set_phase(&self, phase: Phase) {
        let mut p = self.state.phase.write().await;
        *p = phase;
    }

    /// Check if shutdown was requested externally.
    async fn is_shutdown(&self) -> bool {
        *self.state.phase.read().await == Phase::Shutdown
    }

    /// Add a log message to the shared buffer (visible in web UI).
    async fn log(&self, msg: &str) {
        info!("Orchestrator: {}", msg);
        self.state.add_log(msg.to_string()).await;
    }
}

// ─── Steps of the night: state and decisions ──────────────────────────
// The decisions of the capture loop are plain functions and small types,
// tested on their own below; the orchestrator only wires them to the ports.

/// Session logs and night folder on the key.
struct NightFiles {
    logger: Option<SessionLogger>,
    /// Folder name of the night (`None` without a session logger).
    name: Option<String>,
    layout: NightLayout,
    /// `sessions/<night>`; `None` without a session logger.
    path: Option<PathBuf>,
}

impl NightFiles {
    /// Line in session.log (nothing without a logger).
    fn text(&mut self, msg: &str) {
        if let Some(ref mut sl) = self.logger {
            sl.log_text(msg);
        }
    }
}

/// One capture of the loop, as the RUN step saves it.
struct Shot<'a> {
    /// JPEG used for analysis (and saved as JPEG).
    frame: &'a CaptureFrame,
    /// DNG of the same capture, when the camera produced one.
    raw: Option<&'a CaptureFrame>,
    detected: bool,
    exposure: &'a ExposureSettings,
}

/// Everything the capture loop keeps from one frame to the next.
struct NightLoop {
    sm: StateMachine,
    exposure: ExposureController,
    detector: AuroraDetector,
    confirmation: AuroraConfirmation,
    stacker: Option<AlignedStack>,
    iterations: u64,
    frame_number: u64,
    stats: NightStats,
    last_aurora_at: Option<ZonedDateTime>,
    failures: CameraFailures,
    window: NightWindow,
    beat: Beat,
    wait_iters: u64,
    /// Reason of the Sun/Moon gate in force (`None`: no gate).
    gate_reason: Option<String>,
    pretrigger: PretriggerBuffer,
    /// Last watch thumbnail written.
    last_watch_thumb: Option<ZonedDateTime>,
    /// Aurora priority and twilight ramp, as last logged.
    program: ProgramState,
    key: KeyWatch,
    report: NightReport,
    report_saved_at: tokio::time::Instant,
    started_at: tokio::time::Instant,
    marker_saved_at: tokio::time::Instant,
    /// Last answer of the camera (or the start of the night).
    photo_at: tokio::time::Instant,
    /// The camera answered since this start.
    photographed: bool,
    /// Size of the last DNG (0: none yet).
    dng_bytes: u64,
    /// The key fills up: RAW for the auroras only, see [`aurora_reserve_bytes`].
    raw_for_auroras: bool,
    /// Size of the last JPEG.
    jpeg_bytes: u64,
    /// Even the auroras in JPEG, see [`jpeg_reserve_bytes`].
    jpeg_only: bool,
    /// Sun above -6° in the morning of a night ending around sunrise.
    daylight: bool,
    foreground: ForegroundState,
    heat: HeatWatch,
}

/// Long exposure of the landscape of this night.
#[derive(Debug, Default)]
struct ForegroundState {
    done: bool,
    tries: u32,
    retry_at: Option<tokio::time::Instant>,
    /// Last photo of the sky: its exposure, and the light of the landscape.
    light: Option<(ExposureSettings, (f64, f64))>,
    sun_near: bool,
}

/// Beat of the regular timelapse: the photos start on a fixed grid, so a
/// slow one never shifts the following ones.
#[derive(Debug, Default)]
struct Beat {
    /// Grid point of the photo being taken.
    at: Option<tokio::time::Instant>,
}

impl Beat {
    /// First photo of the capture: the grid starts with it.
    fn start(&mut self, now: tokio::time::Instant) {
        self.at.get_or_insert(now);
    }

    /// Wait for the next grid point; returns how many were missed.
    async fn wait(&mut self, period_secs: u32) -> u64 {
        let now = tokio::time::Instant::now();
        let at = self.at.unwrap_or(now);
        let period = Duration::from_secs(period_secs.max(1) as u64);
        let beats = now.duration_since(at).as_millis().div_ceil(period.as_millis()).max(1) as u64;
        let next = at + Duration::from_secs(beats * period_secs.max(1) as u64);
        self.at = Some(next);
        tokio::time::sleep_until(next).await;
        beats - 1
    }
}

/// State of the USB key during the night.
#[derive(Debug, Clone, Default)]
pub struct KeyWatch {
    /// Photos not saved in a row.
    failures: u32,
    /// Nothing written since.
    since: Option<tokio::time::Instant>,
    /// The logs are closed: they are opened again once the key is back, even
    /// when the system mounted it by itself.
    away: bool,
}

impl KeyWatch {
    /// Result of a write on the key.
    pub fn saved(&mut self, ok: bool) {
        if ok {
            *self = Self::default();
        } else {
            self.failures += 1;
            self.since.get_or_insert_with(tokio::time::Instant::now);
        }
    }

    /// The key is mounted but refuses the photos.
    pub fn needs_remount(&self) -> bool {
        self.failures >= KEY_MAX_FAILURES
    }

    pub fn needs_recovery(&self) -> bool {
        self.away || self.needs_remount()
    }

    /// The key is not there: `true` the first time.
    pub fn lost(&mut self) -> bool {
        let first = !self.away;
        self.away = true;
        self.since.get_or_insert_with(tokio::time::Instant::now);
        first
    }

    pub fn gave_up(&self) -> bool {
        self.since.is_some_and(|t| t.elapsed() >= KEY_GIVE_UP)
    }

    /// Mounted again. When photos were refused, only the next one written
    /// proves that the key works: the give-up delay keeps running.
    pub fn recovered(&mut self) {
        if self.failures == 0 {
            self.since = None;
        }
        self.failures = 0;
        self.away = false;
    }
}

/// Where the aurora priority stands, for its messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum PriorityPhase {
    /// Long ceiling, no aurora.
    #[default]
    Idle,
    /// Aurora: the ceiling goes down to 8 to 4 s.
    Shortening,
    /// No more aurora: the ceiling goes back up.
    Returning,
}

#[derive(Debug, Clone, Default)]
struct ProgramState {
    priority: PriorityPhase,
    ramp: bool,
    /// The Sun went below `LOCK_SUN_DEG`: the twilight ramp is over.
    ramp_over: bool,
    home: Option<String>,
}

/// Exposure program values of one frame for event.jsonl.
struct ProgramEvent {
    ceiling_us: Option<u64>,
    target_us: Option<u64>,
    ramp: bool,
}

/// Exposure controller of a night: the aurora priority is on unless turned
/// off, or the exposure lock is chosen (the user wants a fixed exposure).
pub fn exposure_controller(config: &AppConfig) -> ExposureController {
    let c = ExposureController::from_config(&config.night_exposure());
    if config.exposure.aurora_priority && !config.exposure.lock_in_run {
        c.with_aurora_priority(npf_us(config))
    } else {
        c
    }
}

/// Longest exposure before the stars trail with the lens of the settings
/// (NPF rule, `core::lens`), in µs.
fn npf_us(config: &AppConfig) -> Option<u64> {
    let n = config.capture.aperture.unwrap_or(crate::core::lens::DEFAULT_APERTURE);
    let s = crate::core::lens::npf_max_exposure_s(config.capture.focal_length_mm, n, crate::camera::pixel_um());
    s.is_finite().then(|| (s * 1e6).round() as u64)
}

/// Seconds with a decimal comma, without a useless ",0": "8", "6,3".
pub fn secs_fr(us: u64) -> String {
    let s = format!("{:.1}", us as f64 / 1e6);
    s.strip_suffix(".0").unwrap_or(&s).replace('.', ",")
}

/// Seconds between two photos once the Sun is above -6° in the morning: saves the
/// key and the battery under a sky without visible aurora.
const DAYLIGHT_INTERVAL_SECS: u32 = 30;

/// Watch thumbnails: at most one every this many seconds (about one per
/// minute with the default watch interval of 60 s).
pub const WATCH_THUMB_MIN_SECS: i64 = 55;

/// JPEG thumbnail of a capture (320×240): the EXIF thumbnail when there is
/// one (no encoding), otherwise a resize of the analysis pixels.
fn thumbnail_bytes(frame: &CaptureFrame, orientation: Orientation) -> Option<Vec<u8>> {
    if let Some(thumb) = crate::core::jpeg::exif_thumbnail(&frame.raw_bytes) {
        let mut thumb = thumb.to_vec();
        orientation.tag(&mut thumb);
        return Some(thumb);
    }
    use image::{ImageBuffer, Rgb};
    let img = ImageBuffer::<Rgb<u8>, &[u8]>::from_raw(frame.width, frame.height, &frame.data[..])?;
    // Already the right way up
    let (w, h) = if frame.height > frame.width { (240, 320) } else { (320, 240) };
    let thumb = image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle);
    encode_jpeg(thumb.as_raw(), w, h)
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// One watch frame kept for the pre-trigger buffer.
pub struct BufferedFrame {
    pub frame: CaptureFrame,
    pub at: ZonedDateTime,
    pub detected: bool,
    pub event: SessionEvent,
    pub exposure: ExposureSettings,
}

/// The last `capacity` watch frames, in memory (RAM: lost on a power cut,
/// like a tmpfs). Memory: one full-resolution JPEG per frame (about 4 MB
/// on the HQ Camera, to measure) plus its analysis thumbnail.
pub struct PretriggerBuffer {
    capacity: usize,
    frames: std::collections::VecDeque<BufferedFrame>,
}

impl PretriggerBuffer {
    pub fn new(capacity: u32) -> Self {
        Self { capacity: capacity as usize, frames: Default::default() }
    }

    pub fn push(&mut self, frame: CaptureFrame, at: ZonedDateTime, detected: bool, event: SessionEvent, exposure: &ExposureSettings) {
        if self.capacity == 0 {
            return;
        }
        while self.frames.len() >= self.capacity {
            self.frames.pop_front();
        }
        self.frames.push_back(BufferedFrame { frame, at, detected, event, exposure: *exposure });
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Bytes held (JPEG + analysis pixels).
    pub fn bytes(&self) -> usize {
        self.frames.iter().map(|b| b.frame.raw_bytes.len() + b.frame.data.len()).sum()
    }

    /// Oldest first; the buffer is left empty.
    pub fn drain(&mut self) -> Vec<BufferedFrame> {
        self.frames.drain(..).collect()
    }
}

impl NightLoop {
    /// Exposure update (metering on the sky ROI only), then detection.
    /// Twilight ramp (audit IQ-5): in force while the Sun is above
    /// `LOCK_SUN_DEG` at the chosen place, over once it went below. No
    /// place: never (behaviour before 1.20.0).
    fn twilight_ramp(&mut self, sky: Option<&crate::core::sky::SkyState>) -> bool {
        let Some(s) = sky else { return false };
        if s.sun_alt_deg <= crate::core::sky::LOCK_SUN_DEG {
            self.program.ramp_over = true;
        }
        !self.program.ramp_over
    }

    fn analyze(&mut self, frame: &CaptureFrame, config: &AppConfig, phase: Phase, twilight_ramp: bool) -> DetectionResult {
        let roi_data = crop_roi(&frame.data, frame.width, frame.height, config.detection.roi_top_percent);
        let hist = compute_histogram(roi_data);
        // Metered at the exposure of this frame, before the update below
        let gain = self.exposure.detection_gain(&hist);
        // Timelapse: optionally freeze the exposure once capturing
        // (zero flicker; ramping can be done in post-processing). Only once
        // the exposure has reached the target: before 1.15.0 the lock froze
        // the underexposed end of the calibration for the whole night.
        // The twilight ramp keeps the lock waiting until the Sun is low.
        if !(phase == Phase::Run && config.exposure.lock_in_run && self.exposure.settled() && !twilight_ramp && !self.daylight) {
            self.exposure.update_with(&hist, phase, twilight_ramp);
        }
        // The detector extracts the ROI itself: give it the full frame
        // (passing the already-cropped ROI used to shrink the analysed
        // area to roi² — e.g. 65 % × 65 % = 42 % of the sky).
        if gain > 1.0 {
            let bright = crate::core::exposure::brighten(&frame.data, gain);
            return self.detector.analyze(&bright, frame.width, frame.height);
        }
        self.detector.analyze(&frame.data, frame.width, frame.height)
    }
}

/// Where the night stands at a given moment of the capture loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowState {
    /// Before the time range (time-range mode only).
    Wait,
    Capture,
    /// Timer elapsed, or time range left after being in it.
    Stop,
}

/// The capture window: timer mode (N hours from the start of the loop) or
/// time-range mode (stops when leaving the range, once it was entered).
#[derive(Debug, Clone)]
pub struct NightWindow {
    timer_secs: Option<i64>,
    range: TimeRange,
    start: ZonedDateTime,
    entered: bool,
}

impl NightWindow {
    pub fn new(duration_hours: Option<f64>, range: TimeRange, start: ZonedDateTime) -> Self {
        Self { timer_secs: duration_hours.map(|h| (h * 3600.0) as i64), range, start, entered: false }
    }

    pub fn check(&mut self, now: ZonedDateTime) -> WindowState {
        match self.timer_secs {
            Some(max) if secs_between(&self.start, &now) >= max => WindowState::Stop,
            Some(_) => WindowState::Capture,
            None if self.range.contains(now.time()) => {
                self.entered = true;
                WindowState::Capture
            }
            None if self.entered => WindowState::Stop,
            None => WindowState::Wait,
        }
    }
}

impl NightWindow {
    /// Hours until the end of the night.
    pub fn hours_left(&self, now: ZonedDateTime) -> f64 {
        let secs = match self.timer_secs {
            Some(max) => max - secs_between(&self.start, &now),
            None => (self.range.end.duration_since(now.time()).as_secs()).rem_euclid(86_400),
        };
        secs.max(0) as f64 / 3600.0
    }
}

/// Before a time-range night: what to do now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BeforeNight {
    Start,
    /// Power off and wake up at `wake` (the night starts in `hours` h).
    Sleep { wake: ZonedDateTime, hours: i64 },
    Wait,
}

/// Start now, wait, or (a Pi that can wake itself) power off until just
/// before the night when it starts in more than [`SLEEP_IF_START_IN_SECS`].
pub fn before_night(now: ZonedDateTime, range: &TimeRange, can_wake: bool) -> BeforeNight {
    if range.contains(now.time()) {
        return BeforeNight::Start;
    }
    let until_start = secs_between(&now, &next_occurrence(now.clone(), range.start));
    if can_wake && until_start > SLEEP_IF_START_IN_SECS {
        return BeforeNight::Sleep { wake: wake_before(now.clone(), range.start), hours: until_start / 3600 };
    }
    BeforeNight::Wait
}

/// Wake-up time for the next night starting at `start`.
pub fn wake_before(now: ZonedDateTime, start: Time) -> ZonedDateTime {
    plus_secs(&next_occurrence(now, start), -WAKE_LEAD_SECS)
}

/// Below this free space the night stops at once, before the file system
/// gets corrupted by a full disk.
pub const MIN_FREE_BYTES: u64 = 50_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageVerdict {
    Continue,
    /// Less than [`MIN_FREE_BYTES`] left.
    StopNearlyFull,
    /// Below the configured critical percentage.
    StopCritical,
}

/// Bytes the night can really use: it stops before eating into the reserve
/// (see [`storage_verdict`]).
pub fn usable_bytes(total: u64, free: u64, critical_percent: f64) -> u64 {
    free.saturating_sub(MIN_FREE_BYTES.max((total as f64 * critical_percent / 100.0) as u64))
}

/// Hours of aurora kept possible in RAW on a key that fills up.
pub const AURORA_RESERVE_HOURS: f64 = 3.0;

/// Room kept for the RAW of the auroras: what [`AURORA_RESERVE_HOURS`] of
/// aurora take (8 s exposures), or the rest of the night if it is shorter.
/// So a key with room for the whole night never gives anything up.
pub fn aurora_reserve_bytes(capture: &crate::core::config::CaptureConfig, dng_bytes: u64, hours_left: f64) -> u64 {
    let period = capture.period_secs(10.0); // 8 s and the camera overhead
    (hours_left.min(AURORA_RESERVE_HOURS) * 3600.0 / period * dng_bytes as f64) as u64
}

/// Hours of JPEG kept possible at the very end of the key.
pub const JPEG_RESERVE_HOURS: f64 = 2.0;

/// Room kept for the JPEG once the RAW of the auroras have used the rest:
/// [`JPEG_RESERVE_HOURS`] at the pace of a strong aurora (4 s exposures).
pub fn jpeg_reserve_bytes(capture: &crate::core::config::CaptureConfig, jpeg_bytes: u64, hours_left: f64) -> u64 {
    let period = capture.period_secs(6.0); // 4 s and the camera overhead
    (hours_left.min(JPEG_RESERVE_HOURS) * 3600.0 / period * jpeg_bytes as f64) as u64
}

pub fn storage_verdict(free_bytes: u64, status: StorageStatus) -> StorageVerdict {
    if free_bytes < MIN_FREE_BYTES {
        StorageVerdict::StopNearlyFull
    } else if status == StorageStatus::Critical {
        StorageVerdict::StopCritical
    } else {
        StorageVerdict::Continue
    }
}

/// FILTER mode: an aurora counts once seen on `required` frames in a row.
#[derive(Debug, Clone)]
pub struct AuroraConfirmation {
    required: u32,
    hits: u32,
}

impl AuroraConfirmation {
    pub fn new(required: u32) -> Self {
        Self { required, hits: 0 }
    }

    /// Frames in a row with an aurora so far.
    pub fn hits(&self) -> u32 {
        self.hits
    }

    /// Record a frame; `true` when the aurora is confirmed.
    pub fn observe(&mut self, detected: bool) -> bool {
        if detected {
            self.hits += 1;
            self.hits >= self.required
        } else {
            self.hits = 0;
            false
        }
    }
}

/// Camera failures in a row before a recovery pause.
pub const MAX_CAMERA_FAILURES: u32 = 5;

/// Recovery pauses, one after the other until a photo succeeds: short at
/// first (a USB cable knocked by the wind costs 30 s of aurora, not 5 min).
const CAMERA_PAUSES_SECS: [u64; 4] = [30, 60, 120, 300];

#[derive(Debug, Clone, Default)]
pub struct CameraFailures {
    count: u32,
    total: u64,
    /// Pauses since the last photo.
    pauses: usize,
}

impl CameraFailures {
    pub fn success(&mut self) {
        self.count = 0;
        self.pauses = 0;
    }

    /// Record a failure; returns the number in a row.
    pub fn failure(&mut self) -> u32 {
        self.count += 1;
        self.total += 1;
        self.count
    }

    /// Failures since the start of the night.
    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn needs_pause(&self) -> bool {
        self.count >= MAX_CAMERA_FAILURES
    }

    /// Length of the pause to make now; the count starts again after it.
    pub fn start_pause(&mut self) -> Duration {
        let secs = CAMERA_PAUSES_SECS[self.pauses.min(CAMERA_PAUSES_SECS.len() - 1)];
        self.count = 0;
        self.pauses += 1;
        Duration::from_secs(secs)
    }
}

/// SAFE mode captures all night, FILTER mode watches first.
pub fn first_phase(is_safe_mode: bool) -> Phase {
    if is_safe_mode { Phase::Run } else { Phase::Watch }
}

/// *Aurores seulement*: back to watching once no aurora was seen for
/// `watch_again_minutes` (0 = never).
pub fn watches_again(config: &AppConfig, last_aurora_at: Option<ZonedDateTime>, now: ZonedDateTime) -> bool {
    let minutes = config.detection.watch_again_minutes as i64;
    config.detection.detection_capture_enabled
        && minutes > 0
        && last_aurora_at.is_some_and(|t| secs_between(&t, &now) >= minutes * 60)
}

/// Watching the sky (nothing saved): a JPEG is enough, no RAW readout nor
/// DNG writing for a frame that is thrown away.
pub fn captures_raw_now(phase: Phase, format: OutputFormat) -> bool {
    phase == Phase::Run && format.captures_raw()
}

/// Whether the DNG of this frame is kept. `JpgAuroraRaw`: only during an
/// aurora and [`AURORA_RAW_HOLD_SECS`] after the last detection.
pub fn keeps_raw(
    format: OutputFormat,
    last_aurora_at: Option<ZonedDateTime>,
    now: ZonedDateTime,
) -> bool {
    match format {
        OutputFormat::JpgAuroraRaw => last_aurora_at.is_some_and(|t| secs_between(&t, &now) <= AURORA_RAW_HOLD_SECS),
        f => f.captures_raw(),
    }
}

/// Seconds between the starts of two photos while nothing happens in the sky;
/// 0 during an aurora and [`AURORA_PACE_HOLD_SECS`] after the last detection.
pub fn calm_secs(capture: &crate::core::config::CaptureConfig, last_aurora_at: Option<ZonedDateTime>, now: ZonedDateTime) -> u32 {
    let busy = last_aurora_at.is_some_and(|t| secs_between(&t, &now) <= AURORA_PACE_HOLD_SECS);
    if busy { 0 } else { capture.calm_secs }
}

/// Pace of the camera: back to back while photographing without a pause; a
/// smaller JPEG when it is neither saved nor stacked.
fn night_pace(phase: Phase, interval_secs: u32, capture: &crate::core::config::CaptureConfig) -> Pace {
    Pace {
        back_to_back: phase == Phase::Run && interval_secs == 0,
        small_jpg: phase == Phase::Run && !capture.output_format.saves_jpg() && capture.denoise.stack_frames < 2,
        focal_um: capture.chosen_focal_um(),
    }
}

/// Pause after a RUN frame: the configured interval, or back to back
/// (`0`) with at least 1 s per frame, so that a camera answering instantly
/// (fault) never makes the loop spin on the CPU.
pub fn run_pause(interval_secs: u32, spent: Duration) -> Option<Duration> {
    if interval_secs > 0 {
        Some(Duration::from_secs(interval_secs as u64))
    } else if spent < Duration::from_secs(1) {
        Some(Duration::from_secs(1) - spent)
    } else {
        None
    }
}

/// What one line of event.jsonl is made of.
struct NightEventInput<'a> {
    timestamp: String,
    config: &'a AppConfig,
    mode: &'a str,
    phase: Phase,
    exposure: &'a ExposureSettings,
    detection: &'a DetectionResult,
    consecutive_hits: u32,
    frame_number: u64,
    capture_ms: u64,
    /// Metadata of the analysed frame (values reported by the camera).
    reported: &'a crate::core::models::FrameMetadata,
}

/// One line of event.jsonl. The frame number only exists in RUN (saved frames).
fn night_event(i: NightEventInput) -> SessionEvent {
    SessionEvent {
        timestamp: i.timestamp,
        phase: format!("{:?}", i.phase),
        capture_mode: i.mode.to_string(),
        exposure_us: i.exposure.shutter_us,
        iso: i.exposure.iso,
        format: format!("{:?}", i.config.capture.output_format),
        roi_excluded_percent: 100 - i.config.detection.roi_top_percent,
        aurora_score: i.detection.aurora_score,
        aurora_detected: i.detection.detected,
        aurora_color: i.detection.aurora_color.to_string(),
        consecutive_hits: i.consecutive_hits,
        moon_mask_active: i.detection.moon_masked,
        frame_number: (i.phase == Phase::Run).then_some(i.frame_number),
        capture_ms: Some(i.capture_ms),
        exposure_applied_us: i.reported.exposure_time_us,
        analogue_gain: i.reported.analogue_gain,
        digital_gain: i.reported.digital_gain,
        sensor_temp_c: i.reported.sensor_temp_c,
        retaken: i.reported.retaken,
        area_percent: Some(round2(i.detection.area_percent)),
        sky_background: Some(round2(i.detection.background)),
        gate_factor: (i.detection.gate_factor > 1.0).then_some(round2(i.detection.gate_factor)),
        detection_suspended: i.detection.suspended,
        ..Default::default()
    }
}

/// Result of [`Orchestrator::process_jpeg`].
struct ProcessedJpeg<'a> {
    /// Borrowed from the capture when saved untouched.
    jpeg: std::borrow::Cow<'a, [u8]>,
    /// Full-resolution pixels `(w, h, rgb)`, kept only for stacking.
    full: Option<(u32, u32, Vec<u8>)>,
    hot_pixels_fixed: usize,
}

/// JPEG quality of re-encoded images (after noise reduction).
const JPEG_QUALITY: u8 = 92;

/// Encode RGB pixels as JPEG.
pub fn encode_jpeg(rgb: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, JPEG_QUALITY)
        .encode(rgb, width, height, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(buf)
}

/// Crop image data to ROI (top N% of the image).
/// Returns a slice with only the ROI pixel data (RGB).
pub fn crop_roi(rgb_data: &[u8], width: u32, height: u32, roi_top_percent: u32) -> &[u8] {
    let roi_height = (height as f64 * roi_top_percent as f64 / 100.0) as u32;
    let roi_bytes = (width * roi_height * 3) as usize;
    if roi_bytes <= rgb_data.len() {
        &rgb_data[..roi_bytes]
    } else {
        rgb_data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_crop_roi_65_percent() {
        let w = 100u32;
        let h = 100u32;
        let data = vec![128u8; (w * h * 3) as usize];
        let cropped = crop_roi(&data, w, h, 65);
        assert_eq!(cropped.len(), (w * 65 * 3) as usize);
    }

    #[test]
    fn test_crop_roi_100_percent() {
        let w = 10u32;
        let h = 10u32;
        let data = vec![0u8; (w * h * 3) as usize];
        let cropped = crop_roi(&data, w, h, 100);
        assert_eq!(cropped.len(), data.len());
    }

    #[test]
    fn test_crop_roi_small_image() {
        let data = vec![1u8; 30]; // 10 pixels (too small for 100x100)
        let cropped = crop_roi(&data, 100, 100, 50);
        // Should return full data since crop would exceed bounds
        assert_eq!(cropped.len(), 30);
    }

    // ─── Steps of the night ───────────────────────────────

    use crate::core::time::{hm, local_earliest, local_tz};

    fn at(h: i8, m: i8) -> ZonedDateTime {
        local_earliest(jiff::civil::date(2026, 1, 15).at(h, m, 0, 0), &local_tz()).unwrap()
    }

    fn night_range() -> TimeRange {
        TimeRange { start: hm(21, 0), end: hm(6, 0) }
    }

    #[test]
    fn timer_window_stops_after_its_duration() {
        let mut w = NightWindow::new(Some(0.5), night_range(), at(12, 0));
        assert_eq!(w.check(at(12, 0)), WindowState::Capture);
        assert_eq!(w.check(at(12, 29)), WindowState::Capture);
        assert_eq!(w.check(at(12, 30)), WindowState::Stop);
    }

    #[test]
    fn timer_window_ignores_the_time_range() {
        // Noon is outside 21:00 → 06:00, the timer runs anyway
        let mut w = NightWindow::new(Some(1.0), night_range(), at(12, 0));
        assert_eq!(w.check(at(12, 10)), WindowState::Capture);
    }

    #[test]
    fn range_window_waits_then_captures_then_stops_on_leaving() {
        let mut w = NightWindow::new(None, night_range(), at(20, 0));
        assert_eq!(w.check(at(20, 50)), WindowState::Wait, "before the range, never entered");
        assert_eq!(w.check(at(21, 0)), WindowState::Capture);
        assert_eq!(w.check(at(23, 59)), WindowState::Capture);
        assert_eq!(w.check(local_earliest(jiff::civil::date(2026, 1, 16).at(5, 59, 0, 0), &local_tz()).unwrap()), WindowState::Capture, "overnight");
        assert_eq!(w.check(local_earliest(jiff::civil::date(2026, 1, 16).at(6, 1, 0, 0), &local_tz()).unwrap()), WindowState::Stop, "left after entering");
    }

    #[test]
    fn before_night_starts_inside_the_range() {
        assert_eq!(before_night(at(22, 0), &night_range(), true), BeforeNight::Start);
    }

    #[test]
    fn before_night_sleeps_only_when_the_pi_can_wake_and_the_night_is_far() {
        let far = at(14, 0); // 7 h before 21:00
        assert_eq!(
            before_night(far.clone(), &night_range(), true),
            BeforeNight::Sleep { wake: at(20, 50), hours: 7 }
        );
        assert_eq!(before_night(far, &night_range(), false), BeforeNight::Wait, "Pi 4 without wake alarm");
        let near = at(19, 30); // 1 h 30 before: not worth a power cycle
        assert_eq!(before_night(near, &night_range(), true), BeforeNight::Wait);
    }

    #[test]
    fn wake_up_is_ten_minutes_before_the_next_night() {
        assert_eq!(wake_before(at(7, 0), hm(21, 0)), at(20, 50));
        // After tonight's start: tomorrow's
        assert_eq!(
            wake_before(at(22, 0), hm(21, 0)),
            local_earliest(jiff::civil::date(2026, 1, 16).at(20, 50, 0, 0), &local_tz()).unwrap()
        );
    }

    #[test]
    fn announced_space_leaves_the_reserve_out() {
        let gb = 1_000_000_000;
        assert_eq!(usable_bytes(100 * gb, 30 * gb, 5.0), 25 * gb);
        assert_eq!(usable_bytes(100 * gb, 4 * gb, 5.0), 0, "the night would stop at once");
        assert_eq!(usable_bytes(300_000_000, 60_000_000, 0.0), 10_000_000);
    }

    #[test]
    fn room_is_kept_for_the_auroras_of_the_next_hours() {
        let mut c = AppConfig::default().capture;
        c.regular_secs = Some(12);
        let gb = |h| (aurora_reserve_bytes(&c, 14_000_000, h) as f64 / 1e9 * 10.0).round() / 10.0;
        assert_eq!((gb(9.0), gb(1.0), gb(0.0)), (12.6, 4.2, 0.0));
        c.regular_secs = None;
        assert_eq!(jpeg_reserve_bytes(&c, 4_000_000, 9.0), 4_800_000_000, "2 h, one photo every 6 s");
        assert_eq!(jpeg_reserve_bytes(&c, 4_000_000, 0.5), 1_200_000_000);
        let timer = NightWindow::new(Some(8.0), night_range(), at(21, 0));
        assert_eq!(timer.hours_left(at(23, 30)), 5.5);
        let range = NightWindow::new(None, night_range(), at(21, 0));
        let end = night_range().end.hour() as f64 + night_range().end.minute() as f64 / 60.0;
        assert_eq!(range.hours_left(at(23, 0)), end + 1.0);
        assert_eq!(range.hours_left(at(1, 0)), end - 1.0);
    }

    #[test]
    fn storage_stops_before_the_disk_is_full() {
        assert_eq!(storage_verdict(MIN_FREE_BYTES - 1, StorageStatus::Ok), StorageVerdict::StopNearlyFull);
        assert_eq!(storage_verdict(MIN_FREE_BYTES, StorageStatus::Critical), StorageVerdict::StopCritical);
        assert_eq!(storage_verdict(MIN_FREE_BYTES, StorageStatus::Warning), StorageVerdict::Continue);
        assert_eq!(storage_verdict(u64::MAX, StorageStatus::Ok), StorageVerdict::Continue);
    }

    #[test]
    fn aurora_needs_consecutive_frames() {
        let mut c = AuroraConfirmation::new(3);
        assert!(!c.observe(true));
        assert!(!c.observe(true));
        assert!(!c.observe(false), "a gap starts again");
        assert_eq!(c.hits(), 0);
        assert!(!c.observe(true));
        assert!(!c.observe(true));
        assert!(c.observe(true));
        assert_eq!(c.hits(), 3);
    }

    #[test]
    fn camera_pause_after_five_failures_in_a_row() {
        let mut f = CameraFailures::default();
        for n in 1..MAX_CAMERA_FAILURES {
            assert_eq!(f.failure(), n);
            assert!(!f.needs_pause());
        }
        f.success();
        assert_eq!(f.failure(), 1, "a success resets the count");
        for _ in 1..MAX_CAMERA_FAILURES {
            f.failure();
        }
        assert!(f.needs_pause());
        let pauses: Vec<u64> = (0..5).map(|_| f.start_pause().as_secs()).collect();
        assert_eq!(pauses, [30, 60, 120, 300, 300]);
        assert!(!f.needs_pause());
        f.success();
        assert_eq!(f.start_pause().as_secs(), 30, "a photo makes the next pause short again");
    }

    #[test]
    fn safe_mode_captures_at_once_filter_mode_watches() {
        assert_eq!(first_phase(true), Phase::Run);
        assert_eq!(first_phase(false), Phase::Watch);
    }

    #[test]
    fn raw_is_only_read_out_when_saved() {
        assert!(!captures_raw_now(Phase::Watch, OutputFormat::RawDng), "watching: JPEG only");
        assert!(captures_raw_now(Phase::Run, OutputFormat::RawAndJpg));
        assert!(!captures_raw_now(Phase::Run, OutputFormat::Jpg));
    }

    #[test]
    fn aurora_raw_is_kept_during_the_aurora_and_ten_minutes_after() {
        let now = at(23, 0);
        let held = plus_secs(&now, -AURORA_RAW_HOLD_SECS);
        let too_old = plus_secs(&now, -AURORA_RAW_HOLD_SECS - 1);
        assert!(!keeps_raw(OutputFormat::JpgAuroraRaw, None, now.clone()), "no aurora yet");
        assert!(keeps_raw(OutputFormat::JpgAuroraRaw, Some(now.clone()), now.clone()));
        assert!(keeps_raw(OutputFormat::JpgAuroraRaw, Some(held), now.clone()));
        assert!(!keeps_raw(OutputFormat::JpgAuroraRaw, Some(too_old), now.clone()));
        assert!(keeps_raw(OutputFormat::RawDng, None, now.clone()));
        assert!(!keeps_raw(OutputFormat::Jpg, Some(now.clone()), now));
    }

    #[test]
    fn run_pause_follows_the_interval_or_one_second_back_to_back() {
        assert_eq!(run_pause(10, Duration::from_secs(3)), Some(Duration::from_secs(10)));
        assert_eq!(run_pause(0, Duration::from_millis(300)), Some(Duration::from_millis(700)), "camera answering instantly");
        assert_eq!(run_pause(0, Duration::from_secs(8)), None, "long exposure: next photo at once");
    }

    #[test]
    fn pace_of_the_camera() {
        let mut c = AppConfig::default().capture;
        c.output_format = OutputFormat::RawDng;
        c.denoise.stack_frames = 0;
        assert_eq!(night_pace(Phase::Run, 0, &c), Pace { back_to_back: true, small_jpg: true, focal_um: None });
        assert_eq!(night_pace(Phase::Run, 10, &c), Pace { back_to_back: false, small_jpg: true, focal_um: None });
        assert_eq!(night_pace(Phase::Watch, 0, &c), Pace::default());
        c.focal_length_mm = 7.5;
        assert_eq!(night_pace(Phase::Run, 0, &c).focal_um, Some(7_500), "a lens really chosen is written in the RAW");
        c.denoise.stack_frames = 4;
        assert!(!night_pace(Phase::Run, 0, &c).small_jpg, "stacks are made of full photos");
        c.denoise.stack_frames = 0;
        c.output_format = OutputFormat::RawAndJpg;
        assert!(!night_pace(Phase::Run, 0, &c).small_jpg);
    }

    #[test]
    fn frame_number_is_logged_for_saved_frames_only() {
        let config = AppConfig::default();
        let exposure = ExposureSettings::new(800, 2_000_000);
        let detection = DetectionResult::negative();
        let requested = crate::core::models::FrameMetadata::requested(&exposure);
        let event = |phase, reported| night_event(NightEventInput {
            timestamp: "2026-01-15T23:00:00".into(),
            config: &config,
            mode: "FILTER",
            phase,
            exposure: &exposure,
            detection: &detection,
            consecutive_hits: 2,
            frame_number: 42,
            capture_ms: 1500,
            reported,
        });
        let run = event(Phase::Run, &requested);
        assert_eq!(run.frame_number, Some(42));
        assert_eq!((run.iso, run.exposure_us, run.consecutive_hits, run.capture_ms), (800, 2_000_000, 2, Some(1500)));
        assert_eq!(run.roi_excluded_percent, 100 - config.detection.roi_top_percent);
        assert_eq!(event(Phase::Watch, &requested).frame_number, None);
        // No camera metadata (PC): the fields are not written at all
        let line = serde_json::to_string(&run).unwrap();
        assert!(!line.contains("sensor_temp_c") && !line.contains("analogue_gain"), "{}", line);
        // Camera metadata: written as reported
        let reported = requested.clone().with_reported(crate::core::rpicam_metadata::RpicamMetadata {
            exposure_time_us: Some(1_999_980),
            analogue_gain: Some(8.0),
            digital_gain: Some(1.0),
            sensor_temp_c: Some(31.0),
            retaken: None,
        });
        let run = event(Phase::Run, &reported);
        assert_eq!(run.exposure_applied_us, Some(1_999_980));
        assert_eq!((run.analogue_gain, run.digital_gain, run.sensor_temp_c), (Some(8.0), Some(1.0), Some(31.0)));
    }

    #[tokio::test]
    async fn exposure_lock_freezes_the_exposure_in_run_only() {
        use crate::adapters::pc::{CameraMock, SkyPattern};
        let mut config = AppConfig::default();
        config.exposure.lock_in_run = true;
        let frame = CameraMock::with_pattern(SkyPattern::Dark)
            .capture_jpg(&ExposureSettings::new(800, 2_000_000), Path::new("/tmp"))
            .await
            .unwrap();
        let night = |c: &AppConfig| NightLoop {
            sm: StateMachine::new(c.detection.consecutive_required),
            exposure: ExposureController::from_config(&c.exposure),
            detector: AuroraDetector::from_config(&c.detection),
            confirmation: AuroraConfirmation::new(c.detection.consecutive_required),
            stacker: None,
            iterations: 0,
            frame_number: 0,
            stats: NightStats::new(),
            last_aurora_at: None,
            failures: CameraFailures::default(),
            window: NightWindow::new(Some(1.0), night_range(), at(21, 0)),
            beat: Beat::default(),
            wait_iters: 0,
            gate_reason: None,
            pretrigger: PretriggerBuffer::new(3),
            last_watch_thumb: None,
            program: ProgramState::default(),
            key: KeyWatch::default(),
            report: NightReport::default(),
            report_saved_at: tokio::time::Instant::now(),
            started_at: tokio::time::Instant::now(),
            marker_saved_at: tokio::time::Instant::now(),
            photo_at: tokio::time::Instant::now(),
            photographed: false,
            dng_bytes: 0,
            raw_for_auroras: false,
            jpeg_bytes: 0,
            jpeg_only: false,
            daylight: false,
            foreground: Default::default(),
            heat: HeatWatch::default(),
        };

        // Not settled yet (calibration did not converge): the lock waits
        let mut unsettled = night(&config);
        let before = unsettled.exposure.current();
        unsettled.analyze(&frame, &config, Phase::Run, false);
        assert_ne!(unsettled.exposure.current(), before, "RUN, lock but exposure not settled: still adjusting");

        // Settled (calibration converged on a sky at the target): frozen
        let mut locked = night(&config);
        let mut on_target = [0u32; 256];
        on_target[config.exposure.target_brightness as usize] = 1000;
        assert!(locked.exposure.calibration_step(&on_target));
        let before = locked.exposure.current();
        locked.analyze(&frame, &config, Phase::Run, false);
        assert_eq!(locked.exposure.current(), before, "RUN with the lock: frozen");
        // Twilight ramp (Sun above -15°): the lock waits, even settled
        locked.analyze(&frame, &config, Phase::Run, true);
        assert_ne!(locked.exposure.current(), before, "RUN, lock, Sun still high: adjusting");

        let mut watching = night(&config);
        let mut reference = ExposureController::from_config(&config.exposure);
        let hist = compute_histogram(crop_roi(&frame.data, frame.width, frame.height, config.detection.roi_top_percent));
        let expected = reference.update(&hist, Phase::Watch);
        assert_ne!(expected, before, "the test frame must move the exposure");
        watching.analyze(&frame, &config, Phase::Watch, false);
        assert_eq!(watching.exposure.current(), expected, "WATCH: metered on the sky ROI");
    }

    #[test]
    fn seconds_are_written_with_a_decimal_comma() {
        assert_eq!(secs_fr(8_000_000), "8");
        assert_eq!(secs_fr(6_300_000), "6,3");
        assert_eq!(secs_fr(14_750_000), "14,8");
    }

    #[test]
    fn exposure_program_of_the_night_follows_the_settings() {
        let mut config = AppConfig::default();
        assert_eq!(exposure_controller(&config).long_ceiling_us(), 30_000_000, "2.7 mm f/2.5: NPF 49.6 s, maximum 30 s");
        config.capture.focal_length_mm = 6.0;
        config.capture.aperture = Some(1.2);
        assert_eq!(exposure_controller(&config).long_ceiling_us(), 14_750_000, "6 mm f/1.2: NPF 14.75 s");
        config.exposure.lock_in_run = true;
        assert_eq!(exposure_controller(&config).long_ceiling_us(), 30_000_000, "lock: no priority, no cap");
        assert!(!exposure_controller(&config).with_aurora_priority(None).priority_active());
        config.exposure.lock_in_run = false;
        config.exposure.aurora_priority = false;
        assert_eq!(exposure_controller(&config).long_ceiling_us(), 30_000_000, "priority off: as before 1.20.0");
    }
}
