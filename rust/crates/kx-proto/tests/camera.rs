//! [`FfmpegCamera`] with a scripted ffmpeg, plus one test with the real one.

use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use kx_core::ports::Camera;
use kx_proto::{CameraConfig, FfmpegCamera};
use kx_types::PipelineState;
use tokio::time::{sleep, timeout};

const URL: &str = "http://127.0.0.1:18088/live/secret-token";

/// A shell script in ffmpeg's place. Every run appends its arguments to
/// `runs`; `frame` prints one JPEG-shaped frame.
struct FakeFfmpeg {
    dir: tempfile::TempDir,
}

impl FakeFfmpeg {
    fn new(body: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let script = format!(
            "#!/bin/sh\necho \"$$ $*\" >> '{}'\nframe() {{ printf '\\377\\330%s\\377\\331' \"$1\"; }}\n{body}\n",
            dir.path().join("runs").display()
        );
        let path = dir.path().join("ffmpeg");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { dir }
    }

    fn camera(&self, idle_stop: Duration) -> FfmpegCamera {
        FfmpegCamera::start(CameraConfig {
            ffmpeg_path: self.dir.path().join("ffmpeg"),
            idle_stop,
            first_frame_timeout: Duration::from_secs(3),
        })
    }

    fn runs(&self) -> Vec<String> {
        let log: PathBuf = self.dir.path().join("runs");
        std::fs::read_to_string(log).unwrap_or_default().lines().map(str::to_owned).collect()
    }
}

/// Frames on both outputs, forever.
const STEADY: &str = "while :; do frame stream; frame full >&0; sleep 0.05; done";
const MINUTE: Duration = Duration::from_secs(60);

async fn eventually(what: &str, mut condition: impl FnMut() -> bool) {
    let started = Instant::now();
    while !condition() {
        assert!(started.elapsed() < Duration::from_secs(5), "timed out: {what}");
        sleep(Duration::from_millis(20)).await;
    }
}

fn is_running(pid: &str) -> bool {
    let output = std::process::Command::new("ps").args(["-o", "stat=", "-p", pid]).output().unwrap();
    !output.stdout.is_empty()
}

/// Scope items 62 and 70: any mix of consumers shares one ffmpeg with one input.
#[tokio::test]
async fn all_consumers_share_one_printer_connection() {
    let ffmpeg = FakeFfmpeg::new(STEADY);
    let camera = ffmpeg.camera(MINUTE);
    camera.set_source(URL);
    let shots = futures::future::join_all((0..8).map(|_| camera.snapshot(MINUTE)));
    let (shots, stream) = tokio::join!(shots, camera.stream());
    for shot in shots {
        assert_eq!(&shot.unwrap().jpeg[2..6], b"full", "snapshots are full resolution");
    }
    assert_eq!(&stream.unwrap().recv().await.unwrap()[2..8], b"stream");
    let runs = ffmpeg.runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].matches(" -i ").count(), 1);
    assert_eq!(camera.status().pipeline, PipelineState::Running);
}

/// Scope item 61: empty and repeated URLs change nothing; a new one restarts
/// ffmpeg with it.
#[tokio::test]
async fn only_a_new_url_restarts_the_pipeline() {
    let ffmpeg = FakeFfmpeg::new(STEADY);
    let camera = ffmpeg.camera(MINUTE);
    camera.set_source(URL);
    camera.snapshot(MINUTE).await.unwrap();
    camera.set_source("");
    camera.set_source(URL);
    camera.set_source("http://127.0.0.1:18088/live/rotated");
    assert_eq!(camera.status().frame_age_ms, None, "the old printer session's frame is gone");
    camera.snapshot(MINUTE).await.unwrap();
    let runs = ffmpeg.runs();
    assert_eq!(runs.len(), 2);
    assert!(runs[1].contains("/live/rotated"));
}

/// Scope items 63 and 64: a failure backs off, a reset retries at once, and
/// no child is left behind. The public error never shows the token (C9).
#[tokio::test]
async fn reset_cuts_the_backoff_and_children_are_reaped() {
    let ffmpeg = FakeFfmpeg::new("echo \"$* failed\" >&2; exit 1");
    let camera = ffmpeg.camera(MINUTE);
    camera.set_source(URL);
    let error = camera.snapshot(MINUTE).await.unwrap_err();
    assert_eq!(error.status.pipeline, PipelineState::Backoff);
    assert!(error.status.retry_at.is_some());
    let shown = error.status.last_error.unwrap();
    assert!(shown.contains("failed") && !shown.contains("secret-token"), "{shown}");
    assert_eq!(ffmpeg.runs().len(), 1, "still waiting for the retry");
    camera.reset();
    eventually("a respawn after the reset", || ffmpeg.runs().len() == 2).await;
    for run in ffmpeg.runs() {
        let pid = run.split(' ').next().unwrap().to_owned();
        eventually("the child is reaped", || !is_running(&pid)).await;
    }
}

/// Scope items 65 and 68: silence is an error within the timeout, and an old
/// frame is never served as a fresh one.
#[tokio::test]
async fn silence_and_stale_frames_are_errors() {
    let ffmpeg = FakeFfmpeg::new("frame full >&0; exec sleep 60");
    let camera = ffmpeg.camera(MINUTE);
    assert!(camera.snapshot(MINUTE).await.is_err(), "no source yet");
    camera.set_source(URL);
    assert!(camera.snapshot(MINUTE).await.is_ok());
    sleep(Duration::from_millis(50)).await;
    let started = Instant::now();
    let (stale, stream) = tokio::join!(camera.snapshot(Duration::from_millis(10)), camera.stream());
    assert!(stale.is_err() && stream.is_err());
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// Scope item 66: a subscriber that never reads does not stop the others.
#[tokio::test]
async fn a_stuck_subscriber_does_not_block_the_producer() {
    let ffmpeg = FakeFfmpeg::new(STEADY);
    let camera = ffmpeg.camera(MINUTE);
    camera.set_source(URL);
    let _stuck = camera.stream().await.unwrap();
    let mut frames = camera.frames();
    let target = *frames.borrow() + 40;
    timeout(Duration::from_secs(10), frames.wait_for(|n| *n >= target)).await.expect("frames keep coming").unwrap();
}

/// Scope item 69: ffmpeg stops once nobody watches, and starts again on demand.
#[tokio::test]
async fn ffmpeg_stops_after_the_last_consumer() {
    let ffmpeg = FakeFfmpeg::new(STEADY);
    let camera = ffmpeg.camera(Duration::from_millis(300));
    camera.set_source(URL);
    let stream = camera.stream().await.unwrap();
    sleep(Duration::from_millis(1500)).await;
    assert_eq!(camera.status().pipeline, PipelineState::Running, "a subscriber keeps it alive");
    drop(stream);
    eventually("idle", || camera.status().pipeline == PipelineState::Idle).await;
    let pid = ffmpeg.runs()[0].split(' ').next().unwrap().to_owned();
    eventually("ffmpeg is gone", || !is_running(&pid)).await;
    camera.snapshot(MINUTE).await.unwrap();
    eventually("a new run", || ffmpeg.runs().len() == 2).await;
}

/// The real ffmpeg accepts our arguments and writes both outputs, including
/// the one on fd 0. Skipped where ffmpeg is not installed.
#[tokio::test]
async fn the_real_ffmpeg_writes_both_outputs() {
    let Ok(found) = std::process::Command::new("ffmpeg").arg("-version").output() else {
        eprintln!("skipped: ffmpeg is not installed");
        return;
    };
    assert!(found.status.success());
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("clip.flv");
    let made = std::process::Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=1280x720:rate=15:duration=4",
            "-c:v",
            "flv",
            "-g",
            "15",
        ])
        .arg(&video)
        .status()
        .unwrap();
    assert!(made.success());
    let clip = std::fs::read(&video).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut request = [0; 1024];
            let _ = socket.read(&mut request).await;
            let _ =
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: video/x-flv\r\nConnection: close\r\n\r\n").await;
            // In real time, like the printer: the timestamps are the wall clock.
            for part in clip.chunks(clip.len() / 80) {
                if socket.write_all(part).await.is_err() {
                    break;
                }
                sleep(Duration::from_millis(50)).await;
            }
        }
    });
    let camera = FfmpegCamera::start(CameraConfig {
        ffmpeg_path: "ffmpeg".into(),
        idle_stop: MINUTE,
        first_frame_timeout: Duration::from_secs(10),
    });
    camera.set_source(&format!("http://{address}/live/token"));
    let (shot, stream) = tokio::join!(camera.snapshot(MINUTE), camera.stream());
    let shot = shot.unwrap().jpeg;
    // The snapshot takes longer than the stream buffer holds; lagging is fine.
    let mut stream = stream.unwrap();
    let frame = loop {
        match stream.recv().await {
            Ok(frame) => break frame,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            Err(closed) => panic!("{closed}"),
        }
    };
    assert_eq!((jpeg_size(&shot), jpeg_size(&frame)), ((1280, 720), (640, 360)));
}

/// Width and height from the first SOF segment.
fn jpeg_size(jpeg: &[u8]) -> (u16, u16) {
    let mut at = 2;
    loop {
        let (marker, length) = (jpeg[at + 1], u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]));
        if matches!(marker, 0xC0..=0xC2) {
            let number = |i: usize| u16::from_be_bytes([jpeg[i], jpeg[i + 1]]);
            return (number(at + 7), number(at + 5));
        }
        at += 2 + usize::from(length);
    }
}
