//! Printer connection settings. They come from the deployment (Nix) and are
//! read-only at runtime (README decision C10).

use std::path::PathBuf;
use std::time::Duration;

/// Settings of [`crate::KobraLink`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtoConfig {
    /// Printer IPv4 address (protocol.md §1: IPv4 only).
    pub host: String,
    /// MQTT over TLS, 9883 on the Kobra X.
    pub mqtt_port: u16,
    /// HTTP API (`/info`, `/ctrl`, `/gcode_upload`), 18910.
    pub http_port: u16,
    /// Anycubic mode id, `20030` for the Kobra X.
    pub mode_id: String,
    /// Device id for the topics. `None`: fetched with the credentials.
    pub device_id: Option<String>,
    /// MQTT credentials. `None`: derived from `/info` + `/ctrl` at startup
    /// and again once after CONNACK code 5 (protocol.md §3, scope items 9-10).
    pub credentials: Option<MqttCredentials>,
    /// Anycubic Slicer client certificate (PEM), from a Nix secret path.
    /// Never embedded in the binary or committed (decision D2).
    pub client_cert_path: PathBuf,
    /// Its private key (PEM).
    pub client_key_path: PathBuf,
    /// How the self-signed printer certificate is trusted.
    pub server_cert_pin: ServerCertPin,
    /// Poll tick, 3 s (protocol.md §8.1). Not user-editable in v1.
    pub poll_interval: Duration,
}

/// MQTT username and password. Never logged and never returned by any API.
#[derive(Clone, PartialEq, Eq)]
pub struct MqttCredentials {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for MqttCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MqttCredentials").field("username", &"<redacted>").field("password", &"<redacted>").finish()
    }
}

/// Server certificate trust (decision D2). The printer presents a
/// self-signed `O=AnyCubic` certificate; there is no CA to verify against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerCertPin {
    /// Pin the SHA-256 fingerprint of the first certificate seen and store
    /// it in `pin_file`; later connections must present the same one.
    TrustOnFirstUse { pin_file: PathBuf },
    /// A configured SHA-256 fingerprint (64 hex characters), overriding TOFU.
    Fingerprint(String),
}

/// Settings of [`crate::FfmpegCamera`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraConfig {
    /// The pinned ffmpeg binary (from Nix).
    pub ffmpeg_path: PathBuf,
    /// Stop ffmpeg this long after the last consumer, 60 s (scope item 69).
    pub idle_stop: Duration,
    /// Wait for the first frame, 5 s (scope item 65).
    pub first_frame_timeout: Duration,
}
