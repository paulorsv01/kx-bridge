//! [`Slicer`]: server-side slicing. kx-slicer implements it with the pinned
//! OrcaSlicer CLI and the presets under `presets/` (docs/rewrite/jobs.md §5,
//! scope items 30-32).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use kx_types::{
    ColorHex, FileId, FileKind, PresetCatalog, Scene, Settings, SettingsCatalog, SlicerInfo, job_error_code,
};

use super::BoxFuture;

/// The slicer boundary.
///
/// The split: kx-slicer runs the CLI and owns the presets; kx-core stores the
/// produced G-code (injecting `paint_info` before hashing), parses its header
/// into `SliceResult`, and owns the job transitions.
pub trait Slicer: Send + Sync + 'static {
    /// Name, pinned version and availability, for `SystemInfo.slicer`.
    fn info(&self) -> SlicerInfo;

    /// The preset catalogue for `GET /api/v2/presets`. Its `default_process`
    /// is `kx_types::DEFAULT_PROCESS_PRESET`.
    fn presets(&self) -> PresetCatalog;

    /// The settings a job may change, for `GET /api/v2/presets/settings`.
    fn settings(&self) -> Arc<SettingsCatalog>;

    /// Slices one plate of a model into G-code under `request.work_dir`.
    ///
    /// Runs as a child process with a 10 min timeout and no network.
    /// Dropping the returned future must kill the child (`kill_on_drop`):
    /// that is how kx-core cancels a slice when a job is discarded.
    fn slice(&self, request: SliceRequest) -> BoxFuture<'_, Result<SliceOutput, SliceError>>;
}

/// Input of [`Slicer::slice`].
#[derive(Debug, Clone, PartialEq)]
pub struct SliceRequest {
    pub source: SliceSource,
    /// A process preset id from [`Slicer::presets`], for example
    /// `Balanced Fast 0.20 @Kobra X`.
    pub process_preset: String,
    /// Changes to it, already checked against [`Slicer::settings`].
    pub process_settings: Settings,
    /// By paint index (jobs.md §4, "Slicing uses the mapping").
    pub filaments: Vec<SliceFilament>,
    /// An empty directory the slicer may write into; kx-core deletes it.
    pub work_dir: PathBuf,
}

/// What to slice.
#[derive(Debug, Clone, PartialEq)]
pub enum SliceSource {
    /// One plate of a model as it comes, with one filament.
    File {
        path: PathBuf,
        kind: FileKind,
        /// 1-based 3MF plate (1 for STL).
        plate: u32,
    },
    /// A plate laid out by hand, and the files its parts come from.
    Scene { scene: Scene, files: HashMap<FileId, (PathBuf, FileKind)> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceFilament {
    /// A filament preset id.
    pub preset: String,
    /// Written into the G-code so the printer's screen and later slot checks
    /// show the real spool.
    pub color: Option<ColorHex>,
    pub settings: Settings,
}

/// Output of [`Slicer::slice`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceOutput {
    /// The produced G-code, inside `work_dir`. kx-core moves it into the store.
    pub gcode_path: PathBuf,
    /// The plate's picture as PNG, larger than the one in the G-code.
    pub preview: Option<Vec<u8>>,
    pub slicer_version: Option<String>,
    pub presets_revision: Option<String>,
    pub warnings: Vec<String>,
}

/// Errors of [`Slicer::slice`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SliceError {
    /// The pinned CLI is missing or broken (`503 slicer_unavailable`).
    #[error("slicer unavailable: {0}")]
    Unavailable(String),
    #[error("unknown preset {0:?}")]
    UnknownPreset(String),
    #[error("model rejected by the slicer: {0}")]
    ModelInvalid(String),
    /// Non-zero exit or no G-code. `stderr_tail` is the last 2 KB, for the
    /// job log only (never in an event).
    #[error("slicer failed (exit {exit_code:?})")]
    Failed { exit_code: Option<i32>, stderr_tail: String },
    #[error("slicer timed out after {0:?}")]
    Timeout(Duration),
}

impl SliceError {
    /// The `JobError.code` of the resulting `slice_failed` job (jobs.md §5).
    /// `Unavailable` and `UnknownPreset` are answered before a job slices.
    pub fn job_error_code(&self) -> &'static str {
        match self {
            Self::ModelInvalid(_) => job_error_code::MODEL_INVALID,
            Self::Timeout(_) => job_error_code::SLICER_TIMEOUT,
            Self::Unavailable(_) | Self::UnknownPreset(_) | Self::Failed { .. } => job_error_code::SLICER_FAILED,
        }
    }
}
