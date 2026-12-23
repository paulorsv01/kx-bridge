//! Kobra X LAN protocol (docs/rewrite/protocol.md): MQTT 3.1.1 over mutual
//! TLS on port 9883, HTTP on port 18910 (credentials and G-code upload), and
//! the HTTP-FLV camera through ffmpeg.
//!
//! Implements [`kx_core::ports::PrinterLink`] ([`KobraLink`]) and
//! [`kx_core::ports::Camera`] ([`FfmpegCamera`]). Scope items 1-11, 27-28
//! and 61-70.
//!
//! Safety rule: nothing in this crate's tests talks to a real printer. Tests
//! run against a fake broker and a fake HTTP 18910 server on loopback.

pub mod camera;
pub mod config;
mod correlate;
mod credentials;
mod jpeg;
pub mod link;
mod session;
mod tls;
mod upload;
mod wire;

pub use camera::FfmpegCamera;
pub use config::{CameraConfig, MqttCredentials, ProtoConfig, ServerCertPin};
pub use link::KobraLink;

/// Configuration or startup failure. A printer that is offline is not an
/// error: the supervisor keeps retrying and reports it through the link status.
#[derive(Debug, thiserror::Error)]
pub enum ProtoError {
    #[error("client certificate or key {path}: {reason}")]
    ClientIdentity { path: std::path::PathBuf, reason: String },
    #[error("invalid configuration: {0}")]
    Config(String),
}
