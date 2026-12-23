//! [`Camera`]: the local camera pipeline. kx-proto implements it with one
//! ffmpeg child per printer connection (protocol.md §9, scope items 61-70).

use std::time::Duration;

use bytes::Bytes;
use kx_types::{CameraStatus, CaptureState};
use tokio::sync::{broadcast, watch};

use super::BoxFuture;

/// The camera actor's handle.
///
/// Design rules (protocol.md §9): one actor owns the URL, the ffmpeg child
/// and the subscribers; one printer connection with two outputs (full
/// resolution JPEG at 2 fps for snapshots, 640 px MJPEG at 15 fps for the
/// stream, decision D13); explicit staleness; idle stop after 60 s.
pub trait Camera: Send + Sync + 'static {
    /// Feeds `info/report data.urls.rtspUrl` on every report, verbatim. The
    /// camera applies scope item 61: an empty value keeps the old URL; a
    /// change between two non-empty URLs restarts the pipeline.
    fn set_source(&self, url: &str);

    /// Records what kx-core knows about the printer pushing video
    /// (`requested` after `video/startCapture`, `confirmed` on a msgid reply
    /// or the first frame, `stopped`). Reported in [`CameraStatus::capture`].
    fn set_capture_state(&self, state: CaptureState);

    /// Current status. Never contains the stream URL or its token.
    fn status(&self) -> CameraStatus;

    /// Latest full-resolution JPEG no older than `max_age`. Starts the
    /// pipeline if needed and waits up to 5 s for the first frame. A stale
    /// frame is an error, never a success (scope item 68).
    fn snapshot(&self, max_age: Duration) -> BoxFuture<'_, Result<Snapshot, CameraUnavailable>>;

    /// Subscribes to the MJPEG stream (one JPEG per message). Resolves only
    /// after the first frame, within 5 s, so the HTTP layer can still answer
    /// 503 before committing headers (scope item 65). A slow subscriber
    /// lags and drops frames; it never blocks the producer (item 66).
    fn stream(&self) -> BoxFuture<'_, Result<broadcast::Receiver<Bytes>, CameraUnavailable>>;

    /// Restarts the pipeline now, cancelling any backoff (scope item 63).
    /// Sends nothing to the printer.
    fn reset(&self) -> CameraStatus;

    /// Count of frames decoded since start. kx-core waits for a change after
    /// `video/startCapture` to confirm the capture (openapi `setCameraCapture`).
    fn frames(&self) -> watch::Receiver<u64>;
}

/// A JPEG frame and its age when handed out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub jpeg: Bytes,
    pub age: Duration,
}

/// `503 camera_unavailable`, with the status for the problem body's `camera`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("camera unavailable: {reason}")]
pub struct CameraUnavailable {
    pub reason: String,
    pub status: CameraStatus,
}
