//! Copy of the nights to the user's SSD (see [`crate::core::backup`]).
//!
//! The disk is chosen once from the phone; the helper then recognises it and
//! mounts it apart from the camera key. From then on, plugging it in is
//! enough: the copy starts by itself, outside a night. Launching a night
//! stops it; it goes on at the next occasion.

use std::path::PathBuf;
use std::time::Duration;

use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};

use super::api::{err, require_system_actions, ApiError};
use super::AppState;
use crate::core::backup::{self, End, NightCopy, Progress};
use crate::core::models::Phase;

#[derive(Debug, Clone, Default, Serialize)]
pub struct BackupState {
    pub running: bool,
    pub progress: Progress,
    /// Nights of the key, as of the last look at this disk.
    pub nights: Vec<NightCopy>,
    /// How the last copy ended: "ok", "stopped", "full", "error".
    pub result: Option<&'static str>,
    /// Files that could not be copied (the first ones).
    pub errors: Vec<String>,
    /// Asked to stop, before the disk is removed.
    #[serde(skip)]
    stop: bool,
    /// This disk has been seen and dealt with since it was plugged in.
    #[serde(skip)]
    seen: bool,
}

const MAX_ERRORS_SHOWN: usize = 10;

fn lock(state: &AppState) -> std::sync::MutexGuard<'_, BackupState> {
    state.backup.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn backup_running(state: &AppState) -> bool {
    lock(state).running
}

/// Ready to be written: on the Pi a real mount, on a PC any folder.
fn ready(path: &std::path::Path) -> bool {
    let h = crate::sys::storage_health(path);
    h.writable && (h.is_mountpoint || !cfg!(feature = "rpi"))
}

async fn key(state: &AppState) -> PathBuf {
    PathBuf::from(state.config.read().await.storage.mount_point.clone())
}

#[derive(Serialize)]
pub struct BackupView {
    #[serde(flatten)]
    pub state: BackupState,
    /// The chosen disk is plugged in and ready.
    pub mounted: bool,
    pub free_gb: Option<f64>,
    /// `exfat`, `ntfs3`… (an iPad does not list NTFS).
    pub filesystem: Option<String>,
    /// USB disk that holds the photos of the camera (`sda`).
    pub key_disk: Option<String>,
    /// USB disks plugged in, to choose from.
    pub disks: Vec<crate::sys::UsbDisk>,
}

pub async fn get_backup(State(state): State<AppState>) -> Json<BackupView> {
    let disk = state.paths.backup_mount.clone();
    let mounted = ready(&disk);
    let free = crate::sys::disk_usage(&disk).filter(|_| mounted).map(|(_, free)| (free as f64 / 1e8).round() / 10.0);
    let key_mount = key(&state).await;
    Json(BackupView {
        state: lock(&state).clone(),
        mounted,
        free_gb: free,
        filesystem: crate::sys::mounted_on(&disk).filter(|_| mounted).map(|m| m.1),
        key_disk: crate::sys::mounted_on(&key_mount).and_then(|m| m.0.strip_prefix("/dev/")?.get(..3).map(String::from)),
        disks: crate::sys::usb_disks(),
    })
}

#[derive(Deserialize)]
pub struct DiskRequest {
    pub device: String,
}

/// This USB disk is the backup disk from now on. Nothing on it is erased.
pub async fn choose_disk(State(state): State<AppState>, Json(req): Json<DiskRequest>) -> Result<StatusCode, ApiError> {
    let d = req.device.as_bytes();
    if d.len() != 3 || !req.device.starts_with("sd") || !d[2].is_ascii_lowercase() {
        return Err(err(StatusCode::BAD_REQUEST, "Périphérique invalide"));
    }
    if state.current_phase().await != Phase::Arm {
        return Err(err(StatusCode::CONFLICT, "Impossible pendant une nuit"));
    }
    require_system_actions(&state)?;
    stop_copy(&state).await?;
    crate::sys::helper(&["backup-disk", &req.device], None, Duration::from_secs(120))
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Disque non utilisable : {}", e)))?;
    lock(&state).seen = false;
    state.add_log(format!("Disque de sauvegarde choisi : {}", req.device)).await;
    Ok(StatusCode::OK)
}

/// Copy now what is missing (after an error, or photos made since).
pub async fn start_backup(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    if !ready(&state.paths.backup_mount) {
        // Removed from the phone, then wanted again without unplugging it
        if state.system_actions {
            let _ = crate::sys::helper(&["backup-mount"], None, Duration::from_secs(60)).await;
        }
        if !ready(&state.paths.backup_mount) {
            return Err(err(StatusCode::CONFLICT, "SSD non détecté : branchez-le puis réessayez"));
        }
    }
    start(&state).await.map(|_| StatusCode::ACCEPTED).map_err(|m| err(StatusCode::CONFLICT, m))
}

/// Ask the copy to stop and wait for it (at most one block of a file).
async fn stop_copy(state: &AppState) -> Result<(), ApiError> {
    lock(state).stop = true;
    for _ in 0..300 {
        if !backup_running(state) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(err(StatusCode::CONFLICT, "La copie ne s'arrête pas : réessayez dans un instant"))
}

/// The disk can be unplugged.
pub async fn eject(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    require_system_actions(&state)?;
    stop_copy(&state).await?;
    crate::sys::helper(&["backup-umount"], None, Duration::from_secs(90))
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Retrait impossible : {}", e)))?;
    state.add_log("SSD retiré : il peut être débranché".into()).await;
    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
pub struct ClearRequest {
    /// Must be "VIDER": the nights leave the key.
    pub confirm: String,
}

#[derive(Serialize)]
pub struct ClearResponse {
    pub nights: usize,
    /// Nights kept on the key, and why.
    pub kept: Vec<String>,
}

/// Remove from the key the nights saved in full on the SSD plugged in.
pub async fn clear_key(State(state): State<AppState>, Json(req): Json<ClearRequest>) -> Result<Json<ClearResponse>, ApiError> {
    if req.confirm != "VIDER" {
        return Err(err(StatusCode::BAD_REQUEST, "Confirmation manquante"));
    }
    // Held to the end: no night starts, or resumes, on a key being emptied
    let phase = state.phase.read().await;
    if *phase != Phase::Arm || state.paths.night_marker.exists() {
        return Err(err(StatusCode::CONFLICT, "Une nuit est en cours ou va reprendre"));
    }
    if backup_running(&state) || super::gallery::clean_running(&state) {
        return Err(err(StatusCode::CONFLICT, "Copie ou réduction du bruit en cours : attendez la fin"));
    }
    let (key, disk) = (key(&state).await, state.paths.backup_mount.clone());
    if !ready(&disk) {
        return Err(err(StatusCode::CONFLICT, "SSD absent : la clé n'est vidée que s'il est branché"));
    }
    let (out, left) = tokio::task::spawn_blocking(move || {
        let mut out = ClearResponse { nights: 0, kept: Vec::new() };
        let nights = backup::status(&key, &disk).map_err(|e| e.to_string())?;
        for n in nights.iter().filter(|n| n.name != "darks") {
            match backup::clear_night(&key, &disk, &n.name) {
                Ok(_) => out.nights += 1,
                Err(e) => out.kept.push(format!("{} : {}", n.name, e)),
            }
        }
        Ok::<_, String>((out, backup::status(&key, &disk).unwrap_or_default()))
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()))
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Clé illisible : {}", e)))?;
    drop(phase);
    lock(&state).nights = left;
    super::gallery::clear_capacity_cache();
    state.add_log(format!("Clé vidée : {} nuit(s) déjà copiée(s) et vérifiée(s) sur le SSD", out.nights)).await;
    Ok(Json(out))
}

/// Start the copy in the background.
async fn start(state: &AppState) -> Result<(), &'static str> {
    if state.current_phase().await != Phase::Arm {
        return Err("Impossible pendant une nuit");
    }
    let key = key(state).await;
    if !ready(&key) {
        return Err("Clé USB absente");
    }
    {
        let mut b = lock(state);
        if b.running {
            return Err("Copie déjà en cours");
        }
        *b = BackupState { running: true, seen: true, nights: std::mem::take(&mut b.nights), ..Default::default() };
    }
    state.add_log("Copie des nuits sur le SSD…".into()).await;
    let st = state.clone();
    tokio::spawn(async move {
        let s = st.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            let disk = s.paths.backup_mount.clone();
            // A night goes first; a disk pulled out must not fill the SD card
            let stop = || lock(&s).stop || s.phase.try_read().is_ok_and(|p| *p != Phase::Arm) || !ready(&disk);
            let report = backup::run(&key, &disk, &stop, &mut |p| {
                s.touch(); // no automatic power off, nor night, in the middle
                lock(&s).progress = p.clone();
            });
            let nights = if ready(&disk) { backup::status(&key, &disk).unwrap_or_default() } else { Vec::new() };
            (report, nights)
        })
        .await;
        let (result, errors, nights) = match outcome {
            Ok((Ok(r), nights)) => {
                let result = match r.end {
                    End::Done if r.errors.is_empty() => "ok",
                    End::Done | End::GaveUp => "error",
                    End::Stopped => "stopped",
                    End::DiskFull => "full",
                };
                (result, r.errors, nights)
            }
            Ok((Err(e), nights)) => ("error", vec![format!("clé illisible : {}", e)], nights),
            Err(e) => ("error", vec![e.to_string()], Vec::new()),
        };
        let message = match result {
            "ok" => "Copie sur le SSD terminée et vérifiée".to_string(),
            "stopped" => "Copie sur le SSD arrêtée : elle reprendra où elle en était".to_string(),
            "full" => "Copie arrêtée : le SSD est plein".to_string(),
            _ => format!("Copie sur le SSD : {} fichier(s) en échec", errors.len()),
        };
        {
            let mut b = lock(&st);
            b.running = false;
            b.stop = false;
            b.result = Some(result);
            b.errors = errors.into_iter().take(MAX_ERRORS_SHOWN).collect();
            b.nights = nights;
        }
        st.add_log(message).await;
    });
    Ok(())
}

/// Copy by itself, once each time the disk is plugged in or a night ends.
pub async fn watch(state: AppState) {
    loop {
        tokio::time::sleep(Duration::from_secs(3)).await;
        look(&state).await;
    }
}

/// One turn of [`watch`].
pub async fn look(state: &AppState) {
    if state.current_phase().await != Phase::Arm || !ready(&state.paths.backup_mount) {
        lock(state).seen = false;
        return;
    }
    let idle = {
        let b = lock(state);
        !b.running && !b.seen
    };
    // An interrupted night about to resume goes first
    if idle && state.resume_at.read().await.is_none() {
        let _ = start(state).await; // key absent: tried again in 3 s
    }
}
