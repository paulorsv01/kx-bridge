//! Domain core of the KX-Bridge.
//!
//! Owns every fact the bridge reports (rust/README.md, "Who owns which
//! fact"): the printer state snapshot, jobs and their transitions, the event
//! log, the file store, preferences, slot mapping and the update check.
//!
//! Boundaries, defined here and implemented by the other crates:
//! - [`ports`]: traits kx-core consumes ([`ports::PrinterLink`],
//!   [`ports::Camera`], [`ports::Slicer`], [`ports::Clock`]).
//! - [`api`]: the trait kx-core offers to the HTTP layer ([`api::CoreApi`],
//!   held as [`api::CoreHandle`]).
//! - [`store`]: SQLite storage for jobs and events. Internal.
//!
//! Contract: `api/openapi.yaml`, `api/events.md`, `docs/{jobs,protocol,update}.md`.

pub mod api;
mod domain;
mod events;
mod gcode;
mod live;
mod mapping;
pub mod material;
pub mod mesh;
mod model;
mod phase;
pub mod picture;
pub mod ports;
mod profiles;
mod service;
pub mod store;
mod toolpath;
mod update;

use std::path::PathBuf;
use std::sync::Arc;

pub use api::{CoreApi, CoreError, CoreHandle, CoreResult, Surface};
use kx_types::{InstallMode, SettingsSource};

/// Static configuration of the core, built by the binary (kx-server's
/// `main.rs`) from the configuration file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreConfig {
    /// SQLite database, file store and staging live here.
    pub data_dir: PathBuf,
    pub version: String,
    pub install_mode: InstallMode,
    pub settings_source: SettingsSource,
    /// Printer host and MQTT port, for `SystemInfo.printer` only.
    pub printer_host: String,
    pub mqtt_port: u16,
    pub model_id: String,
    /// Full device id; only its last 4 characters are ever reported.
    pub device_id: String,
    /// Port the UI listener serves on, for the `print/start` `url`
    /// (protocol.md §8.4 rule 7).
    pub ui_port: u16,
    /// For the update check; `None` gives `no_token`.
    pub github_token: Option<GithubToken>,
}

/// A read-only GitHub token and what it reads besides the bridge's releases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubToken {
    pub value: String,
    /// `owner/repository` where a pull request may bring a new version to the
    /// server (docs/update.md §3).
    pub deploy_repository: Option<String>,
}

/// The boundary implementations the core runs against.
#[derive(Clone)]
pub struct CoreDeps {
    pub link: Arc<dyn ports::PrinterLink>,
    pub camera: Arc<dyn ports::Camera>,
    pub slicer: Arc<dyn ports::Slicer>,
    pub clock: Arc<dyn ports::Clock>,
}

/// Failure to start the core (database, data directory).
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("data directory {path}: {source}")]
    DataDir { path: PathBuf, source: std::io::Error },
    #[error(transparent)]
    Store(#[from] store::StoreError),
}

/// Opens the store, reconciles active jobs (jobs.md §6), spawns the state owner on the current tokio runtime and
/// returns the handle.
pub async fn start(config: CoreConfig, deps: CoreDeps) -> Result<CoreHandle, StartError> {
    Ok(Arc::new(service::start(config, deps).await?))
}
