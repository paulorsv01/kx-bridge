//! [`FfmpegCamera`]: the camera actor (protocol.md §9, scope items 61-70).
//!
//! One task owns the source URL and the only ffmpeg child, so a second
//! pipeline cannot exist by construction. Everything else talks to it through
//! [`Shared`]: consumers register demand and wait on channels.
//!
//! The child decodes the printer's stream once and writes two MJPEG outputs:
//! the 640 px stream on stdout, and full-resolution snapshots on **fd 0**,
//! one end of a socket pair. ffmpeg accepts `pipe:0` as an output, and stdin
//! is the only other descriptor `std` can pass to a child without `unsafe`.

use std::io;
use std::os::fd::OwnedFd;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use bytes::Bytes;
use kx_core::ports::{BoxFuture, Camera, CameraUnavailable, Snapshot};
use kx_types::{CameraStatus, CaptureState, PipelineState, Timestamp};
use tokio::io::{AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, BufReader};
use tokio::net::UnixStream;
use tokio::process::{Child, ChildStderr};
use tokio::sync::{Notify, broadcast, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout_at};

use crate::CameraConfig;
use crate::jpeg::JpegFramer;

const SPAWN_RETRY: Duration = Duration::from_secs(3);
const CLEAN_EXIT_RETRY: Duration = Duration::from_secs(2);
const MAX_RETRY: Duration = Duration::from_secs(60);
/// Frames a slow stream subscriber may lag behind before it drops some.
const STREAM_BUFFER: usize = 8;

/// Handle to the camera actor, which stops (and kills ffmpeg) on drop.
pub struct FfmpegCamera {
    shared: Arc<Shared>,
    first_frame_timeout: Duration,
    actor: JoinHandle<()>,
}

impl Drop for FfmpegCamera {
    fn drop(&mut self) {
        self.actor.abort();
    }
}

struct Shared {
    state: Mutex<State>,
    /// Wakes the actor after a source change, a reset or new demand.
    wake: Notify,
    snapshot: watch::Sender<Option<Frame>>,
    stream: broadcast::Sender<Bytes>,
    frames: watch::Sender<u64>,
}

#[derive(Clone)]
struct Frame {
    jpeg: Bytes,
    at: Instant,
}

struct State {
    url: Option<String>,
    /// Bumped when the running pipeline must be replaced (URL change, reset).
    generation: u64,
    /// Last snapshot request. Stream subscribers are counted by the channel.
    last_demand: Option<Instant>,
    capture: CaptureState,
    pipeline: PipelineState,
    last_error: Option<String>,
    retry_at: Option<Timestamp>,
}

impl FfmpegCamera {
    /// Spawns the actor on the current runtime. ffmpeg starts on demand.
    pub fn start(config: CameraConfig) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                url: None,
                generation: 0,
                last_demand: None,
                capture: CaptureState::Unknown,
                pipeline: PipelineState::Idle,
                last_error: None,
                retry_at: None,
            }),
            wake: Notify::new(),
            snapshot: watch::Sender::new(None),
            stream: broadcast::Sender::new(STREAM_BUFFER),
            frames: watch::Sender::new(0),
        });
        let first_frame_timeout = config.first_frame_timeout;
        let actor = tokio::spawn(run_actor(shared.clone(), config));
        Self { shared, first_frame_timeout, actor }
    }

    fn unavailable(&self, reason: impl Into<String>) -> CameraUnavailable {
        CameraUnavailable { reason: reason.into(), status: self.shared.status() }
    }

    fn require_source(&self) -> Result<(), CameraUnavailable> {
        if self.shared.state().url.is_none() {
            return Err(self.unavailable("the printer has not reported a camera URL"));
        }
        Ok(())
    }

    async fn fresh_snapshot(&self, max_age: Duration) -> Result<Snapshot, CameraUnavailable> {
        self.require_source()?;
        self.shared.demand();
        let deadline = Instant::now() + self.first_frame_timeout;
        let mut latest = self.shared.snapshot.subscribe();
        loop {
            if let Some(frame) = latest.borrow_and_update().clone() {
                let age = frame.at.elapsed();
                if age <= max_age {
                    return Ok(Snapshot { jpeg: frame.jpeg, age });
                }
            }
            if !matches!(timeout_at(deadline, latest.changed()).await, Ok(Ok(()))) {
                return Err(self.unavailable("no fresh frame from the printer"));
            }
        }
    }

    async fn open_stream(&self) -> Result<broadcast::Receiver<Bytes>, CameraUnavailable> {
        self.require_source()?;
        let stream = self.shared.stream.subscribe();
        let mut first = self.shared.stream.subscribe();
        self.shared.demand();
        let deadline = Instant::now() + self.first_frame_timeout;
        match timeout_at(deadline, first.recv()).await {
            Ok(Ok(_) | Err(broadcast::error::RecvError::Lagged(_))) => Ok(stream),
            _ => Err(self.unavailable("no frame from the printer")),
        }
    }
}

impl Camera for FfmpegCamera {
    fn set_source(&self, url: &str) {
        let url = url.trim();
        if url.is_empty() {
            return;
        }
        {
            let mut state = self.shared.state();
            if state.url.as_deref() == Some(url) {
                return;
            }
            if state.url.replace(url.to_owned()).is_some() {
                state.generation += 1;
                self.shared.snapshot.send_replace(None);
            }
        }
        self.shared.wake.notify_one();
    }

    fn set_capture_state(&self, capture: CaptureState) {
        self.shared.state().capture = capture;
    }

    fn status(&self) -> CameraStatus {
        self.shared.status()
    }

    fn snapshot(&self, max_age: Duration) -> BoxFuture<'_, Result<Snapshot, CameraUnavailable>> {
        Box::pin(self.fresh_snapshot(max_age))
    }

    fn stream(&self) -> BoxFuture<'_, Result<broadcast::Receiver<Bytes>, CameraUnavailable>> {
        Box::pin(self.open_stream())
    }

    fn reset(&self) -> CameraStatus {
        self.shared.state().generation += 1;
        self.shared.snapshot.send_replace(None);
        self.shared.wake.notify_one();
        self.shared.status()
    }

    fn frames(&self) -> watch::Receiver<u64> {
        self.shared.frames.subscribe()
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("camera state lock")
    }

    fn demand(&self) {
        self.state().last_demand = Some(Instant::now());
        self.wake.notify_one();
    }

    fn status(&self) -> CameraStatus {
        let age = self.snapshot.borrow().as_ref().map(|f| f.at.elapsed());
        let state = self.state();
        CameraStatus {
            source_known: state.url.is_some(),
            capture: state.capture,
            pipeline: state.pipeline,
            frame_age_ms: age.map(|a| u64::try_from(a.as_millis()).unwrap_or(u64::MAX)),
            last_error: state.last_error.clone(),
            retry_at: state.retry_at,
        }
    }

    fn set_pipeline(&self, pipeline: PipelineState) {
        let mut state = self.state();
        state.pipeline = pipeline;
        state.retry_at = None;
    }

    /// When the current demand runs out, or `None` without any.
    fn demand_until(&self, idle_stop: Duration) -> Option<Instant> {
        let now = Instant::now();
        if self.stream.receiver_count() > 0 {
            self.state().last_demand = Some(now);
        }
        self.state().last_demand.map(|at| at + idle_stop).filter(|until| *until > now)
    }

    fn generation(&self) -> u64 {
        self.state().generation
    }
}

/// How one ffmpeg run ended.
enum Ended {
    /// A reset or URL change; start over at once.
    Replaced,
    /// Nobody has watched for `idle_stop`.
    Idle,
    /// ffmpeg exited.
    Exited { clean: bool, error: String },
}

async fn run_actor(shared: Arc<Shared>, config: CameraConfig) {
    let mut failures = 0;
    loop {
        let source = shared.state().url.clone();
        let (Some(url), Some(_)) = (source, shared.demand_until(config.idle_stop)) else {
            shared.wake.notified().await;
            continue;
        };
        let generation = shared.generation();
        let (delay, error) = match spawn(&config, &url) {
            Ok(pipeline) => {
                shared.set_pipeline(PipelineState::Starting);
                let frames_before = *shared.frames.borrow();
                let ended = watch_pipeline(&shared, pipeline, &url, generation, config.idle_stop).await;
                if *shared.frames.borrow() != frames_before {
                    failures = 0;
                }
                match ended {
                    Ended::Replaced => {
                        failures = 0;
                        continue;
                    }
                    Ended::Idle => {
                        shared.set_pipeline(PipelineState::Idle);
                        continue;
                    }
                    Ended::Exited { clean: true, error } => (CLEAN_EXIT_RETRY, error),
                    Ended::Exited { clean: false, error } => {
                        failures += 1;
                        (MAX_RETRY.min(Duration::from_secs(2 << failures.min(5))), error)
                    }
                }
            }
            Err(e) => (SPAWN_RETRY, format!("cannot start ffmpeg: {e}")),
        };
        tracing::warn!(%error, retry_in = ?delay, "camera pipeline down");
        {
            let mut state = shared.state();
            // A reset during the exit must not be delayed.
            if state.generation != generation {
                continue;
            }
            state.pipeline = PipelineState::Backoff;
            state.last_error = Some(error);
            state.retry_at = Some(Timestamp::from_datetime(std::time::SystemTime::now().into()).saturating_add(delay));
        }
        let retry = sleep(delay);
        tokio::pin!(retry);
        // New demand wakes the actor too; only a new generation cuts the wait.
        while shared.generation() == generation {
            tokio::select! {
                () = &mut retry => break,
                () = shared.wake.notified() => {}
            }
        }
    }
}

struct Pipeline {
    child: Child,
    stream: tokio::process::ChildStdout,
    snapshots: UnixStream,
    stderr: ChildStderr,
}

fn spawn(config: &CameraConfig, url: &str) -> io::Result<Pipeline> {
    let (ours, theirs) = std::os::unix::net::UnixStream::pair()?;
    ours.set_nonblocking(true)?;
    let mut child = tokio::process::Command::new(&config.ffmpeg_path)
        .args(["-hide_banner", "-nostdin", "-loglevel", "warning"])
        .args(input_args(url))
        .args(["-i", url])
        .args(["-map", "0:v:0", "-vf", "fps=15,scale=640:-2"])
        .args(MJPEG_ARGS)
        .arg("pipe:1")
        .args(["-map", "0:v:0", "-vf", "fps=2"])
        .args(MJPEG_ARGS)
        .arg("pipe:0")
        .stdin(Stdio::from(OwnedFd::from(theirs)))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let stream = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    Ok(Pipeline { child, stream, snapshots: UnixStream::from_std(ours)?, stderr })
}

const MJPEG_ARGS: [&str; 8] = ["-f", "image2pipe", "-c:v", "mjpeg", "-q:v", "3", "-flush_packets", "1"];

fn input_args(url: &str) -> Vec<&'static str> {
    // A rebooted printer leaves the connection open and silent; without
    // `-timeout` (microseconds) ffmpeg would wait forever.
    let mut args = vec!["-fflags", "nobuffer", "-flags", "low_delay", "-timeout", "10000000"];
    if url.to_ascii_lowercase().starts_with("rtsp://") {
        args.extend(["-probesize", "32", "-analyzeduration", "0", "-rtsp_transport", "tcp"]);
    } else {
        // The FLV source sometimes jumps its timestamps by days, which stalls
        // ffmpeg's pacing after 15-30 minutes.
        args.extend(["-use_wallclock_as_timestamps", "1", "-probesize", "500000", "-analyzeduration", "500000"]);
    }
    args
}

async fn watch_pipeline(shared: &Shared, pipeline: Pipeline, url: &str, generation: u64, idle_stop: Duration) -> Ended {
    let Pipeline { mut child, stream, snapshots, stderr } = pipeline;
    let ended = {
        let on_stream = |jpeg: Bytes| {
            let _ = shared.stream.send(jpeg);
        };
        let on_snapshot = |jpeg: Bytes| {
            {
                let mut state = shared.state();
                state.pipeline = PipelineState::Running;
                state.last_error = None;
            }
            shared.frames.send_modify(|n| *n += 1);
            shared.snapshot.send_replace(Some(Frame { jpeg, at: Instant::now() }));
        };
        let output = async { tokio::join!(read_frames(stream, on_stream), read_frames(snapshots, on_snapshot)) };
        tokio::pin!(output);
        let last_line = Mutex::new(None);
        let log = drain_stderr(stderr, url, &last_line);
        tokio::pin!(log);
        let mut log_open = true;
        loop {
            let check_idle = shared.demand_until(idle_stop);
            let Some(idle_at) = check_idle else { break Ended::Idle };
            tokio::select! {
                _ = &mut output => {
                    // Both outputs closed: ffmpeg is exiting.
                    if log_open {
                        let _ = tokio::time::timeout(Duration::from_secs(1), &mut log).await;
                    }
                    let status = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
                    let clean = matches!(&status, Ok(Ok(s)) if s.success());
                    let detail = last_line.lock().expect("stderr line lock").take();
                    let error = detail.unwrap_or_else(|| match status {
                        Ok(Ok(status)) => format!("ffmpeg ended ({status})"),
                        _ => "ffmpeg closed its outputs".into(),
                    });
                    break Ended::Exited { clean, error };
                }
                () = &mut log, if log_open => log_open = false,
                () = shared.wake.notified() => {
                    if shared.generation() != generation {
                        break Ended::Replaced;
                    }
                }
                // Subscribers may leave without waking us, so look again soon.
                () = tokio::time::sleep_until(idle_at.min(Instant::now() + Duration::from_secs(1))) => {}
            }
        }
    };
    // Reaps the child as well (scope item 64).
    let _ = child.kill().await;
    ended
}

async fn read_frames(mut source: impl AsyncRead + Unpin, mut on_frame: impl FnMut(Bytes)) {
    let mut framer = JpegFramer::default();
    let mut chunk = vec![0; 64 * 1024];
    while let Ok(read @ 1..) = source.read(&mut chunk).await {
        framer.push(&chunk[..read]);
        while let Some(frame) = framer.next_frame() {
            on_frame(frame);
        }
    }
}

/// Reads stderr to the end so ffmpeg never blocks on it, keeping the last
/// line. The URL carries a session token, so it is cut from every line.
async fn drain_stderr(stderr: ChildStderr, url: &str, last_line: &Mutex<Option<String>>) {
    let mut lines = BufReader::new(stderr).split(b'\n');
    let mut logged = 0;
    while let Ok(Some(line)) = lines.next_segment().await {
        let line = redact(String::from_utf8_lossy(&line).trim(), url);
        if line.is_empty() {
            continue;
        }
        if logged < 20 {
            tracing::debug!(%line, "ffmpeg");
            logged += 1;
        }
        *last_line.lock().expect("stderr line lock") = Some(line);
    }
}

fn redact(line: &str, url: &str) -> String {
    let line = line.replace(url, "<camera>");
    match url.rsplit('/').next() {
        Some(token) if token.len() >= 4 => line.replace(token, "<token>"),
        _ => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `CameraStatus.last_error` is public (decision C9): no URL, no token.
    #[test]
    fn stderr_lines_lose_the_url_and_its_token() {
        let url = "http://10.0.0.2:18088/live/abcdef";
        assert_eq!(
            redact("[http] http://10.0.0.2:18088/live/abcdef: Connection refused", url),
            "[http] <camera>: Connection refused"
        );
        assert_eq!(redact("GET /live/abcdef failed", url), "GET /live/<token> failed");
    }
}
