//! ZWO camera kept open during the photos of the night (`aurion-asi serve`):
//! the next exposure runs while Aurion develops and saves the photo before.
//!
//! One line per request, one line of JSON per answer. The program ends at the
//! first failure: the next photo starts a new one, which also reconnects a
//! camera plugged back in.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// Time left to the program to close the camera properly.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(3);

/// One photo to take.
#[derive(Debug, Clone)]
pub struct Request<'a> {
    pub exposure_us: u64,
    /// `rpicam-still` gain (×1 = ISO 100).
    pub gain: f64,
    pub out: &'a Path,
    /// Also measure the black level.
    pub bias: bool,
    /// A photo taken ahead is thrown away when it is older than this.
    pub max_age: Duration,
}

struct Running {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

/// The program, started by the first photo.
#[derive(Default)]
pub struct ZwoSession(Option<Running>);

impl ZwoSession {
    fn start() -> Result<Running, String> {
        let program = crate::camera::asi_program();
        let missing = |e: String| format!("asi: program missing: {}: {}", program.display(), e);
        let mut child = Command::new(&program)
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| missing(e.to_string()))?;
        let stdin = child.stdin.take().ok_or_else(|| missing("stdin".into()))?;
        let stdout = BufReader::new(child.stdout.take().ok_or_else(|| missing("stdout".into()))?);
        Ok(Running { child, stdin, stdout })
    }

    /// Take a photo and start the next one with the same settings. Returns
    /// the report of `aurion-asi` (JSON). `timeout` covers everything.
    pub async fn shoot(&mut self, request: &Request<'_>, timeout: Duration) -> Result<String, String> {
        // The program leaves the camera after a minute without a request
        if self.0.as_mut().is_some_and(|r| !matches!(r.child.try_wait(), Ok(None))) {
            self.0 = None;
        }
        let mut running = match self.0.take() {
            Some(r) => r,
            None => Self::start()?,
        };
        let mut line = format!(
            "--exposure-us {} --gain {} --max-age-ms {} --next --out {}",
            request.exposure_us,
            crate::cli::zwo_still::zwo_gain(request.gain),
            request.max_age.as_millis(),
            request.out.display()
        );
        if request.bias {
            line.push_str(" --bias");
        }
        line.push('\n');
        // On a timeout `running` is dropped: the stuck program is killed
        let answer = tokio::time::timeout(timeout, async {
            // A program that has just failed no longer reads: its message says why
            let _ = running.stdin.write_all(line.as_bytes()).await;
            let mut report = String::new();
            let _ = running.stdout.read_line(&mut report).await;
            if report.ends_with('\n') {
                return Ok((report, running));
            }
            let mut text = String::new();
            if let Some(mut e) = running.child.stderr.take() {
                let _ = e.read_to_string(&mut text).await;
            }
            let status = running.child.wait().await.map(|s| s.to_string()).unwrap_or_default();
            Err(if text.trim().is_empty() { format!("asi: library stopped: {}", status) } else { text.trim().to_string() })
        })
        .await
        .map_err(|_| format!("asi: exposure timeout ({} s)", timeout.as_secs()))?;
        let (report, running) = answer?;
        self.0 = Some(running);
        Ok(report)
    }

    /// Stop the exposure in progress and close the camera, for another
    /// program to use it.
    pub async fn close(&mut self) {
        if let Some(Running { mut child, stdin, .. }) = self.0.take() {
            drop(stdin);
            let _ = tokio::time::timeout(CLOSE_TIMEOUT, child.wait()).await;
        }
    }
}
