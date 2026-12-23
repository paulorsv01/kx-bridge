//! [`Slicer`]: server-side slicing. kx-slicer implements it with the pinned
//! OrcaSlicer CLI and the presets under `presets/` (docs/rewrite/jobs.md §5,
//! scope items 30-32).

use std::path::PathBuf;
use std::time::Duration;

use kx_types::{ColorHex, FileKind, PresetCatalog, SlicerInfo, job_error_code};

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

    /// Slices one plate of a model into G-code under `request.work_dir`.
    ///
    /// Runs as a child process with a 10 min timeout and no network.
    /// Dropping the returned future must kill the child (`kill_on_drop`):
    /// that is how kx-core cancels a slice when a job is discarded.
    /// Single-material in v1 (decision D4): `filament_presets` has one entry.
    fn slice(&self, request: SliceRequest) -> BoxFuture<'_, Result<SliceOutput, SliceError>>;
}

/// Input of [`Slicer::slice`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceRequest {
    /// The stored model file.
    pub model_path: PathBuf,
    /// `model_3mf` or `model_stl`.
    pub kind: FileKind,
    /// 1-based 3MF plate (1 for STL).
    pub plate: u32,
    /// A process preset id from [`Slicer::presets`], for example
    /// `Balanced Fast 0.20 @Kobra X`.
    pub process_preset: String,
    /// One filament preset id per paint (jobs.md §4, "Slicing uses the mapping").
    pub filament_presets: Vec<String>,
    /// The colour of each paint, written into the G-code so the printer's
    /// screen and later slot checks show the real spool.
    pub filament_colors: Vec<Option<ColorHex>>,
    /// An empty directory the slicer may write into; kx-core deletes it.
    pub work_dir: PathBuf,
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
