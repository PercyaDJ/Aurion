//! Thin, testable wrappers around the operating system.
//!
//! - [`helper`] runs the privileged helper script through `sudo -n`. The
//!   service user is only allowed to run that single root-owned script
//!   (see `scripts/aurion-helper`), which re-validates every argument.
//!   Nothing else is executed as root.
//! - [`run`] runs an unprivileged command asynchronously with a timeout.
//! - [`storage_health`] / [`disk_usage`] inspect the capture drive without
//!   spawning processes or writing probe files.

use std::path::Path;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// Installed location of the privileged helper.
pub const HELPER_PATH: &str = "/usr/local/sbin/aurion-helper";

/// Run the privileged helper: `sudo -n aurion-helper <args>`.
/// `stdin` is used for secrets (Wi-Fi passwords) so they never appear in
/// the process list. Returns stdout on success, a readable error otherwise.
pub async fn helper(args: &[&str], stdin: Option<&str>, timeout: Duration) -> Result<String, String> {
    let mut full: Vec<&str> = vec!["-n", HELPER_PATH];
    full.extend_from_slice(args);
    run_with_stdin("sudo", &full, stdin, timeout).await
}

/// Run an unprivileged command with a timeout and return its stdout.
pub async fn run(program: &str, args: &[&str], timeout: Duration) -> Result<String, String> {
    run_with_stdin(program, args, None, timeout).await
}

async fn run_with_stdin(
    program: &str,
    args: &[&str],
    stdin: Option<&str>,
    timeout: Duration,
) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(if stdin.is_some() { std::process::Stdio::piped() } else { std::process::Stdio::null() })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| format!("{}: {}", program, e))?;
    if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(data.as_bytes()).await.map_err(|e| e.to_string())?;
        pipe.write_all(b"\n").await.map_err(|e| e.to_string())?;
        drop(pipe);
    }

    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| format!("{}: délai dépassé ({} s)", program, timeout.as_secs()))?
        .map_err(|e| format!("{}: {}", program, e))?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let msg = if stderr.trim().is_empty() { stdout.trim().to_string() } else { stderr.trim().to_string() };
        Err(if msg.is_empty() { format!("{}: code {:?}", program, output.status.code()) } else { msg })
    }
}

/// Processor temperature (°C) from the kernel thermal zone, None when the
/// machine has none (PC, container).
pub fn cpu_temperature() -> Option<f64> {
    std::fs::read_to_string("/sys/class/thermal/thermal_zone0/temp")
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .map(|t| t / 1000.0)
}

/// State of the capture drive directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageHealth {
    /// The directory exists.
    pub exists: bool,
    /// The directory is the root of a mounted filesystem (a USB drive is
    /// plugged in), as opposed to a plain folder on the SD card.
    pub is_mountpoint: bool,
    /// The current user can write into it (and the filesystem is not
    /// read-only).
    pub writable: bool,
}

/// Inspect the capture directory without writing anything.
pub fn storage_health(path: &Path) -> StorageHealth {
    use std::os::unix::fs::MetadataExt;

    let Ok(meta) = std::fs::metadata(path) else {
        return StorageHealth { exists: false, is_mountpoint: false, writable: false };
    };
    if !meta.is_dir() {
        return StorageHealth { exists: false, is_mountpoint: false, writable: false };
    }

    let is_mountpoint = match path.canonicalize().ok().and_then(|p| p.parent().map(|pp| pp.to_path_buf())) {
        Some(parent) => std::fs::metadata(&parent)
            .map(|pm| pm.dev() != meta.dev() || pm.ino() == meta.ino())
            .unwrap_or(false),
        None => true, // "/" is always a mount point
    };

    StorageHealth { exists: true, is_mountpoint, writable: is_writable(path) }
}

fn is_writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c_path` is a valid NUL-terminated string for the call duration.
    unsafe { libc::access(c_path.as_ptr(), libc::W_OK) == 0 }
}

/// `(device, type)` of the file system mounted on `path`: `("/dev/sda1", "exfat")`.
pub fn mounted_on(path: &Path) -> Option<(String, String)> {
    mounted_in(&std::fs::read_to_string("/proc/mounts").ok()?, path)
}

fn mounted_in(mounts: &str, path: &Path) -> Option<(String, String)> {
    let path = path.to_string_lossy();
    // The last line wins: it hides the ones before
    mounts.lines().rev().find_map(|l| {
        let mut f = l.split(' ');
        let (device, point, kind) = (f.next()?, f.next()?, f.next()?);
        (point == path).then(|| (device.to_string(), kind.to_string()))
    })
}

/// `(total_bytes, available_bytes)` of the filesystem holding `path`.
pub fn disk_usage(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs only writes into the zeroed struct we own.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut st) };
    if rc != 0 {
        return None;
    }
    // Field widths differ between 32 and 64-bit targets.
    #[allow(clippy::unnecessary_cast)]
    let (frsize, blocks, bavail) = (st.f_frsize as u64, st.f_blocks as u64, st.f_bavail as u64);
    Some((blocks * frsize, bavail * frsize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_of_missing_dir() {
        let h = storage_health(Path::new("/definitely/not/here"));
        assert!(!h.exists && !h.writable && !h.is_mountpoint);
    }

    #[test]
    fn health_of_plain_dir_is_not_a_mountpoint() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("capture");
        std::fs::create_dir(&sub).unwrap();
        let h = storage_health(&sub);
        assert!(h.exists);
        assert!(h.writable);
        assert!(!h.is_mountpoint, "a plain folder must not be reported as a mounted USB drive");
    }

    #[test]
    fn root_is_a_mountpoint() {
        assert!(storage_health(Path::new("/")).is_mountpoint);
    }

    #[test]
    fn mount_table_is_read() {
        let t = "/dev/sda1 /mnt/capture exfat rw 0 0\n/dev/sdb2 /mnt/sauvegarde ntfs3 rw 0 0\n";
        assert_eq!(mounted_in(t, Path::new("/mnt/sauvegarde")), Some(("/dev/sdb2".into(), "ntfs3".into())));
        assert_eq!(mounted_in(t, Path::new("/mnt")), None);
    }

    #[test]
    fn disk_usage_works() {
        let (total, avail) = disk_usage(Path::new("/")).unwrap();
        assert!(total > 0 && avail <= total);
        assert!(disk_usage(Path::new("/nope/nope")).is_none());
    }

    #[tokio::test]
    async fn run_reports_failure_and_timeout() {
        assert!(run("true", &[], Duration::from_secs(5)).await.is_ok());
        assert!(run("false", &[], Duration::from_secs(5)).await.is_err());
        assert!(run("does-not-exist-aurion", &[], Duration::from_secs(5)).await.is_err());
        let err = run("sleep", &["5"], Duration::from_millis(200)).await.unwrap_err();
        assert!(err.contains("délai"));
    }

    #[tokio::test]
    async fn run_passes_stdin() {
        let out = run_with_stdin("cat", &[], Some("secret"), Duration::from_secs(5)).await.unwrap();
        assert_eq!(out.trim(), "secret");
    }
}

/// Hardware clock (RTC) of the board, if any.
///
/// - Raspberry Pi 5: built-in RTC (keeps time while the board is powered,
///   even halted; with its optional battery, also when unplugged) and wake-up
///   alarm: the board can power itself on in the evening.
/// - Raspberry Pi 4: no RTC; an I2C module (DS3231) gives the time but
///   cannot switch the board on.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RtcInfo {
    /// Time kept by the RTC (Unix seconds), when it looks valid (≥ 2024).
    pub epoch: Option<i64>,
    /// The board can be woken up by the RTC alarm (Raspberry Pi 5).
    pub wake_capable: bool,
}

pub fn rtc_info() -> RtcInfo {
    rtc_info_at(Path::new("/sys/class/rtc/rtc0"), &model_file())
}

/// Board model given by the kernel. `AURION_MODEL_FILE` (set by root in the
/// systemd unit) lets the virtual test bench play a Raspberry Pi 5.
pub fn model_file() -> std::path::PathBuf {
    std::env::var_os("AURION_MODEL_FILE").map(Into::into).unwrap_or_else(|| "/proc/device-tree/model".into())
}

pub fn rtc_info_at(rtc: &Path, model: &Path) -> RtcInfo {
    let epoch = std::fs::read_to_string(rtc.join("since_epoch"))
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|e| *e >= 1_704_067_200); // 2024-01-01: an unset RTC reads 1970
    let is_pi5 = std::fs::read(model)
        .map(|m| String::from_utf8_lossy(&m).contains("Raspberry Pi 5"))
        .unwrap_or(false);
    RtcInfo { epoch, wake_capable: is_pi5 && rtc.join("wakealarm").exists() }
}

#[cfg(test)]
mod rtc_tests {
    use super::*;

    #[test]
    fn rtc_detection() {
        let d = tempfile::tempdir().unwrap();
        let rtc = d.path().join("rtc0");
        let model = d.path().join("model");
        assert_eq!(rtc_info_at(&rtc, &model), RtcInfo::default(), "Pi 4 without module");
        std::fs::create_dir_all(&rtc).unwrap();
        std::fs::write(rtc.join("since_epoch"), "86400\n").unwrap();
        assert_eq!(rtc_info_at(&rtc, &model).epoch, None, "unset RTC (1970) is ignored");
        std::fs::write(rtc.join("since_epoch"), "1768500000\n").unwrap();
        std::fs::write(rtc.join("wakealarm"), "").unwrap();
        std::fs::write(&model, "Raspberry Pi 4 Model B Rev 1.4\0").unwrap();
        assert_eq!(rtc_info_at(&rtc, &model), RtcInfo { epoch: Some(1_768_500_000), wake_capable: false }, "DS3231 on a Pi 4");
        std::fs::write(&model, "Raspberry Pi 5 Model B Rev 1.0\0").unwrap();
        assert!(rtc_info_at(&rtc, &model).wake_capable);
    }
}

/// A USB disk plugged into the Pi (whole device, e.g. `sda`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct UsbDisk {
    pub name: String,
    pub size_bytes: u64,
    pub model: String,
}

/// USB disks seen by the kernel. Only `sdX` devices whose sysfs path goes
/// through a USB controller: never the SD card (`mmcblk`) nor an NVMe drive.
pub fn usb_disks() -> Vec<UsbDisk> {
    usb_disks_at(Path::new("/sys/block"))
}

pub fn usb_disks_at(sys_block: &Path) -> Vec<UsbDisk> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(sys_block) else { return out };
    for e in rd.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().to_string();
        let valid = name.len() == 3 && name.starts_with("sd") && name.as_bytes()[2].is_ascii_lowercase();
        if !valid {
            continue;
        }
        let real = std::fs::canonicalize(e.path()).unwrap_or_default();
        if !real.to_string_lossy().contains("/usb") {
            continue;
        }
        let read = |f: &str| std::fs::read_to_string(e.path().join(f)).map(|s| s.trim().to_string()).unwrap_or_default();
        let sectors: u64 = read("size").parse().unwrap_or(0);
        let model = format!("{} {}", read("device/vendor"), read("device/model")).trim().to_string();
        out.push(UsbDisk { name, size_bytes: sectors * 512, model });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Seconds since the board was powered on (boot timing in Diagnostics).
pub fn uptime_secs() -> Option<f64> {
    std::fs::read_to_string("/proc/uptime").ok()?.split_whitespace().next()?.parse().ok()
}

#[cfg(test)]
mod usb_tests {
    use super::*;

    #[test]
    fn only_usb_disks_are_listed() {
        let d = tempfile::tempdir().unwrap();
        let devices = d.path().join("devices");
        let block = d.path().join("block");
        std::fs::create_dir_all(&block).unwrap();
        let mk = |name: &str, path: &str, sectors: &str, model: &str| {
            let dev = devices.join(path).join(name);
            std::fs::create_dir_all(dev.join("device")).unwrap();
            std::fs::write(dev.join("size"), sectors).unwrap();
            std::fs::write(dev.join("device/vendor"), "SanDisk ").unwrap();
            std::fs::write(dev.join("device/model"), model).unwrap();
            std::os::unix::fs::symlink(&dev, block.join(name)).unwrap();
        };
        mk("sda", "platform/usb2/2-1/host0/block", "250069680\n", "Ultra");
        mk("sdb", "platform/ata/host1/block", "100\n", "SATA");        // not USB
        mk("mmcblk0", "platform/mmc/block", "100\n", "SD");            // SD card
        let disks = usb_disks_at(&block);
        assert_eq!(disks, vec![UsbDisk { name: "sda".into(), size_bytes: 250069680 * 512, model: "SanDisk Ultra".into() }]);
    }
}
