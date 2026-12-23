//! Camera status and the camera/stream token operations.

use serde::{Deserialize, Serialize};

use crate::Timestamp;

string_enum! {
    /// `CameraStatus.capture`: whether the printer is pushing video.
    pub enum CaptureState {
        Unknown = "unknown",
        Requested = "requested",
        Confirmed = "confirmed",
        Stopped = "stopped",
    }
}

string_enum! {
    /// `CameraStatus.pipeline`: the local ffmpeg pipeline.
    pub enum PipelineState {
        Idle = "idle",
        Starting = "starting",
        Running = "running",
        Backoff = "backoff",
        Failed = "failed",
    }
}

/// openapi `CameraStatus`. Never carries the printer's stream URL or token
/// (README decision C9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraStatus {
    /// The printer has reported a stream URL (`info/report data.urls.rtspUrl`).
    pub source_known: bool,
    pub capture: CaptureState,
    pub pipeline: PipelineState,
    pub frame_age_ms: Option<u64>,
    pub last_error: Option<String>,
    pub retry_at: Option<Timestamp>,
}

/// Body of `POST /api/v2/camera/capture` (`setCameraCapture`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraCaptureRequest {
    pub enabled: bool,
}

string_enum! {
    /// Paths a stream token is valid for.
    pub enum StreamTokenScope {
        /// `/api/v2/camera/*` and the image routes.
        Camera = "camera",
        /// `/api/v2/stream` (EventSource).
        Stream = "stream",
    }
}

/// Optional body of `POST /api/v2/camera/stream-token` (`createStreamToken`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamTokenRequest {
    #[serde(default = "default_scope")]
    pub scope: StreamTokenScope,
}

impl Default for StreamTokenRequest {
    fn default() -> Self {
        Self { scope: default_scope() }
    }
}

fn default_scope() -> StreamTokenScope {
    StreamTokenScope::Camera
}

/// `201` answer of `createStreamToken`. Valid for 5 minutes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamToken {
    pub token: String,
    pub expires_at: Timestamp,
}
