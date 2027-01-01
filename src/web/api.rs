use std::path::Path as FsPath;
use std::time::Duration;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};

use crate::core::dark_reminder::DarkReminder;
use crate::core::config::{AppConfig, Preset, DEFAULT_WIFI_PASSWORD, PASSWORD_MASK};
use crate::core::models::Phase;
use crate::core::night_report::{NightPace, NightReport, ReportView};
use crate::core::validate;
use crate::web::AppState;

pub(crate) type ApiError = (StatusCode, String);

pub(crate) fn err(status: StatusCode, msg: impl Into<String>) -> ApiError {
    (status, msg.into())
}

/// Phases during which the night capture is running (camera busy,
/// clock and binary must not be touched).
pub(crate) fn capture_in_progress(phase: Phase) -> bool {
    matches!(phase, Phase::Disconnect | Phase::Calibration | Phase::Watch | Phase::Run)
}

pub(crate) fn require_system_actions(state: &AppState) -> Result<(), ApiError> {
    if state.system_actions {
        Ok(())
    } else {
        Err(err(
            StatusCode::NOT_IMPLEMENTED,
            "Action système indisponible sur cette plateforme (mode PC)",
        ))
    }
}

// ─── Status ────────────────────────────────────────────────

#[derive(Serialize)]
pub struct StatusResponse {
    pub phase: String,
    pub time: String,
    pub date: String,
    /// Device clock (Unix milliseconds), used by the UI to detect drift.
    pub epoch_ms: i64,
    pub storage: Option<StorageResponse>,
    pub warnings: Vec<String>,
    /// A USB drive is mounted on the capture directory and writable.
    pub usb_mounted: bool,
    /// The capture directory is writable (possibly on the SD card).
    pub usb_writable: bool,
    pub default_password: bool,
    pub time_synced: bool,
    /// Seconds before an interrupted night resumes on its own.
    pub resume_in_secs: Option<u64>,
    /// Sun/Moon gate of the detection in force (night in progress).
    pub detection_gate: Option<String>,
    /// Aurora priority or twilight ramp in force (night in progress).
    pub exposure_program: Option<String>,
    /// First photo of the night, see [`crate::web::Departure`].
    pub departure: crate::web::Departure,
}

pub async fn get_status(State(state): State<AppState>) -> Json<StatusResponse> {
    let phase = state.current_phase().await;
    let config = state.config.read().await.clone();
    let now = crate::core::time::now_local();

    let mount_point = FsPath::new(&config.storage.mount_point);
    let health = crate::sys::storage_health(mount_point);
    // On the Pi a real USB mount is required; on a dev PC any writable
    // folder is fine.
    let usb_mounted = health.writable && (health.is_mountpoint || !cfg!(feature = "rpi"));

    let mut warnings = Vec::new();
    if !usb_mounted {
        warnings.push(if health.writable {
            "Clé USB non détectée : les images seraient enregistrées sur la carte SD".to_string()
        } else {
            "Clé USB absente ou en lecture seule : aucune image ne pourra être enregistrée".to_string()
        });
    }
    if now.year() < 2024 {
        warnings.push("Horloge non réglée : ouvrez l'interface depuis le téléphone pour la synchroniser".into());
    }
    if config.network.password == DEFAULT_WIFI_PASSWORD {
        warnings.push("Mot de passe Wi-Fi par défaut : changez-le dans Réglages avancés".into());
    }
    if config.exposure.iso_max > 1600 {
        warnings.push("ISO élevé : risque de bruit capteur".into());
    }
    if crate::core::lens::stars_trail(config.capture.focal_length_mm, config.capture.aperture, config.longest_shutter_us()) {
        let n = config.capture.aperture.unwrap_or(crate::core::lens::DEFAULT_APERTURE);
        let max = crate::core::lens::npf_max_exposure_s(config.capture.focal_length_mm, n, crate::camera::pixel_um());
        warnings.push(format!("Pose maximale au-delà de la règle NPF ({:.0} s pour cet objectif) : risque d'étoiles filées", max));
    }

    Json(StatusResponse {
        phase: phase.to_string(),
        time: now.strftime("%H:%M:%S").to_string(),
        date: now.strftime("%d/%m/%Y").to_string(),
        epoch_ms: now.timestamp().as_millisecond(),
        storage: storage_response(mount_point),
        warnings,
        usb_mounted,
        usb_writable: health.writable,
        default_password: config.network.password == DEFAULT_WIFI_PASSWORD,
        time_synced: state.time_synced.load(std::sync::atomic::Ordering::Relaxed),
        resume_in_secs: resume_in_secs(&state).await,
        detection_gate: state.detection_gate.read().await.clone(),
        exposure_program: state.exposure_program.read().await.clone(),
        departure: state.departure.read().await.clone(),
    })
}

/// Home screen check of the place and of the coming night (Sun, Moon).
pub fn sky_check(config: &AppConfig, now: &crate::core::time::ZonedDateTime) -> Check {
    let Some(loc) = &config.location else {
        let mut c = check("sky", "warn", "Lieu non choisi",
            "Choisissez le lieu dans Réglages : la détection tiendra compte du crépuscule et de la Lune, \
             et la nuit peut aller du crépuscule à l'aube.");
        c.action = Some("choose_place");
        return c;
    };
    let s = crate::core::sky::night_summary(now, loc.place());
    let dark = match &s.dark {
        Some((d, e)) => format!("ciel noir (Soleil sous {}°) de {} à {}", crate::core::sky::TWILIGHT_GATE_DEG,
            d.strftime("%H:%M"), e.strftime("%H:%M")),
        None => format!("le Soleil ne descend pas sous {}° : détection aux seuils relevés toute la nuit", crate::core::sky::TWILIGHT_GATE_DEG),
    };
    let moon = if s.moon_up_hours < 0.2 {
        "Lune sous l'horizon".to_string()
    } else {
        format!("Lune levée environ {} sur cette période, éclairée à {:.0} %", fmt_hours(s.moon_up_hours), s.moon_illumination * 100.0)
    };
    let place = if loc.name.is_empty() { format!("{:.2}, {:.2}", loc.latitude, loc.longitude) } else { loc.name.clone() };
    let mut detail = format!("{}. Lieu : {}.", moon, place);
    if config.time_range.auto_twilight && config.time_range.duration_hours.is_none() {
        let start = if config.time_range.nautical_start { crate::core::sky::NAUTICAL_START_DEG } else { crate::core::sky::TWILIGHT_GATE_DEG };
        let end = crate::core::sky::night_between(now, loc.place(), start)
            .and_then(|(dusk, _)| crate::core::night::morning_end(now, &dusk, config));
        match end {
            Some(m) => detail.push_str(&format!(" Lancée maintenant, la nuit s'arrêtera à {}, 30 min {} le lever du soleil.",
                m.end.strftime("%H:%M"), if m.after_sunrise { "après" } else { "avant" })),
            None => detail.push_str(" La nuit suivra cette plage (du crépuscule à l'aube)."),
        }
    }
    let title = format!("Ce soir : {}", dark);
    check("sky", "ok", title, detail)
}

/// USB keys plugged into the Pi, and the state of the capture drive.
pub async fn get_usb_devices(State(state): State<AppState>) -> Json<serde_json::Value> {
    let mount = state.config.read().await.storage.mount_point.clone();
    let health = crate::sys::storage_health(FsPath::new(&mount));
    Json(serde_json::json!({
        "devices": crate::sys::usb_disks(),
        "mounted": health.is_mountpoint,
        "writable": health.writable,
    }))
}

#[derive(Deserialize)]
pub struct FormatRequest {
    pub device: String,
    /// Must be "EFFACER": the whole key is erased.
    pub confirm: String,
}

/// Prepare a USB key: erase it, one exFAT partition "AURION", mount it.
pub async fn format_usb(State(state): State<AppState>, Json(req): Json<FormatRequest>) -> Result<String, ApiError> {
    if req.confirm != "EFFACER" {
        return Err(err(StatusCode::BAD_REQUEST, "Confirmation manquante"));
    }
    let valid = req.device.len() == 3 && req.device.starts_with("sd") && req.device.as_bytes()[2].is_ascii_lowercase();
    if !valid {
        return Err(err(StatusCode::BAD_REQUEST, "Périphérique invalide"));
    }
    if state.current_phase().await != Phase::Arm {
        return Err(err(StatusCode::CONFLICT, "Impossible pendant une nuit"));
    }
    require_system_actions(&state)?;
    state.add_log(format!("Préparation de la clé {} (effacement, exFAT)…", req.device)).await;
    crate::sys::helper(&["usb-format", &req.device], None, Duration::from_secs(300))
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Préparation impossible : {}", e)))?;
    // The mount is asynchronous (systemd-mount --no-block): wait for it
    let mount = state.config.read().await.storage.mount_point.clone();
    for _ in 0..30 {
        if crate::sys::storage_health(FsPath::new(&mount)).writable {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    // The settings are copied on the new key right away
    let _ = state.config.read().await.save_usb_backup();
    state.add_log("Clé prête".into()).await;
    Ok("Clé prête".into())
}

async fn resume_in_secs(state: &AppState) -> Option<u64> {
    state.resume_at.read().await.map(|at| at.saturating_duration_since(tokio::time::Instant::now()).as_secs())
}

/// Cancel the automatic resume of an interrupted night (back to normal ARM).
pub async fn cancel_resume(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    if state.resume_at.write().await.take().is_none() {
        return Err(err(StatusCode::CONFLICT, "Aucune reprise de nuit en attente"));
    }
    state.add_log("Reprise de la nuit interrompue annulée depuis le téléphone".into()).await;
    Ok(StatusCode::OK)
}

// ─── Pre-flight checks (home screen) ──────────────────────

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Check {
    pub id: &'static str,
    /// "ok", "warn" or "error" (error = the night cannot start)
    pub level: &'static str,
    pub title: String,
    pub detail: String,
    /// Button offered with the check ("format_usb": prepare the key).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<&'static str>,
}

#[derive(Serialize)]
pub struct Preflight {
    /// No blocking error: the night can be started.
    pub ready: bool,
    pub phase: String,
    pub checks: Vec<Check>,
    /// Capture time the free space allows with the current settings.
    pub capacity_hours: Option<f64>,
    /// Same, with a strong aurora from start to end (short exposures, no
    /// pause): the least the key can hold.
    pub busy_hours: Option<f64>,
    /// Planned duration of the night.
    pub planned_hours: f64,
    /// Seconds before an interrupted night resumes on its own.
    pub resume_in_secs: Option<u64>,
    /// Expedition mode enabled.
    pub expedition: bool,
    /// Expedition: seconds before the night starts on its own.
    pub auto_start_in_secs: Option<u64>,
    /// Expedition: why the night cannot start on its own yet.
    pub auto_start_blocked: Option<String>,
    /// Nights of capture the free space allows (planned duration).
    pub nights_capacity: Option<f64>,
    /// The board can switch itself on for the next night (Raspberry Pi 5).
    pub wake_capable: bool,
    /// Sun/Moon gate of the detection in force (night in progress).
    pub detection_gate: Option<String>,
    /// Aurora priority or twilight ramp in force (night in progress).
    pub exposure_program: Option<String>,
    /// Powers off after this many minutes without use (`None`: never).
    pub idle_off_minutes: Option<u32>,
}

fn check(id: &'static str, level: &'static str, title: impl Into<String>, detail: impl Into<String>) -> Check {
    Check { id, level, title: title.into(), detail: detail.into(), action: None }
}

/// "4 h 48", "9 h": same wording as the web page.
pub fn fmt_hours(hours: f64) -> String {
    let total = (hours.max(0.0) * 60.0).round() as u64;
    match total % 60 {
        0 => format!("{} h", total / 60),
        m => format!("{} h {:02}", total / 60, m),
    }
}

/// Planned night duration in hours (timer, or time range crossing midnight).
pub fn planned_hours(config: &AppConfig) -> f64 {
    if let Some(h) = config.time_range.duration_hours {
        return h;
    }
    let start = config.time_range.start;
    let end = config.time_range.end;
    let secs = end.duration_since(start).as_secs();
    let secs = if secs <= 0 { secs + 24 * 3600 } else { secs };
    secs as f64 / 3600.0
}

/// Estimated size of one capture, from the images already on the key
/// (average per type), or typical values for the IMX477 otherwise.
pub fn bytes_per_capture(config: &AppConfig, images: &[(String, u64)]) -> u64 {
    let avg = |ext: &str, fallback: u64| {
        let v: Vec<u64> = images
            .iter()
            // Files under 200 kB are not real captures (empty or truncated
            // file after a power cut): they would make the estimate absurd.
            .filter(|(n, size)| validate::extension_lower(n).as_deref() == Some(ext) && !n.contains("_STACK") && *size >= 200_000)
            .map(|(_, s)| *s)
            .collect();
        if v.is_empty() { fallback } else { v.iter().sum::<u64>() / v.len() as u64 }
    };
    // Typical: JPEG ~4 MB, night DNG 12 to 15 MB (field measurement);
    // replaced by the real sizes after the first night.
    let jpg = avg("jpg", 4_000_000);
    let dng = avg("dng", crate::camera::typical_dng_bytes());
    use crate::core::models::OutputFormat::*;
    let thumb = 20_000;
    match config.capture.output_format {
        Jpg => jpg + thumb,
        RawDng => dng,
        RawAndJpg => jpg + dng + thumb,
        // RAW only during auroras: the JPEG stream is what fills the key
        // night after night (the RAW of the auroras are added on top).
        JpgAuroraRaw => jpg + thumb,
    }
}

/// Seconds `rpicam-still` needs beyond the exposure (camera start, files):
/// assumption until the first night gives the real throughput.
const CAPTURE_OVERHEAD_SECS: f64 = 2.0;

/// Hours of capture the free space allows without any measured night
/// (SAFE mode: one frame every pause + time of one night photo).
/// `capture_secs`: time of one photo at the night settings measured by the
/// built-in check (`selftest`), exposure included; without it, longest
/// exposure + [`CAPTURE_OVERHEAD_SECS`].
pub fn capacity_hours(config: &AppConfig, free_bytes: u64, bytes_per_frame: u64, capture_secs: Option<f64>) -> f64 {
    let photo = capture_secs.unwrap_or(config.longest_shutter_us() as f64 / 1e6 + CAPTURE_OVERHEAD_SECS);
    let period = config.capture.calm_period_secs(photo);
    let frames = free_bytes as f64 / bytes_per_frame.max(1) as f64;
    round1(frames * period / 3600.0)
}

pub async fn camera_detected(state: &AppState) -> bool {
    if !cfg!(feature = "rpi") {
        return state.camera_check.read().await.is_none_or(|(_, ok)| ok); // simulated camera on PC
    }
    if let Some((at, ok)) = *state.camera_check.read().await {
        if at.elapsed() < Duration::from_secs(30) || capture_in_progress(state.current_phase().await) {
            return ok;
        }
    }
    if crate::camera::is_zwo() {
        let found = crate::camera::detect_zwo().await;
        if let Err(e) = &found {
            tracing::warn!("Caméra USB ZWO : {}", crate::core::camera_info::explain(e));
        }
        let ok = found.is_ok();
        *state.camera_models.write().await = found.map(|z| vec![z.name]).unwrap_or_default();
        *state.camera_check.write().await = Some((std::time::Instant::now(), ok));
        return ok;
    }
    let out = crate::sys::run("rpicam-hello", &["--list-cameras"], Duration::from_secs(15)).await;
    let ok = out.as_ref().map(|o| o.contains("Available cameras") && !o.contains("No cameras")).unwrap_or(false);
    let models = out.map(|o| crate::core::camera_info::parse_camera_models(&o)).unwrap_or_default();
    crate::camera::set_ribbon(&models);
    *state.camera_models.write().await = models;
    *state.camera_check.write().await = Some((std::time::Instant::now(), ok));
    ok
}

/// Time of one photo at the night settings, measured by the last built-in
/// check, when it still matches the current settings.
pub fn measured_capture_secs(state: &AppState, config: &AppConfig) -> Option<f64> {
    let test = crate::web::selftest::load(&state.paths.selftest).test?;
    let m = test.night_capture?;
    (m.shutter_us == config.longest_shutter_us() && m.raw == crate::web::selftest::night_frames_raw(config.capture.output_format))
        .then_some(m.capture_ms as f64 / 1000.0)
}

/// Check of the camera for the home screen: detected, and which sensor.
pub fn camera_check_for(detected: bool, models: &[String]) -> Check {
    if !detected {
        return check("camera", "error", "Caméra non détectée",
            "Éteignez. Caméra ZWO : rebranchez son câble sur un port bleu (USB 3). Caméra à nappe : vérifiez la nappe \
             (sens et loquet) des deux côtés. Puis rallumez.");
    }
    match models.first() {
        Some(m) if crate::camera::known_sensor(m).is_none() => check("camera", "warn", format!("Caméra {} au lieu de la HQ Camera", m),
            "Aurion est réglé pour la HQ Camera (capteur IMX477) : gain maximal, taille des RAW, règle NPF et \
             autonomie annoncée peuvent être faux avec cette caméra."),
        Some(m) if m.to_ascii_lowercase().contains("imx283") => check("camera", "ok", "Caméra IMX283 détectée",
            "Grand capteur, 20 millions de pixels. Un RAW pèse environ 40 Mo."),
        Some(m) => check("camera", "ok", "Caméra détectée", format!("Capteur {} (HQ Camera).", m)),
        None => check("camera", "ok", "Caméra détectée", ""),
    }
}

/// Same check for a ZWO USB camera (`None`: plugged in but not answering).
pub fn zwo_check(camera: Option<&crate::camera::ZwoCamera>) -> Check {
    use crate::core::camera_info::CameraFailure;
    let Some(z) = camera else {
        return check("camera", "error", "Caméra USB ne répond pas", CameraFailure::UsbLost.advice());
    };
    if !z.color {
        return check("camera", "error", format!("{} : caméra monochrome", z.name), CameraFailure::UsbMono.advice());
    }
    let title = format!("Caméra {} détectée", z.name);
    if !z.usb3 {
        return check("camera", "warn", title,
            "Elle est sur un port USB 2 : chaque photo met plus longtemps à arriver. Utilisez un port USB bleu (USB 3) \
             du Raspberry Pi, et le câble fourni avec la caméra.");
    }
    let colours = if crate::core::develop::colours_known(&z.name) { "" } else {
        " Couleurs du JPEG provisoires : jamais mesurées pour ce capteur. Le RAW garde tout."
    };
    check("camera", "ok", title, format!("Caméra USB, {} x {} pixels de {} µm.{}", z.sensor_width, z.sensor_height,
        z.pixel_um.to_string().replace('.', ","), colours))
}

/// Raspberry Pi the camera runs on: the accepted boards are those of
/// docs/HBOM.md. `None` when there is nothing to say (or not on a Pi).
pub fn board_check(model: &str, mem_total_kb: u64) -> Option<Check> {
    let model = model.trim_end_matches('\0').trim();
    if !model.starts_with("Raspberry Pi") {
        return None;
    }
    if !["Raspberry Pi 4 Model B", "Raspberry Pi 5 Model B"].iter().any(|m| model.starts_with(m)) {
        return Some(check("board", "warn", format!("{} : carte non prévue", model),
            "Aurion est fait pour les Raspberry Pi 4 Model B et Raspberry Pi 5. Faites un essai complet à la maison avant une vraie nuit."));
    }
    // A 2 GB board announces a little less, a 1 GB one less than 1 GB
    (mem_total_kb > 0 && mem_total_kb < 1_400_000).then(|| check("board", "warn", "Raspberry Pi avec 1 Go de mémoire",
        "Aurion est prévu pour 2 Go ou plus. Laissez l'empilement et le retrait des pixels chauds désactivés."))
}

fn mem_total_kb(meminfo: &str) -> u64 {
    meminfo.lines().find_map(|l| l.strip_prefix("MemTotal:")?.split_whitespace().next()?.parse().ok()).unwrap_or(0)
}

/// Raspberry Pi 5 on a 3 A supply: it gives 600 mA to its USB ports, and a ZWO
/// camera alone may take 570 (docs/HBOM.md). `usb_max` is
/// `chosen/power/usb_max_current_enable` of the device tree, absent elsewhere.
pub fn usb_power_check(zwo: bool, usb_max: Option<&[u8]>) -> Option<Check> {
    (zwo && usb_max.is_some_and(|b| !b.is_empty() && b.iter().all(|&x| x == 0))).then(|| {
        check("usb_power", "warn", "Courant USB limité pour la caméra",
            "Ce Raspberry Pi 5 n'est pas sur une alimentation 5 V / 5 A : ses ports USB ne donnent que 0,6 A, trop juste \
             pour la caméra et la clé. Utilisez l'alimentation officielle 27 W, ou un Raspberry Pi 4 sur batterie.")
    })
}

/// Camera in use, for the settings page (pixel size of the NPF rule).
pub async fn get_camera() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "name": crate::camera::instrument(), "pixel_um": crate::camera::pixel_um() }))
}

/// Everything the user must know before leaving the camera for the night,
/// in plain words, ordered by importance.
pub async fn get_preflight(State(state): State<AppState>) -> Json<Preflight> {
    let config = state.config.read().await.clone();
    let phase = state.current_phase().await;
    let mount = FsPath::new(&config.storage.mount_point).to_path_buf();
    let mut checks = Vec::new();

    // Camera
    let detected = camera_detected(&state).await;
    checks.push(match crate::camera::is_zwo() {
        true => zwo_check(crate::camera::zwo().filter(|_| detected).as_ref()),
        false => camera_check_for(detected, &state.camera_models.read().await),
    });

    // USB key and capacity
    let health = crate::sys::storage_health(&mount);
    let usb_ok = health.writable && (health.is_mountpoint || !cfg!(feature = "rpi"));
    let planned = crate::core::night::sun_night(&crate::core::time::now_local(), &config)
        .map(|(a, b)| crate::core::time::secs_between(&a, &b) as f64 / 3600.0)
        .unwrap_or_else(|| planned_hours(&config));
    let mut capacity = None;
    let mut busy: Option<f64> = None;
    if !usb_ok {
        let plugged = crate::sys::usb_disks();
        if let Some(disk) = plugged.first() {
            // A key is plugged but not usable: unformatted, or ext4 / NTFS...
            let mut c = check("usb", "error", "Clé USB à préparer",
                format!("La clé {} ({:.0} Go) n'est pas lisible par Aurion. « Préparer la clé » l'efface et la formate en exFAT.",
                    disk.model, disk.size_bytes as f64 / 1e9));
            c.action = Some("format_usb");
            checks.push(c);
        } else {
            checks.push(check("usb", "error", "Clé USB absente",
                "Branchez une clé USB (512 Go conseillés pour plusieurs nuits de RAW)."));
        }
    } else if let Some((total, free)) = crate::sys::disk_usage(&mount) {
        let usable = crate::core::orchestrator::usable_bytes(total, free, config.storage.critical_percent as f64);
        let m = mount.clone();
        let (images, rate) = tokio::task::spawn_blocking(move || crate::web::gallery::capacity_inputs(&m))
            .await
            .unwrap_or_default();
        // Measured throughput of the last night first (on this key, else the
        // one noted on the SD card: two keys used in turn), model otherwise
        let rate = rate.or_else(|| NightPace::load(&state.paths.night_pace, config.capture.output_format));
        let hours = match rate {
            Some(bytes_per_hour) if bytes_per_hour > 0.0 => round1(usable as f64 / bytes_per_hour),
            _ => capacity_hours(&config, usable, bytes_per_capture(&config, &images), measured_capture_secs(&state, &config)),
        };
        capacity = Some(hours);
        // 4 s exposures and the camera overhead
        let shortest = config.capture.period_secs(4.0 + CAPTURE_OVERHEAD_SECS);
        busy = Some(round1(usable as f64 / bytes_per_capture(&config, &images).max(1) as f64 * shortest / 3600.0).min(hours));
        let free_gb = free as f64 / 1e9;
        if usable == 0 {
            checks.push(check("usb", "error", "Clé USB pleine",
                "La nuit s'arrêterait aussitôt. Videz la clé (Photos) ou branchez-en une autre."));
        } else if hours < planned {
            checks.push(check("usb", "warn", format!("Place limitée : environ {} de capture", fmt_hours(hours)),
                format!("{:.0} Go libres pour une nuit prévue de {}. {}Mettez l'autre clé, ou supprimez une nuit déjà sauvegardée à deux endroits (Photos).", free_gb, fmt_hours(planned),
                    if matches!(config.capture.output_format, crate::core::models::OutputFormat::RawDng | crate::core::models::OutputFormat::RawAndJpg) {
                        "Vers la fin, seules les aurores seront gardées en RAW, le reste en JPEG. "
                    } else { "" })));
        } else {
            checks.push(check("usb", "ok", format!("Clé USB : {:.0} Go libres", free_gb),
                format!("Environ {} de capture possibles, {} si l'aurore dure toute la nuit.", fmt_hours(hours), fmt_hours(busy.unwrap_or(hours)))));
        }
    }

    // Clock
    let now = crate::core::time::now_local();
    let from_rtc = state.clock_from_rtc.load(std::sync::atomic::Ordering::Relaxed);
    if now.year() < 2024 {
        checks.push(check("clock", "error", "Heure non réglée",
            "Rechargez cette page depuis le téléphone : l'heure se règle automatiquement."));
    } else if from_rtc {
        checks.push(check("clock", "ok", format!("Heure : {}", now.strftime("%H:%M")), "Horloge matérielle : l'heure est juste même sans téléphone."));
    } else if state.clock_trusted() {
        checks.push(check("clock", "ok", format!("Heure : {}", now.strftime("%H:%M")), "Réglée par le téléphone."));
    } else if config.expedition.enabled {
        checks.push(check("clock", "warn", format!("Heure à confirmer : {}", now.strftime("%H:%M")),
            "Ce Raspberry Pi n'a pas d'horloge sauvegardée : l'heure se règle quand un téléphone ouvre cette page. \
             Pour des nuits sans téléphone, un Raspberry Pi 5 ou un module horloge (RTC DS3231) est nécessaire."));
    } else {
        checks.push(check("clock", "ok", format!("Heure : {}", now.strftime("%H:%M")), ""));
    }

    // Board
    checks.extend(board_check(
        &std::fs::read_to_string("/proc/device-tree/model").unwrap_or_default(),
        mem_total_kb(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default()),
    ));

    checks.extend(usb_power_check(
        crate::camera::is_zwo(),
        std::fs::read("/proc/device-tree/chosen/power/usb_max_current_enable").ok().as_deref(),
    ));

    // Power supply and temperature (Raspberry Pi only)
    if let Ok(out) = crate::sys::run("vcgencmd", &["get_throttled"], Duration::from_secs(3)).await {
        let flags = u32::from_str_radix(out.trim().trim_start_matches("throttled=0x"), 16).unwrap_or(0);
        if flags & 0x1 != 0 {
            checks.push(check("power", "error", "Alimentation trop faible",
                "Utilisez une batterie ou une alimentation 5 V / 3 A avec un câble court et épais."));
        } else if flags & 0x10000 != 0 {
            checks.push(check("power", "warn", "Baisse de tension détectée depuis le démarrage",
                "La batterie ou le câble sont limites : risque d'arrêt pendant la nuit."));
        } else {
            checks.push(check("power", "ok", "Alimentation correcte", ""));
        }
    }
    if let Some(t) = crate::sys::cpu_temperature() {
        if t > 75.0 {
            checks.push(check("temperature", "warn", format!("Processeur chaud ({:.0} °C)", t),
                "Placez le boîtier à l'ombre et à l'air : la chaleur augmente le bruit des photos."));
        }
    }

    checks.extend(heat_check(*state.sensor_temp.read().await, &config.heat));

    // Place, Sun and Moon of the coming night
    checks.push(sky_check(&config, &crate::core::time::now_local()));

    // Security
    if config.network.password == DEFAULT_WIFI_PASSWORD {
        checks.push(check("password", "warn", "Mot de passe Wi-Fi d'usine",
            "Choisissez votre propre mot de passe pour que personne d'autre ne puisse piloter la caméra."));
    }

    // Expedition: how many nights fit, and how the next nights start
    let wake_capable = crate::sys::rtc_info().wake_capable;
    let nights_capacity = capacity.filter(|_| planned > 0.0).map(|h| round1(h / planned));
    if config.expedition.enabled {
        let nights = nights_capacity.map(|n| format!("environ {:.0} nuit(s) de place sur la clé", n.floor())).unwrap_or_default();
        let how = if wake_capable {
            "Raspberry Pi 5 : il s'éteint le matin et se rallume seul chaque soir."
        } else {
            "Chaque soir : branchez la batterie, la nuit démarre seule 5 min après (heure juste requise)."
        };
        let raw_note = if matches!(config.capture.output_format, crate::core::models::OutputFormat::JpgAuroraRaw) {
            " Les RAW des aurores s'ajoutent à cette estimation."
        } else {
            ""
        };
        checks.push(check("expedition", "ok", format!("Départ automatique{}{}", if nights.is_empty() { "" } else { " : " }, nights),
            format!("{}{}", how, raw_note)));
    }

    let (auto_start_in_secs, auto_start_blocked) = match *state.auto_start.read().await {
        crate::web::AutoStart::At(at) => (Some(at.saturating_duration_since(tokio::time::Instant::now()).as_secs()), None),
        crate::web::AutoStart::Blocked(why) => (None, Some(why.to_string())),
        crate::web::AutoStart::Off => (None, None),
    };
    let ready = !checks.iter().any(|c| c.level == "error");
    Json(Preflight {
        ready,
        phase: phase.to_string(),
        checks,
        capacity_hours: capacity,
        busy_hours: busy,
        planned_hours: round1(planned),
        resume_in_secs: resume_in_secs(&state).await,
        expedition: config.expedition.enabled,
        auto_start_in_secs,
        auto_start_blocked,
        nights_capacity,
        wake_capable,
        idle_off_minutes: Some(config.power.idle_off_minutes).filter(|&m| m > 0 && state.system_actions && !config.expedition.enabled),
        detection_gate: state.detection_gate.read().await.clone(),
        exposure_program: state.exposure_program.read().await.clone(),
    })
}

// ─── Preview ───────────────────────────────────────────────

/// Width of the preview sent for display: the full 12 MP picture (several
/// MB on the 2.4 GHz Wi-Fi) is only sent for the magnifier.
pub const PREVIEW_DISPLAY_WIDTH: u32 = 1280;

/// The preview reduced to `max_width` pixels (`None` when it is already
/// that small or cannot be read: the original is used then).
pub fn reduce_preview(jpeg: &[u8], max_width: u32) -> Option<Vec<u8>> {
    let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).ok()?;
    if img.width() <= max_width {
        return None;
    }
    let small = img.thumbnail(max_width, u32::MAX).to_rgb8();
    crate::core::orchestrator::encode_jpeg(small.as_raw(), small.width(), small.height())
}

/// Last preview, reduced for display.
pub async fn get_preview(State(state): State<AppState>) -> impl IntoResponse {
    let small = state.latest_preview_small.read().await.clone();
    let data = match small {
        Some(d) => Some(d),
        None => state.latest_preview.read().await.clone(),
    };
    match data {
        Some(data) => (StatusCode::OK, [("content-type", "image/jpeg")], data).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

/// Last preview at full resolution (magnifier).
pub async fn get_preview_full(State(state): State<AppState>) -> impl IntoResponse {
    match state.latest_preview.read().await.clone() {
        Some(data) => (StatusCode::OK, [("content-type", "image/jpeg")], data).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

/// Remember what the sensor said, for the heat warning of the home page.
pub async fn note_sensor_temp(state: &AppState, sensor_c: Option<f64>) {
    if let Some(t) = sensor_c {
        *state.sensor_temp.write().await = Some((tokio::time::Instant::now(), t));
    }
}

/// Warn before the lens suffers: at home the closed enclosure warms up
/// quickly. An old reading says nothing any more.
pub fn heat_check(last: Option<(tokio::time::Instant, f64)>, limits: &crate::core::config::HeatConfig) -> Option<Check> {
    let (at, t) = last?;
    (at.elapsed() < Duration::from_secs(600) && t >= limits.warn_c).then(|| {
        check("heat", "warn", format!("La caméra chauffe ({:.0} °C)", t),
            format!("Ouvrez le couvercle ou sortez-la : l'objectif craint la chaleur du boîtier fermé. À {:.0} °C, la nuit s'arrête d'elle-même.", limits.stop_c))
    })
}

async fn rpicam_still(
    state: &AppState,
    output: &FsPath,
    settings: &crate::core::models::ExposureSettings,
    awb: &str,
) -> Result<Vec<u8>, String> {
    let shutter = settings.shutter_us.to_string();
    let gain = crate::core::exposure::rpicam_gain(settings.iso);
    let out = output.to_string_lossy().to_string();
    let meta = output.with_extension("json");
    let _ = std::fs::remove_file(&meta); // never the reading of an earlier photo
    let meta_arg = meta.to_string_lossy().to_string();
    let timeout = Duration::from_secs(settings.shutter_us.div_ceil(1_000_000) * 3 + 20);
    crate::camera::still(
        // Small EXIF thumbnail: the auto-exposure meters it, not the 12 MP image
        &["--nopreview", "-o", &out, "-t", "100", "--shutter", &shutter, "--gain", &gain, "--awb", awb,
          "--thumb", "320:240:90", "--metadata", &meta_arg, "--metadata-format", "json"],
        timeout,
    )
    .await?;
    let sensor_c = crate::core::rpicam_metadata::read(&meta).sensor_temp_c;
    let _ = std::fs::remove_file(&meta);
    note_sensor_temp(state, crate::core::heat::plausible(sensor_c, crate::sys::cpu_temperature())).await;
    tokio::fs::read(output).await.map_err(|e| format!("Lecture échouée: {}", e))
}

/// Capture a preview image with a quick auto-exposure (up to 4 shots):
/// start at the geometric middle of the user's range, meter the sky
/// (ROI only) and jump towards the target brightness.
pub async fn capture_preview(State(state): State<AppState>) -> Response {
    if capture_in_progress(state.current_phase().await) {
        return err(StatusCode::CONFLICT, "Capture nocturne en cours : preview indisponible").into_response();
    }
    let Ok(_camera) = state.camera_lock.try_lock() else {
        return err(StatusCode::CONFLICT, "Une preview est déjà en cours").into_response();
    };

    let config = state.config.read().await.clone();
    let tmp_path = state.paths.tmp_dir.join("aurion_preview.jpg");
    let orientation = config.capture.orientation;

    // Same starting point as the night calibration (middle of the range)
    let mut expo = crate::core::exposure::ExposureController::from_config(&config.night_exposure());
    expo.calibration_start();

    let mut last: Option<(Vec<u8>, crate::core::models::ExposureSettings)> = None;
    for i in 0..4 {
        let settings = expo.current();
        let data = match rpicam_still(&state, &tmp_path, &settings, &config.capture.awb).await {
            Ok(mut d) => {
                orientation.tag(&mut d);
                d
            }
            Err(e) => {
                tracing::warn!("Preview capture {}/4 failed: {}", i + 1, e);
                return err(StatusCode::INTERNAL_SERVER_ERROR, format!("Caméra indisponible : {}", crate::core::camera_info::explain(&e))).into_response();
            }
        };
        // Up to 4 shots: decode the EXIF thumbnail (or a reduced image), never
        // the full 12 MP picture, and off the async workers
        let roi_top = config.detection.roi_top_percent;
        let jpeg = data.clone();
        let hist = tokio::task::spawn_blocking(move || {
            crate::core::jpeg::decode_for_analysis(&jpeg, 640).map(|(rgb, w, h, _)| {
                let (rgb, w, h) = orientation.upright(rgb, w, h);
                crate::core::exposure::compute_histogram(crate::core::orchestrator::crop_roi(&rgb, w, h, roi_top))
            })
        })
        .await
        .ok()
        .flatten();
        last = Some((data, settings));
        let Some(hist) = hist else { break };
        let next = expo.jump(&hist);
        let change = (next.shutter_us as f64 * next.iso as f64) / (settings.shutter_us as f64 * settings.iso as f64);
        tracing::info!("Preview auto-expo {}/4: ISO {} / {}µs → ISO {} / {}µs", i + 1, settings.iso, settings.shutter_us, next.iso, next.shutter_us);
        if (0.85..=1.18).contains(&change) {
            break; // converged
        }
    }

    let Some((data, settings)) = last else {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "Aucune image capturée").into_response();
    };
    // Reduced copy for the phone, off the async workers
    let full = data.clone();
    let reduced = tokio::task::spawn_blocking(move || {
        let size = image::load_from_memory_with_format(&full, image::ImageFormat::Jpeg).ok().map(|i| (i.width(), i.height()));
        let small = reduce_preview(&full, PREVIEW_DISPLAY_WIDTH).map(|mut s| {
            orientation.tag(&mut s);
            s
        });
        (small, size)
    })
    .await
    .unwrap_or((None, None));
    let (small, full_size) = reduced;
    *state.latest_preview.write().await = Some(data.clone());
    *state.latest_preview_small.write().await = small.clone();
    *state.last_preview.write().await = Some(settings);
    state
        .add_log(format!("Preview: ISO {} / {} µs", settings.iso, settings.shutter_us))
        .await;

    let full_size = full_size.map(|(w, h)| format!("{}x{}", w, h)).unwrap_or_default();
    (
        StatusCode::OK,
        [
            ("content-type", "image/jpeg".to_string()),
            ("x-aurion-iso", settings.iso.to_string()),
            ("x-aurion-shutter-us", settings.shutter_us.to_string()),
            ("x-aurion-full-size", full_size),
        ],
        small.unwrap_or(data),
    )
        .into_response()
}

// ─── Focus aid ─────────────────────────────────────────────

/// Settings of a focus shot (all optional).
#[derive(Deserialize, Default)]
pub struct FocusRequest {
    /// Exposure in milliseconds (100 to 5000, default 2000).
    pub shutter_ms: Option<u64>,
    /// Analogue gain (1 to 22, default 16).
    pub gain: Option<f64>,
}

/// One shot of the focus mode: small crop of the centre of the sensor,
/// short exposure at high gain, and the median half-flux radius of its
/// stars (`core::focus`). The page calls it again and again while the
/// user turns the focus ring. Answer: the JPEG of the crop, the measure in
/// the `x-aurion-hfr` (pixels, empty without stars) and `x-aurion-stars`
/// headers.
pub async fn focus_shot(State(state): State<AppState>, body: Option<Json<FocusRequest>>) -> Response {
    use crate::core::focus;
    if capture_in_progress(state.current_phase().await) {
        return err(StatusCode::CONFLICT, "Capture nocturne en cours : mise au point indisponible").into_response();
    }
    let Ok(_camera) = state.camera_lock.try_lock() else {
        return err(StatusCode::CONFLICT, "La caméra est déjà utilisée (aperçu, darks ou vérification)").into_response();
    };
    let req = body.map(|Json(r)| r).unwrap_or_default();
    let shutter_us = req.shutter_ms.map(|ms| ms.clamp(100, 5000) * 1000).unwrap_or(focus::FOCUS_SHUTTER_US);
    let gain = req.gain.filter(|g| g.is_finite()).map(|g| g.clamp(1.0, 22.0)).unwrap_or(focus::FOCUS_GAIN);
    let awb = state.config.read().await.capture.awb.clone();

    let jpeg = if cfg!(feature = "rpi") {
        let tmp = state.paths.tmp_dir.join("aurion_focus.jpg");
        let _ = std::fs::remove_file(&tmp);
        let args = focus::rpicam_args(crate::camera::sensor(), &tmp.to_string_lossy(), &awb, shutter_us, gain);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let timeout = Duration::from_secs(shutter_us.div_ceil(1_000_000) * 3 + 20);
        if let Err(e) = crate::camera::still(&args, timeout).await {
            return err(StatusCode::INTERNAL_SERVER_ERROR, format!("Caméra indisponible : {}", crate::core::camera_info::explain(&e))).into_response();
        }
        match tokio::fs::read(&tmp).await {
            Ok(d) => d,
            Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, format!("Image de mise au point absente : {}", e)).into_response(),
        }
    } else {
        // Simulated camera on PC: the stars sharpen and blur in turn
        let n = crate::core::time::Timestamp::now().as_second().rem_euclid(8) as f64;
        let rgb = focus::synthetic_shot(2.5 + (n - 4.0).abs() * 1.5, 7);
        match crate::core::orchestrator::encode_jpeg(&rgb, focus::FOCUS_WIDTH, focus::FOCUS_HEIGHT) {
            Some(d) => d,
            None => return err(StatusCode::INTERNAL_SERVER_ERROR, "Image simulée impossible").into_response(),
        }
    };

    let data = jpeg.clone();
    let measure = tokio::task::spawn_blocking(move || {
        let img = image::load_from_memory_with_format(&data, image::ImageFormat::Jpeg).ok()?.to_rgb8();
        let (w, h) = img.dimensions();
        Some(focus::measure(img.as_raw(), w, h))
    })
    .await
    .ok()
    .flatten();
    let Some(m) = measure else {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "Image de mise au point illisible").into_response();
    };
    (
        StatusCode::OK,
        [
            ("content-type", "image/jpeg".to_string()),
            ("cache-control", "no-store".to_string()),
            ("x-aurion-hfr", m.hfr.map(|h| format!("{:.2}", h)).unwrap_or_default()),
            ("x-aurion-stars", m.stars.to_string()),
        ],
        jpeg,
    )
        .into_response()
}

// ─── Wi-Fi QR code ─────────────────────────────────────────

#[derive(Deserialize)]
pub struct WifiQrRequest {
    /// The password just typed on the page (the stored one is never sent
    /// back by the server).
    pub password: String,
    /// Network name; the configured one when absent.
    pub ssid: Option<String>,
}

/// QR code (SVG) to join the Aurion Wi-Fi with the given password.
pub async fn wifi_qr(State(state): State<AppState>, Json(req): Json<WifiQrRequest>) -> Result<Response, ApiError> {
    let ssid = match req.ssid {
        Some(s) => s,
        None => state.config.read().await.network.ssid.clone(),
    };
    validate::validate_ssid(&ssid).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    if req.password.is_empty() || req.password.chars().count() > 63 || req.password == PASSWORD_MASK {
        return Err(err(StatusCode::BAD_REQUEST, "Mot de passe Wi-Fi attendu (1 à 63 caractères)"));
    }
    let svg = crate::core::wifi_qr::svg(&ssid, &req.password).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok((
        StatusCode::OK,
        [("content-type", "image/svg+xml"), ("cache-control", "no-store")],
        svg,
    )
        .into_response())
}

// ─── Config ────────────────────────────────────────────────

/// Current configuration. The Wi-Fi password is never sent back.
pub async fn get_config(State(state): State<AppState>) -> Json<AppConfig> {
    Json(state.config.read().await.masked())
}

/// Photo settings as they were on the first day: exposure, thresholds, pace,
/// format. What describes the camera (lens, how it stands) and the rest
/// (Wi-Fi, place, night hours, battery) is kept.
pub async fn photo_defaults(State(state): State<AppState>) -> Result<Json<AppConfig>, ApiError> {
    let mut config = state.config.read().await.clone();
    let factory = AppConfig::default();
    let was = config.capture.clone();
    config.exposure = factory.exposure;
    config.detection = factory.detection;
    config.capture = crate::core::config::CaptureConfig {
        focal_length_mm: was.focal_length_mm,
        aperture: was.aperture,
        orientation: was.orientation,
        ..factory.capture
    };
    update_config(State(state), Json(config)).await
}

pub async fn update_config(
    State(state): State<AppState>,
    Json(mut update): Json<AppConfig>,
) -> Result<Json<AppConfig>, ApiError> {
    let mut config = state.config.write().await;

    // The UI sends back the masked placeholder when the password is unchanged.
    // Substitute it BEFORE validating (the mask itself is too short).
    if update.network.password == PASSWORD_MASK {
        update.network.password = config.network.password.clone();
    }
    if update.online_update.password == PASSWORD_MASK {
        update.online_update.password = config.online_update.password.clone();
    }
    update.validate_for_save().map_err(|e| err(StatusCode::BAD_REQUEST, e.to_string()))?;

    let network_changed = update.network.ssid != config.network.ssid
        || update.network.password != config.network.password
        || update.network.channel != config.network.channel;

    update
        .save(&state.paths.config_file)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Sauvegarde impossible: {}", e)))?;
    crate::core::config::mark_user_settings(&state.paths.config_file);
    let _ = update.save_usb_backup(); // settings kept on the key (new SD card)
    *config = update;
    let masked = config.masked();
    drop(config);

    state.add_log("Configuration mise à jour".into()).await;
    if network_changed {
        if state.system_actions && state.current_phase().await == Phase::Arm {
            // Apply now: the phone gets the answer, then the hotspot restarts
            // with the new name / password (the user reconnects).
            state.add_log("Réseau Wi-Fi modifié : redémarrage du hotspot dans 3 s".into()).await;
            let st = state.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(3)).await;
                let net = st.config.read().await.network.clone();
                let channel = net.channel.to_string();
                if let Err(e) = crate::sys::helper(&["ap-start", &net.ssid, &channel], Some(&net.password), Duration::from_secs(60)).await {
                    st.add_log(format!("Redémarrage du hotspot impossible: {}", e)).await;
                }
            });
        } else {
            state
                .add_log("Réseau Wi-Fi modifié : appliqué au prochain démarrage du hotspot".into())
                .await;
        }
    }
    Ok(Json(masked))
}

// ─── Presets ───────────────────────────────────────────────

#[derive(Serialize)]
pub struct PresetsResponse {
    pub presets: Vec<PresetInfo>,
}

#[derive(Serialize)]
pub struct PresetInfo {
    pub name: String,
    pub is_builtin: bool,
}

fn user_preset_path(state: &AppState, name: &str) -> std::path::PathBuf {
    state
        .paths
        .presets_dir
        .join(format!("{}.json", validate::preset_file_stem(name)))
}

fn load_user_preset(path: &FsPath) -> Option<Preset> {
    let content = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<Preset>(&content).ok()
}

pub async fn get_presets(State(state): State<AppState>) -> Json<PresetsResponse> {
    let mut presets: Vec<PresetInfo> = AppConfig::builtin_presets()
        .into_iter()
        .map(|p| PresetInfo { name: p.name, is_builtin: true })
        .collect();

    if let Ok(entries) = std::fs::read_dir(&state.paths.presets_dir) {
        let mut user: Vec<String> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().map(|e| e == "json").unwrap_or(false))
            .filter_map(|p| load_user_preset(&p))
            .map(|p| p.name)
            .filter(|n| validate::is_valid_preset_name(n))
            .collect();
        user.sort();
        for name in user {
            if !presets.iter().any(|p| p.name == name) {
                presets.push(PresetInfo { name, is_builtin: false });
            }
        }
    }

    Json(PresetsResponse { presets })
}

#[derive(Deserialize)]
pub struct SavePresetRequest {
    pub name: String,
}

pub async fn save_preset(
    State(state): State<AppState>,
    Json(req): Json<SavePresetRequest>,
) -> Result<StatusCode, ApiError> {
    let name = req.name.trim().to_string();
    if !validate::is_valid_preset_name(&name) {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "Nom de preset invalide (lettres, chiffres, espaces, - et _ ; 40 caractères max)",
        ));
    }
    if AppConfig::builtin_presets().iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
        return Err(err(StatusCode::CONFLICT, "Ce nom est réservé à un preset intégré"));
    }

    // Presets never store the Wi-Fi password.
    let preset = Preset { name: name.clone(), config: state.config.read().await.masked(), is_builtin: false };
    let content = serde_json::to_string_pretty(&preset)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    crate::core::config::write_atomic(&user_preset_path(&state, &name), content.as_bytes(), 0o600)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    state.add_log(format!("Preset '{}' sauvegardé", name)).await;
    Ok(StatusCode::CREATED)
}

pub async fn apply_preset(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<AppConfig>, ApiError> {
    let preset_config = if let Some(p) = AppConfig::builtin_presets().into_iter().find(|p| p.name == name) {
        p.config
    } else {
        if !validate::is_valid_preset_name(&name) {
            return Err(err(StatusCode::BAD_REQUEST, "Nom de preset invalide"));
        }
        load_user_preset(&user_preset_path(&state, &name))
            .ok_or_else(|| err(StatusCode::NOT_FOUND, format!("Preset '{}' introuvable", name)))?
            .config
    };

    let mut config = state.config.write().await;
    let merged = config.with_preset(&preset_config, &name);
    merged
        .validate_for_save()
        .map_err(|e| err(StatusCode::BAD_REQUEST, format!("Preset invalide: {}", e)))?;
    merged
        .save(&state.paths.config_file)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Sauvegarde impossible: {}", e)))?;
    crate::core::config::mark_user_settings(&state.paths.config_file);
    let _ = merged.save_usb_backup();
    *config = merged;
    let masked = config.masked();
    drop(config);

    state.add_log(format!("Preset '{}' appliqué", name)).await;
    Ok(Json(masked))
}

pub async fn delete_preset(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    if AppConfig::builtin_presets().iter().any(|p| p.name == name) {
        return Err(err(StatusCode::FORBIDDEN, "Les presets intégrés ne peuvent pas être supprimés"));
    }
    if !validate::is_valid_preset_name(&name) {
        return Err(err(StatusCode::BAD_REQUEST, "Nom de preset invalide"));
    }
    std::fs::remove_file(user_preset_path(&state, &name))
        .map_err(|_| err(StatusCode::NOT_FOUND, format!("Preset '{}' introuvable", name)))?;
    state.add_log(format!("Preset '{}' supprimé", name)).await;
    Ok(StatusCode::NO_CONTENT)
}

// ─── Dark frames ───────────────────────────────────────────

#[derive(Deserialize)]
pub struct DarksRequest {
    /// Number of dark frames (1 to 30, default 10).
    #[serde(default)]
    pub count: Option<u32>,
    /// ISO / shutter; default: those of the last preview.
    #[serde(default)]
    pub iso: Option<u32>,
    #[serde(default)]
    pub shutter_us: Option<u64>,
    /// `k` of the hot pixel map (`median + k × MAD`), 2 to 50, default 6.
    #[serde(default)]
    pub hot_k: Option<f64>,
}

/// Capture a series of dark frames (lens cap ON) in RAW, with the same ISO
/// and shutter as the night. Subtracting them in post-processing (Sequator,
/// Siril, PixInsight...) removes the thermal noise and hot pixels of the
/// sensor from the DNGs. Files: `<key>/darks/dark_<date>_ISO<iso>_<t>s_<n>.dng`.
/// After a successful series, the master dark (FITS) and the hot pixel map
/// are computed from these DNGs in `<key>/darks/master/` (originals never
/// modified, see `core::master_dark`).
/// Runs in the background; progress with GET /api/darks.
pub async fn capture_darks(
    State(state): State<AppState>,
    Json(req): Json<DarksRequest>,
) -> Result<Json<crate::web::DarkProgress>, ApiError> {
    if state.current_phase().await != Phase::Arm {
        return Err(err(StatusCode::CONFLICT, "Les darks se font avant de lancer la nuit (phase ARM)"));
    }
    let count = req.count.unwrap_or(10);
    if !(1..=30).contains(&count) {
        return Err(err(StatusCode::BAD_REQUEST, "Nombre de darks : 1 à 30"));
    }
    let last = *state.last_preview.read().await;
    let (iso, shutter_us) = match (req.iso, req.shutter_us, last) {
        (Some(i), Some(s), _) => (i, s),
        (None, None, Some(p)) => (p.iso, p.shutter_us),
        _ => return Err(err(StatusCode::BAD_REQUEST, "Faites d'abord une preview, ou indiquez ISO et temps de pose")),
    };
    if !(1..=25_600).contains(&iso) || !(1..=240_000_000).contains(&shutter_us) {
        return Err(err(StatusCode::BAD_REQUEST, "ISO ou temps de pose hors limites"));
    }
    let hot_k = req.hot_k.unwrap_or(crate::core::master_dark::DEFAULT_HOT_K);
    if !(2.0..=50.0).contains(&hot_k) {
        return Err(err(StatusCode::BAD_REQUEST, "Seuil des pixels chauds (k) : 2 à 50"));
    }
    if state.darks.read().await.as_ref().map(|d| d.running).unwrap_or(false) {
        return Err(err(StatusCode::CONFLICT, "Une série de darks est déjà en cours"));
    }
    // The DNGs go to the key: without it they would fill the SD card
    if cfg!(feature = "rpi") {
        let mount = state.config.read().await.storage.mount_point.clone();
        if !crate::sys::storage_health(FsPath::new(&mount)).is_mountpoint {
            return Err(err(StatusCode::CONFLICT, "Clé USB absente : les darks sont enregistrés sur la clé"));
        }
    }
    let camera = state.camera_lock.clone().try_lock_owned()
        .map_err(|_| err(StatusCode::CONFLICT, "Caméra occupée (preview en cours)"))?;

    let progress = crate::web::DarkProgress {
        done: 0, total: count, iso, shutter_us, running: true, error: None, temp_c: None, temp_source: None, master: None,
    };
    *state.darks.write().await = Some(progress.clone());
    state.add_log(format!("Darks : {} poses ISO {} / {:.1} s (bouchon en place)", count, iso, shutter_us as f64 / 1e6)).await;

    let st = state.clone();
    tokio::spawn(async move {
        let mount_root = std::path::PathBuf::from(&st.config.read().await.storage.mount_point);
        let started = crate::core::time::Timestamp::now();
        let series = dark_series(&st, camera, &mount_root, count, iso, shutter_us).await;
        let error = series.error.clone();
        let (temp_c, temp_source) = series.temperature();
        let msg = match &error {
            None => format!("Darks terminés ({} fichiers dans darks/)", count),
            Some(e) => format!("Darks interrompus : {}", e),
        };
        // The darks of the last night are done: the reminder goes away
        if error.is_none() && DarkReminder::clear_if_matching(&st.paths.dark_reminder, iso, shutter_us) {
            st.add_log("Rappel des darks de la dernière nuit : fait".into()).await;
        }
        if let Some(p) = st.darks.write().await.as_mut() {
            p.error = error.clone();
            p.temp_c = temp_c;
            p.temp_source = temp_source.map(str::to_string);
        }
        st.add_log(msg).await;

        if error.is_none() {
            let params = crate::core::master_dark::MasterDarkParams {
                iso,
                shutter_us,
                temp_c,
                temp_source,
                hot_k,
                date_obs: started,
                instrument: crate::camera::instrument(),
            };
            build_master_dark(&st, &mount_root, series.files, params).await;
        }
        if let Some(p) = st.darks.write().await.as_mut() {
            p.running = false;
        }
    });

    Ok(Json(progress))
}

/// Result of the captures of a dark series.
struct DarkSeries {
    files: Vec<std::path::PathBuf>,
    sensor_temps: Vec<f64>,
    cpu_temps: Vec<f64>,
    error: Option<String>,
}

impl DarkSeries {
    /// Mean temperature of the series: the sensor one (camera metadata)
    /// when known, else the processor one.
    fn temperature(&self) -> (Option<f64>, Option<&'static str>) {
        let mean = |v: &[f64]| (!v.is_empty()).then(|| (v.iter().sum::<f64>() / v.len() as f64 * 10.0).round() / 10.0);
        match (mean(&self.sensor_temps), mean(&self.cpu_temps)) {
            (Some(t), _) => (Some(t), Some(crate::core::dark_reminder::TEMP_SENSOR)),
            (None, Some(t)) => (Some(t), Some(crate::core::dark_reminder::TEMP_CPU)),
            _ => (None, None),
        }
    }
}

/// Take the dark frames one by one (camera lock held until the last one).
async fn dark_series(
    st: &AppState,
    camera: tokio::sync::OwnedMutexGuard<()>,
    mount_root: &FsPath,
    count: u32,
    iso: u32,
    shutter_us: u64,
) -> DarkSeries {
    let _camera = camera;
    let mount = mount_root.join("darks");
    let tmp = st.paths.tmp_dir.join("aurion_dark.jpg");
    let tmp_dng = tmp.with_extension("dng");
    let tmp_meta = tmp.with_extension("json");
    let date = crate::core::time::now_local().strftime("%Y%m%d_%H%M%S").to_string();
    let mut series = DarkSeries { files: Vec::new(), sensor_temps: Vec::new(), cpu_temps: Vec::new(), error: None };
    for n in 0..count {
        let shutter = shutter_us.to_string();
        let gain = crate::core::exposure::rpicam_gain(iso);
        let out = tmp.to_string_lossy().to_string();
        let meta = tmp_meta.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&tmp_dng);
        let _ = std::fs::remove_file(&tmp_meta);
        let timeout = Duration::from_secs(shutter_us.div_ceil(1_000_000) * 3 + 20);
        let res = crate::camera::still(
            &["--nopreview", "--raw", "-o", &out, "-t", "100", "--shutter", &shutter, "--gain", &gain,
              "--awb", "daylight", "--denoise", "off", "--thumb", "none",
              "--metadata", &meta, "--metadata-format", "json"],
            timeout,
        )
        .await;
        // ~20 MB DNG read and written to the key off the async workers
        let name = format!("dark_{}_ISO{}_{}_{:02}.dng", date, iso, crate::core::master_dark::shutter_label(shutter_us), n + 1);
        let dest = mount.join(&name);
        let res = match res {
            Ok(_) => {
                let (src, dir, dest) = (tmp_dng.clone(), mount.clone(), dest.clone());
                tokio::task::spawn_blocking(move || {
                    let dng = std::fs::read(&src).map_err(|e| format!("DNG absent: {}", e))?;
                    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                    crate::core::config::write_atomic(&dest, &dng, 0o644).map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            }
            Err(e) => Err(crate::core::camera_info::explain(&e)),
        };
        if let Err(e) = res {
            series.error = Some(e);
            break;
        }
        series.files.push(dest);
        if let Some(t) = crate::core::rpicam_metadata::read(&tmp_meta).sensor_temp_c {
            series.sensor_temps.push(t);
        }
        if let Some(t) = crate::sys::cpu_temperature() {
            series.cpu_temps.push(t);
        }
        if let Some(p) = st.darks.write().await.as_mut() {
            p.done = n + 1;
        }
    }
    let _ = std::fs::remove_file(&tmp_meta);
    series
}

/// Median master dark and hot pixel map of a finished series, computed off
/// the async workers. A failure here never fails the series: the DNGs stay
/// on the key for an external tool.
async fn build_master_dark(st: &AppState, mount_root: &FsPath, files: Vec<std::path::PathBuf>, params: crate::core::master_dark::MasterDarkParams) {
    if let Some(p) = st.darks.write().await.as_mut() {
        p.master = Some(crate::web::MasterDarkProgress { state: "running".into(), ..Default::default() });
    }
    let out_dir = mount_root.join("darks").join("master");
    let started = std::time::Instant::now();
    let darks = st.darks.clone();
    let result = tokio::task::spawn_blocking(move || {
        crate::core::master_dark::build(&files, &out_dir, &params, |done, total| {
            // Progress written from the blocking thread (short lock)
            if let Some(m) = darks.blocking_write().as_mut().and_then(|p| p.master.as_mut()) {
                m.rows_done = done;
                m.rows_total = total;
            }
        })
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    let rel = |p: &FsPath| p.strip_prefix(mount_root).unwrap_or(p).to_string_lossy().to_string();
    let secs = started.elapsed().as_secs_f64();
    let msg = match &result {
        Ok(r) => format!(
            "Master dark : {} ({} darks, {} pixels chauds, {:.0} s)",
            rel(&r.fits), r.frames, r.hot_pixels, secs
        ),
        Err(e) => format!("Master dark impossible : {} (les DNG restent dans darks/)", e),
    };
    if let Some(m) = st.darks.write().await.as_mut().and_then(|p| p.master.as_mut()) {
        m.seconds = Some((secs * 10.0).round() / 10.0);
        match result {
            Ok(r) => {
                m.state = "done".into();
                m.fits = Some(rel(&r.fits));
                m.hot_pixels_file = Some(rel(&r.hot_pixels_file));
                m.hot_pixels = Some(r.hot_pixels);
            }
            Err(e) => {
                m.state = "error".into();
                m.error = Some(e);
            }
        }
    }
    st.add_log(msg).await;
}

pub async fn get_darks(State(state): State<AppState>) -> Json<Option<crate::web::DarkProgress>> {
    Json(state.darks.read().await.clone())
}

/// Darks to take after the last night (home screen), or null.
pub async fn get_dark_reminder(State(state): State<AppState>) -> Json<Option<DarkReminder>> {
    Json(DarkReminder::load(&state.paths.dark_reminder))
}

/// The user does not want the darks of the last night.
pub async fn dismiss_dark_reminder(State(state): State<AppState>) -> StatusCode {
    if DarkReminder::load(&state.paths.dark_reminder).is_some() {
        DarkReminder::remove(&state.paths.dark_reminder);
        state.add_log("Rappel des darks ignoré".into()).await;
    }
    StatusCode::NO_CONTENT
}

/// How the last night went (home screen), or null.
pub async fn get_night_report(State(state): State<AppState>) -> Json<Option<ReportView>> {
    Json(NightReport::load(&state.paths.night_report).map(|r| r.view()))
}

/// The report was read.
pub async fn dismiss_night_report(State(state): State<AppState>) -> StatusCode {
    let _ = std::fs::remove_file(&state.paths.night_report);
    StatusCode::NO_CONTENT
}

// ─── Disconnect ────────────────────────────────────────────

/// Start the night: the orchestrator notices the DISCONNECT phase, waits
/// 15 s, turns the hotspot off and begins the capture.
/// What prevents the night from starting now (`None`: nothing). Checked by
/// "Lancer la nuit" and by the automatic start of an expedition.
pub(crate) async fn night_blocker(state: &AppState) -> Option<&'static str> {
    if state.darks.read().await.as_ref().is_some_and(|d| d.running) {
        return Some("série de darks en cours : attendez la fin");
    }
    if state.online_update_running.load(std::sync::atomic::Ordering::SeqCst) {
        return Some("mise à jour du logiciel en cours");
    }
    if crate::web::gallery::clean_running(state) {
        return Some("réduction du bruit en cours dans la galerie : attendez la fin");
    }
    if state.camera_lock.try_lock().is_err() {
        return Some("caméra occupée (aperçu en cours), réessayez dans quelques secondes");
    }
    None
}

/// Nothing on the first photo. Launched again as is, the night starts: only
/// the person can tell whether the lens is covered.
pub const BLACK_PHOTO: &str = "photo toute noire : le bouchon est-il encore sur l'objectif ? Sinon, relancez, la nuit partira";

pub async fn disconnect(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    let mut phase = state.phase.write().await;
    if *phase != Phase::Arm {
        return Err(err(StatusCode::CONFLICT, format!("Impossible depuis la phase {}", *phase)));
    }
    // The night needs the camera, and must not be cut by a restart
    if let Some(busy) = night_blocker(&state).await {
        return Err(err(StatusCode::CONFLICT, busy));
    }
    let again = matches!(&*state.departure.read().await, crate::web::Departure::Failed(why) if why == BLACK_PHOTO);
    *state.departure.write().await = if again { crate::web::Departure::None } else { crate::web::Departure::Taking };
    *phase = Phase::Disconnect;
    drop(phase);
    state.add_log("Nuit lancée depuis le téléphone".into()).await;
    Ok(StatusCode::OK)
}

// ─── Storage ───────────────────────────────────────────────

#[derive(Serialize)]
pub struct StorageResponse {
    pub total_gb: f64,
    pub free_gb: f64,
    pub free_percent: f64,
    pub status: String,
    pub summary: String,
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn storage_response(mount_point: &FsPath) -> Option<StorageResponse> {
    let (total, avail) = crate::sys::disk_usage(mount_point)?;
    let total_gb = total as f64 / 1_073_741_824.0;
    let free_gb = avail as f64 / 1_073_741_824.0;
    let pct = if total > 0 { avail as f64 / total as f64 * 100.0 } else { 0.0 };
    Some(StorageResponse {
        total_gb: round1(total_gb),
        free_gb: round1(free_gb),
        free_percent: round1(pct),
        status: if pct > 10.0 { "Ok".into() } else { "Low".into() },
        summary: format!("{:.0} % libre ({:.1} Go / {:.1} Go)", pct, free_gb, total_gb),
    })
}

pub async fn get_storage(State(state): State<AppState>) -> Json<StorageResponse> {
    let mount_point = state.config.read().await.storage.mount_point.clone();
    Json(storage_response(FsPath::new(&mount_point)).unwrap_or_else(|| StorageResponse {
        total_gb: 0.0,
        free_gb: 0.0,
        free_percent: 0.0,
        status: "Error".into(),
        summary: format!("{} non monté", mount_point),
    }))
}

// ─── Logs ──────────────────────────────────────────────────

#[derive(Serialize)]
pub struct LogsResponse {
    pub logs: Vec<String>,
}

pub async fn get_logs(State(state): State<AppState>) -> Json<LogsResponse> {
    Json(LogsResponse { logs: state.log_buffer.read().await.clone() })
}

// ─── Diagnostics ──────────────────────────────────────────

#[derive(Serialize)]
pub struct DiagnosticsResponse {
    pub version: String,
    pub platform: String,
    pub hostname: String,
    pub uptime: String,
    pub cpu_temp: Option<f64>,
    pub system_time: String,
    pub system_date: String,
    pub timezone: String,
    pub memory_available_mb: Option<u64>,
    pub throttled: Option<String>,
    /// Seconds after power-on when the Aurion Wi-Fi was ready (boot speed).
    pub hotspot_ready_secs: Option<f64>,
}

fn read_timezone() -> String {
    std::fs::read_to_string("/etc/timezone")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::fs::read_link("/etc/localtime").ok().and_then(|p| {
                let s = p.to_string_lossy().to_string();
                s.split("zoneinfo/").nth(1).map(str::to_string)
            })
        })
        .unwrap_or_else(|| crate::core::time::now_local().strftime("UTC%:z").to_string())
}

pub async fn get_diagnostics(State(state): State<AppState>) -> Json<DiagnosticsResponse> {
    let platform = if cfg!(feature = "rpi") { "Raspberry Pi" } else { "PC (dev)" }.to_string();

    let hostname = std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "?".into());

    let uptime = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()))
        .map(|secs| format!("{}h {:02}min", secs as u64 / 3600, (secs as u64 % 3600) / 60))
        .unwrap_or_else(|| "--".into());

    let cpu_temp = crate::sys::cpu_temperature().map(round1);

    let memory_available_mb = std::fs::read_to_string("/proc/meminfo").ok().and_then(|s| {
        s.lines()
            .find(|l| l.starts_with("MemAvailable:"))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|kb| kb.parse::<u64>().ok())
            .map(|kb| kb / 1024)
    });

    let throttled = crate::sys::run("vcgencmd", &["get_throttled"], Duration::from_secs(3))
        .await
        .ok()
        .map(|s| s.trim().trim_start_matches("throttled=").to_string());

    let now = crate::core::time::now_local();
    Json(DiagnosticsResponse {
        version: crate::VERSION.to_string(),
        platform,
        hostname,
        uptime,
        cpu_temp,
        system_time: now.strftime("%H:%M:%S").to_string(),
        system_date: now.strftime("%d/%m/%Y").to_string(),
        timezone: read_timezone(),
        memory_available_mb,
        throttled,
        hotspot_ready_secs: *state.hotspot_ready_at.lock().unwrap(),
    })
}

// ─── Set System Time ──────────────────────────────────────

#[derive(Deserialize)]
pub struct SetTimeRequest {
    /// Phone clock in Unix milliseconds (preferred, unambiguous).
    #[serde(default)]
    pub epoch_ms: Option<i64>,
    /// Legacy: local date/time "YYYY-MM-DD HH:MM[:SS]" (Pi time zone).
    #[serde(default)]
    pub datetime: Option<String>,
    /// Phone IANA time zone, e.g. "Europe/Paris".
    #[serde(default)]
    pub timezone: Option<String>,
    /// Automatic sync sent by the UI on page load.
    #[serde(default)]
    pub auto: bool,
}

#[derive(Serialize)]
pub struct SetTimeResponse {
    pub changed: bool,
    pub message: String,
}

/// Minimum drift before an automatic sync touches the clock.
const AUTO_SYNC_MIN_DRIFT_SECS: i64 = 60;

pub async fn set_system_time(
    State(state): State<AppState>,
    Json(req): Json<SetTimeRequest>,
) -> Result<Json<SetTimeResponse>, ApiError> {
    let target_epoch: i64 = if let Some(ms) = req.epoch_ms {
        ms.div_euclid(1000)
    } else if let Some(ref dt) = req.datetime {
        validate::parse_local_epoch(dt).map_err(|e| match e {
            validate::LocalTimeError::Format => err(StatusCode::BAD_REQUEST, "Format de date invalide (AAAA-MM-JJ HH:MM)"),
            validate::LocalTimeError::Nonexistent => err(StatusCode::BAD_REQUEST, "Date locale inexistante"),
        })?
    } else {
        return Err(err(StatusCode::BAD_REQUEST, "epoch_ms ou datetime requis"));
    };

    // 2024-01-01 .. 2100-01-01
    if !(1_704_067_200..4_102_444_800).contains(&target_epoch) {
        return Err(err(StatusCode::BAD_REQUEST, "Date hors limites"));
    }
    if let Some(ref tz) = req.timezone {
        if !validate::is_valid_timezone_name(tz) {
            return Err(err(StatusCode::BAD_REQUEST, "Fuseau horaire invalide"));
        }
    }

    let phase = state.current_phase().await;
    let drift = (target_epoch - crate::core::time::Timestamp::now().as_second()).abs();
    let clock_unset = crate::core::time::clock_unset();
    let tz_change = req.timezone.clone().filter(|tz| *tz != read_timezone());
    let need_time = drift >= if req.auto { AUTO_SYNC_MIN_DRIFT_SECS } else { 1 };

    // Never move the clock under a running capture (unless it was never set).
    if capture_in_progress(phase) && !clock_unset {
        if req.auto {
            return Ok(Json(SetTimeResponse { changed: false, message: "Capture en cours : horloge inchangée".into() }));
        }
        return Err(err(StatusCode::CONFLICT, "Capture en cours : l'heure ne peut pas être modifiée"));
    }
    if !need_time && tz_change.is_none() {
        state.time_synced.store(true, std::sync::atomic::Ordering::Relaxed);
        return Ok(Json(SetTimeResponse { changed: false, message: "Horloge déjà à l'heure".into() }));
    }

    require_system_actions(&state)?;

    if let Some(ref tz) = tz_change {
        crate::sys::helper(&["set-timezone", tz], None, Duration::from_secs(10))
            .await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Fuseau: {}", e)))?;
        // The night schedule follows the new time zone at once
        crate::core::time::reset_local_tz();
    }
    if need_time {
        let epoch = target_epoch.to_string();
        crate::sys::helper(&["set-time", &epoch], None, Duration::from_secs(10))
            .await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Heure: {}", e)))?;
    }

    state.time_synced.store(true, std::sync::atomic::Ordering::Relaxed);
    let msg = format!(
        "Heure système réglée: {}{}",
        crate::core::time::now_local().strftime("%Y-%m-%d %H:%M:%S"),
        tz_change.map(|tz| format!(" ({})", tz)).unwrap_or_default()
    );
    state.add_log(msg.clone()).await;
    Ok(Json(SetTimeResponse { changed: true, message: msg }))
}

// ─── System Shutdown ──────────────────────────────────────

pub async fn system_shutdown(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    require_system_actions(&state)?;
    state.add_log("Arrêt système demandé".into()).await;
    let _ = crate::sys::run("sync", &[], Duration::from_secs(30)).await;
    // Let the HTTP response reach the phone before the network goes down.
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_secs(2)).await;
        if let Err(e) = crate::sys::helper(&["shutdown"], None, Duration::from_secs(30)).await {
            tracing::error!("Shutdown failed: {}", e);
        }
    });
    Ok(StatusCode::OK)
}

// ─── Wi-Fi Client (maintenance mode) ─────────────────────

#[derive(Serialize, Debug, PartialEq)]
pub struct WifiNetwork {
    pub ssid: String,
    /// Signal quality 0-100 %.
    pub signal: i32,
    pub security: String,
}

#[derive(Serialize)]
pub struct WifiScanResponse {
    pub networks: Vec<WifiNetwork>,
}

/// Parse the helper `wifi-scan` output: one `signal<TAB>security<TAB>ssid`
/// line per network. Keeps the strongest entry per SSID.
pub fn parse_wifi_scan(output: &str) -> Vec<WifiNetwork> {
    let mut networks: Vec<WifiNetwork> = output
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let signal = parts.next()?.trim().parse::<i32>().ok()?.clamp(0, 100);
            let security = parts.next()?.trim().to_string();
            let ssid = parts.next()?.to_string();
            if ssid.is_empty() || validate::validate_ssid(&ssid).is_err() {
                return None;
            }
            let security = if security.is_empty() || security == "--" { "Ouvert".to_string() } else { security };
            Some(WifiNetwork { ssid, signal, security })
        })
        .collect();
    networks.sort_by(|a, b| a.ssid.cmp(&b.ssid).then(b.signal.cmp(&a.signal)));
    networks.dedup_by(|a, b| a.ssid == b.ssid);
    networks.sort_by_key(|n| std::cmp::Reverse(n.signal));
    networks
}

pub async fn wifi_scan(State(state): State<AppState>) -> Result<Json<WifiScanResponse>, ApiError> {
    require_system_actions(&state)?;
    let output = crate::sys::helper(&["wifi-scan"], None, Duration::from_secs(30))
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Scan impossible: {}", e)))?;
    Ok(Json(WifiScanResponse { networks: parse_wifi_scan(&output) }))
}

#[derive(Deserialize)]
pub struct WifiConnectRequest {
    pub ssid: String,
    pub password: String,
}

#[derive(Serialize)]
pub struct WifiConnectResponse {
    pub success: bool,
    pub message: String,
    pub ip_address: Option<String>,
}

pub async fn wifi_connect(
    State(state): State<AppState>,
    Json(req): Json<WifiConnectRequest>,
) -> Result<Json<WifiConnectResponse>, ApiError> {
    validate::validate_ssid(&req.ssid).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    validate::validate_wpa_passphrase(&req.password, 8).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    if capture_in_progress(state.current_phase().await) {
        return Err(err(StatusCode::CONFLICT, "Capture en cours"));
    }
    require_system_actions(&state)?;

    state.add_log(format!("Connexion Wi-Fi à {}…", req.ssid)).await;
    let result = crate::sys::helper(&["wifi-connect", &req.ssid], Some(&req.password), Duration::from_secs(60)).await;

    let (success, message, ip) = match result {
        Ok(out) => {
            let ip = out.lines().rev().map(str::trim).find(|l| l.parse::<std::net::Ipv4Addr>().is_ok()).map(str::to_string);
            let msg = format!("Connecté à {} (IP: {})", req.ssid, ip.as_deref().unwrap_or("?"));
            (true, msg, ip)
        }
        Err(e) => (false, format!("Échec de connexion à {}: {}", req.ssid, e), None),
    };
    state.add_log(message.clone()).await;
    Ok(Json(WifiConnectResponse { success, message, ip_address: ip }))
}

#[derive(Serialize)]
pub struct WifiStatusResponse {
    pub mode: String,
    pub ssid: Option<String>,
    pub ip_address: Option<String>,
}

async fn wlan_ip() -> Option<String> {
    let out = crate::sys::run("ip", &["-4", "-o", "addr", "show", "wlan0"], Duration::from_secs(3)).await.ok()?;
    out.split_whitespace()
        .skip_while(|w| *w != "inet")
        .nth(1)
        .map(|s| s.split('/').next().unwrap_or(s).to_string())
}

/// Parse `iw dev wlan0 info`: (is_access_point, connected_ssid).
pub fn parse_iw_info(output: &str) -> (bool, Option<String>) {
    let mut ap = false;
    let mut ssid = None;
    for line in output.lines().map(str::trim) {
        if line == "type AP" {
            ap = true;
        } else if let Some(s) = line.strip_prefix("ssid ") {
            if !s.is_empty() {
                ssid = Some(s.to_string());
            }
        }
    }
    (ap, ssid)
}

pub async fn wifi_status() -> Json<WifiStatusResponse> {
    let info = crate::sys::run("iw", &["dev", "wlan0", "info"], Duration::from_secs(3)).await.unwrap_or_default();
    let (is_ap, ssid) = parse_iw_info(&info);
    let ip = wlan_ip().await;
    let mode = if is_ap { "hotspot" } else if ssid.is_some() { "client" } else { "disconnected" };
    Json(WifiStatusResponse { mode: mode.into(), ssid, ip_address: ip })
}

/// Restart the Aurion hotspot (leave maintenance/client mode).
pub async fn wifi_hotspot(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    require_system_actions(&state)?;
    let net = state.config.read().await.network.clone();
    let channel = net.channel.to_string();
    crate::sys::helper(&["ap-start", &net.ssid, &channel], Some(&net.password), Duration::from_secs(60))
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Hotspot: {}", e)))?;
    state.add_log(format!("Hotspot '{}' démarré", net.ssid)).await;
    Ok(StatusCode::OK)
}

// ─── Sécurité ─────────────────────────────────────────────

/// Indique si le mot de passe Wi-Fi est encore la valeur par défaut.
pub async fn is_default_password(State(state): State<AppState>) -> Json<serde_json::Value> {
    let config = state.config.read().await;
    Json(serde_json::json!({ "default": config.network.password == DEFAULT_WIFI_PASSWORD }))
}

// ─── Mise à jour OTA ──────────────────────────────────────

/// ELF `e_machine` expected for the running architecture.
fn expected_elf_machine() -> Option<u16> {
    match std::env::consts::ARCH {
        "aarch64" => Some(183),
        "arm" => Some(40),
        "x86_64" => Some(62),
        _ => None,
    }
}

/// Check that `data` is an executable ELF for this machine.
pub fn validate_update_binary(data: &[u8]) -> Result<(), String> {
    if data.len() as u64 > crate::web::update::MAX_BINARY_BYTES {
        return Err(format!("Fichier trop gros ({} Mo, 64 Mo au plus)", data.len() / 1_048_576));
    }
    if data.len() < 64 || &data[..4] != b"\x7fELF" {
        return Err("Le fichier n'est pas un binaire Linux (ELF)".into());
    }
    let class_ok = match std::mem::size_of::<usize>() {
        8 => data[4] == 2,
        _ => data[4] == 1,
    };
    if !class_ok || data[5] != 1 {
        return Err("Binaire incompatible (32/64 bits ou endianness)".into());
    }
    let e_type = u16::from_le_bytes([data[16], data[17]]);
    if e_type != 2 && e_type != 3 {
        return Err("Le fichier ELF n'est pas un exécutable".into());
    }
    let machine = u16::from_le_bytes([data[18], data[19]]);
    match expected_elf_machine() {
        Some(expected) if expected != machine => Err(format!(
            "Architecture incompatible (reçu e_machine={}, attendu {} pour {})",
            machine,
            expected,
            std::env::consts::ARCH
        )),
        _ => Ok(()),
    }
}

/// Upload a new Aurion binary from the phone.
///
/// 1. multipart field `binary`, ELF + architecture check, signature check
/// 2. handed over to the root helper (`app-install`), which checks the
///    signature again, test-runs it, keeps the current one as `.prev` and
///    puts it in place: the service cannot write its own program
/// 3. the process exits: systemd (`Restart=always`) starts the new version
pub async fn system_update(
    State(state): State<AppState>,
    mut multipart: axum::extract::Multipart,
) -> Result<String, ApiError> {
    if capture_in_progress(state.current_phase().await) {
        return Err(err(StatusCode::CONFLICT, "Capture en cours : mise à jour impossible"));
    }

    // Kept as received (no second copy of up to 64 MB in the Pi's memory)
    let mut binary: Option<axum::body::Bytes> = None;
    let mut signature: Option<axum::body::Bytes> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, format!("Envoi invalide: {}", e)))?
    {
        if field.name() == Some("binary") {
            let bytes = field
                .bytes()
                .await
                .map_err(|e| err(StatusCode::BAD_REQUEST, format!("Lecture du fichier impossible: {}", e)))?;
            binary = Some(bytes);
        } else if field.name() == Some("signature") {
            let bytes = field
                .bytes()
                .await
                .map_err(|e| err(StatusCode::BAD_REQUEST, format!("Lecture de la signature impossible: {}", e)))?;
            signature = Some(bytes);
        }
    }
    let data = binary.filter(|d| !d.is_empty()).ok_or_else(|| err(StatusCode::BAD_REQUEST, "Aucun binaire reçu"))?;
    let signature = signature.unwrap_or_default();
    install_binary(&state, &data, &signature).await.map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok("Mise à jour appliquée. Rechargez la page dans 15 secondes.".to_string())
}

/// Check, stage, try and install a new binary (upload or online update).
/// The previous binary is kept as `.prev` (rollback). Returns the version
/// printed by the new binary; the service restarts 2 s later.
pub(crate) async fn install_binary(state: &AppState, data: &[u8], signature: &[u8]) -> Result<String, String> {
    validate_update_binary(data)?;
    // Only the project's releases: signed with the release (or backup) key
    crate::web::signing::verify(data, signature, &state.update.trusted_keys)?;
    if crate::web::update::helper_installs(state).await {
        let version = crate::web::update::helper_install_files(state, "app-install", data, signature).await?;
        let version = version.lines().last().unwrap_or("").trim().to_string();
        state.add_log(format!("Mise à jour installée : {} ({} Mo). Redémarrage…", version, data.len() / 1_048_576)).await;
        schedule_restart(state);
        return Ok(version);
    }
    // PC and tests, or a helper before version 6 (the folder still belongs to
    // the service): replaced here
    let target = update_target(state)?;
    let staged = target.with_extension("new");
    let backup = target.with_extension("prev");

    crate::core::config::write_atomic(&staged, data, 0o755).map_err(|e| format!("Écriture impossible: {}", e))?;

    // Refuse a binary that does not even start.
    let staged_str = staged.to_string_lossy().to_string();
    let mut busy_retries = 0;
    let version = loop {
        match crate::sys::run(&staged_str, &["--version"], Duration::from_secs(15)).await {
            Ok(v) => break v.trim().to_string(),
            // A process started by another thread while the file was open for
            // writing keeps a copy of that descriptor until its own exec: for
            // that instant Linux refuses to run the file (ETXTBSY). The server
            // starts processes all the time (helper, vcgencmd): wait and retry.
            Err(e) if e.contains("os error 26") && busy_retries < 20 => {
                busy_retries += 1;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(e) => {
                let _ = std::fs::remove_file(&staged);
                return Err(format!("Le nouveau binaire ne démarre pas: {}", e));
            }
        }
    };

    if target.exists() {
        std::fs::copy(&target, &backup).map_err(|e| format!("Sauvegarde de l'ancien binaire impossible: {}", e))?;
    }
    std::fs::rename(&staged, &target).map_err(|e| format!("Remplacement impossible: {}", e))?;
    // On trial until it has run a few minutes (automatic rollback otherwise)
    let _ = std::fs::write(crate::web::update::trial_marker(&target), &version);

    tracing::info!("OTA: {} remplacé ({} octets, {}), ancienne version dans {:?}", target.display(), data.len(), version, backup);
    state.add_log(format!("Mise à jour installée : {} ({} Mo). Redémarrage…", version, data.len() / 1_048_576)).await;
    schedule_restart(state);
    Ok(version)
}

/// Binary replaced by updates (the running executable in production).
pub(crate) fn update_target(state: &AppState) -> Result<std::path::PathBuf, String> {
    match &state.update.target {
        Some(t) => Ok(t.clone()),
        None => std::env::current_exe().map_err(|e| format!("Binaire courant introuvable: {}", e)),
    }
}

/// Exit 2 s later so that systemd starts the new binary (`Restart=always`).
pub(crate) fn schedule_restart(state: &AppState) {
    if state.update.restart {
        tokio::spawn(async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            tracing::info!("OTA: exiting so that systemd restarts the new binary");
            std::process::exit(0);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_warm_camera_is_told_before_the_night() {
        let (now, limits) = (tokio::time::Instant::now(), crate::core::config::HeatConfig::default());
        assert!(heat_check(None, &limits).is_none());
        assert!(heat_check(Some((now, 49.0)), &limits).is_none());
        let c = heat_check(Some((now, 52.0)), &limits).unwrap();
        assert_eq!((c.level, c.title.as_str()), ("warn", "La caméra chauffe (52 °C)"));
        // An old reading: the camera has cooled down since, or not
        let old = now.checked_sub(Duration::from_secs(3600));
        assert!(old.is_none_or(|t| heat_check(Some((t, 52.0)), &limits).is_none()));
    }

    #[test]
    fn wifi_scan_parsing() {
        let out = "80\tWPA2\tMaison\n40\tWPA2\tMaison\n55\t--\tCafé Libre\nbad line\n70\tWPA1 WPA2\t\n30\tWPA2\tevil\u{7}ssid\n";
        let nets = parse_wifi_scan(out);
        assert_eq!(
            nets,
            vec![
                WifiNetwork { ssid: "Maison".into(), signal: 80, security: "WPA2".into() },
                WifiNetwork { ssid: "Café Libre".into(), signal: 55, security: "Ouvert".into() },
            ]
        );
    }

    #[test]
    fn planned_night_duration() {
        let mut c = AppConfig::default(); // 21:00 → 06:00
        assert_eq!(planned_hours(&c), 9.0);
        c.time_range.duration_hours = Some(4.5);
        assert_eq!(planned_hours(&c), 4.5);
        c.time_range.duration_hours = None;
        c.time_range.start = crate::core::time::hm(18, 30);
        c.time_range.end = crate::core::time::hm(23, 0);
        assert_eq!(planned_hours(&c), 4.5);
    }

    #[test]
    fn hours_wording() {
        assert_eq!(fmt_hours(9.0), "9 h");
        assert_eq!(fmt_hours(4.8), "4 h 48");
        assert_eq!(fmt_hours(0.05), "0 h 03");
        assert_eq!(fmt_hours(-1.0), "0 h");
    }

    #[test]
    fn tiny_files_do_not_skew_the_estimate() {
        let c = AppConfig { capture: crate::core::config::CaptureConfig { output_format: crate::core::models::OutputFormat::Jpg, ..AppConfig::default().capture }, ..AppConfig::default() };
        let images = vec![("aurora_20260101_000000_00000.jpg".to_string(), 0u64)];
        assert_eq!(bytes_per_capture(&c, &images), 4_000_000 + 20_000, "typical size used instead of 0");
    }

    #[test]
    fn capacity_estimation() {
        let mut c = AppConfig::default();
        c.capture.output_format = crate::core::models::OutputFormat::RawDng;
        c.capture.capture_interval_secs = 0;
        c.capture.calm_secs = 0;
        c.exposure.shutter_max_us = 28_000_000;
        // No image yet: typical night DNG (14 MB); back to back, 28 s + 2 s overhead
        let per = bytes_per_capture(&c, &[]);
        assert_eq!(per, 14_000_000);
        let hours = capacity_hours(&c, 14_000_000 * 120, per, None);
        assert!((hours - 1.0).abs() < 0.05, "{}", hours);
        // Photo time measured by the built-in check (45 s): 120 frames in 1.5 h
        let hours = capacity_hours(&c, 14_000_000 * 120, per, Some(45.0));
        assert!((hours - 1.5).abs() < 0.05, "{}", hours);
        // Real sizes from the key replace the estimate
        let imgs = vec![("aurora_x.dng".to_string(), 10_000_000), ("aurora_y.dng".to_string(), 12_000_000)];
        assert_eq!(bytes_per_capture(&c, &imgs), 11_000_000);
    }

    #[test]
    fn camera_check_names_the_sensor() {
        assert_eq!(camera_check_for(false, &[]).level, "error");
        assert_eq!(camera_check_for(true, &[]).level, "ok");
        let ok = camera_check_for(true, &["imx477".into()]);
        assert_eq!((ok.level, ok.detail.as_str()), ("ok", "Capteur imx477 (HQ Camera)."));
        let other = camera_check_for(true, &["imx708_wide".into()]);
        assert_eq!(other.level, "warn");
        assert!(other.title.contains("imx708_wide"), "{}", other.title);
    }

    #[test]
    fn preview_is_reduced_for_display() {
        let img = image::RgbImage::from_pixel(2000, 1500, image::Rgb([20, 120, 40]));
        let full = crate::core::orchestrator::encode_jpeg(img.as_raw(), 2000, 1500).unwrap();
        let small = reduce_preview(&full, PREVIEW_DISPLAY_WIDTH).unwrap();
        let s = image::load_from_memory(&small).unwrap();
        assert_eq!((s.width(), s.height()), (1280, 960));
        assert!(small.len() < full.len());
        let tiny = crate::core::orchestrator::encode_jpeg(&[0; 64 * 48 * 3], 64, 48).unwrap();
        assert!(reduce_preview(&tiny, PREVIEW_DISPLAY_WIDTH).is_none(), "already small");
        assert!(reduce_preview(b"not a jpeg", PREVIEW_DISPLAY_WIDTH).is_none());
    }

    #[test]
    fn iw_info_parsing() {
        let ap = "Interface wlan0\n\tifindex 3\n\tssid Aurion\n\ttype AP\n\tchannel 6";
        assert_eq!(parse_iw_info(ap), (true, Some("Aurion".into())));
        let client = "Interface wlan0\n\tssid Maison\n\ttype managed";
        assert_eq!(parse_iw_info(client), (false, Some("Maison".into())));
        assert_eq!(parse_iw_info(""), (false, None));
    }

    #[test]
    fn update_binary_validation() {
        assert!(validate_update_binary(b"not an elf at all").is_err());
        // Only the ELF header is checked: the first MB of the running test
        // binary (a debug build can exceed the 64 MB limit)
        let mut own = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        own.truncate(1 << 20);
        assert!(validate_update_binary(&own).is_ok(), "the running test binary must be accepted");
        // Same file with a foreign architecture
        let mut foreign = own.clone();
        let other: u16 = if expected_elf_machine() == Some(183) { 62 } else { 183 };
        foreign[18..20].copy_from_slice(&other.to_le_bytes());
        assert!(validate_update_binary(&foreign).is_err());
        // Relocatable object (not executable)
        let mut obj = own;
        obj[16..18].copy_from_slice(&1u16.to_le_bytes());
        assert!(validate_update_binary(&obj).is_err());
    }

    #[test]
    fn accepted_boards() {
        let level = |m: &str, kb| board_check(m, kb).map(|c| c.title);
        assert_eq!(level("Raspberry Pi 4 Model B Rev 1.5\0", 1_890_000), None);
        assert_eq!(level("Raspberry Pi 5 Model B Rev 1.1\0", 16_500_000), None);
        assert_eq!(level("", 16_000_000), None, "PC");
        assert!(level("Raspberry Pi 5 Model B Rev 1.1\0", 990_000).unwrap().contains("1 Go"));
        assert!(level("Raspberry Pi 500 Rev 1.0\0", 8_000_000).unwrap().contains("non prévue"));
        assert!(level("Raspberry Pi Zero 2 W Rev 1.0\0", 430_000).unwrap().contains("non prévue"));
        assert_eq!(mem_total_kb("MemTotal:        1885000 kB\nMemFree: 1 kB\n"), 1_885_000);
    }

    #[test]
    fn usb_camera_in_the_check_list() {
        let z = |color, usb3| crate::camera::ZwoCamera {
            name: "ZWO ASI585MC".into(), sensor_width: 3840, sensor_height: 2160, color, bayer: 0, pixel_um: 2.9, bits: 12, usb3,
        };
        assert_eq!(zwo_check(Some(&z(true, true))).level, "ok");
        assert!(!zwo_check(Some(&z(true, true))).detail.contains("provisoires"));
        let big = crate::camera::ZwoCamera { name: "ZWO ASI294MC".into(), ..z(true, true) };
        assert!(zwo_check(Some(&big)).detail.contains("provisoires"));
        assert_eq!(zwo_check(Some(&z(true, false))).level, "warn");
        assert_eq!(zwo_check(Some(&z(false, true))).level, "error");
        assert_eq!(zwo_check(None).level, "error");
        assert!(usb_power_check(true, Some(&[0, 0, 0, 0])).is_some());
        for (zwo, value) in [(false, Some(&[0u8, 0, 0, 0][..])), (true, Some(&[0, 0, 0, 1])), (true, None)] {
            assert!(usb_power_check(zwo, value).is_none());
        }
    }
}
