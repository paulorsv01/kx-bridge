//! [`CoreApi`]: everything the HTTP surfaces (kx-server) may ask of the core.
//!
//! One method per contract operation (openapi
//! `operationId` in each doc) plus the two Moonraker entry points. The HTTP
//! layer owns routing, auth, listeners, JSON/problem encoding, multipart
//! parsing, SSE/WebSocket framing and the Moonraker response shapes; every
//! rule about printers, jobs, files and events lives behind this trait.
//!
//! Errors are [`CoreError`], which carries the contract's problem code, so the
//! HTTP status comes from one table (`ProblemCode::http_status`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use kx_types::{
    CameraStatus, CancelRequest, CommandAccepted, DiscardRequest, EventsPage, EventsQuery, FanRequest, FeedDirection,
    FieldError, FilamentProfiles, FilamentProfilesQuery, FilamentSlot, FilamentSlots, FileId, FilesPage, FilesQuery,
    Health, Job, JobCreate, JobId, JobOrigin, JobsPage, JobsQuery, LightRequest, Preferences, PreferencesPatch,
    PresetCatalog, PrintRequest, PrinterState, PrinterStorage, Problem, ProblemCode, ProfileImport, SettingsCatalog,
    SlotUpdate, SpeedModeRequest, StoredFile, SystemInfo, TemperaturesRequest, UpdateStatus,
};
use tokio::sync::{broadcast, watch};

use crate::ports::BoxFuture;

/// The handle kx-server holds. Cheap to clone.
pub type CoreHandle = Arc<dyn CoreApi>;

/// Result of a core call.
pub type CoreResult<T> = Result<T, CoreError>;

/// Which surface made a call. The listener decides it, never a request body
/// (docs/rewrite/jobs.md §3a). It sets `Job.origin`, which confirmation
/// channels a print accepts, and which checks a start runs (jobs.md §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Surface {
    /// The UI listener with the `ui` token (also inside OrcaSlicer's Device tab).
    Ui,
    /// The MCP listener (printer-mcp Worker through the Workers VPC service).
    Mcp,
    /// The Moonraker routes (OrcaSlicer).
    Orca,
}

impl Surface {
    pub const fn origin(self) -> JobOrigin {
        match self {
            Self::Ui => JobOrigin::Ui,
            Self::Mcp => JobOrigin::Mcp,
            Self::Orca => JobOrigin::Orca,
        }
    }
}

/// An upload the HTTP layer has already streamed to disk under
/// [`CoreApi::staging_dir`] (same filesystem as the store, so kx-core can
/// rename it into place). The HTTP layer enforces the 1 GiB limit (413)
/// while streaming; kx-core decides the kind from `filename` (415).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedUpload {
    pub path: PathBuf,
    /// The multipart part's filename, or the `filename` field override.
    pub filename: String,
    pub size_bytes: u64,
}

/// Answer of [`CoreApi::upload_file`].
#[derive(Debug, Clone, PartialEq)]
pub struct UploadOutcome {
    pub file: StoredFile,
    /// `false` when identical bytes were already stored (`200` instead of `201`).
    pub created: bool,
}

/// Answer of [`CoreApi::orca_upload`].
#[derive(Debug, Clone, PartialEq)]
pub struct OrcaUpload {
    pub file: StoredFile,
    /// The job in status `sent`, origin `orca` (moonraker-compat §2.5).
    pub job: Job,
}

/// A stored file's bytes on disk, for streaming download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileContent {
    pub path: PathBuf,
    /// Display name for `Content-Disposition` (RFC 5987).
    pub filename: String,
    pub size_bytes: u64,
}

/// A JPEG frame and its age (for `X-Frame-Age-Ms`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraFrame {
    pub jpeg: Bytes,
    pub age: Duration,
}

/// An error with the contract's stable problem code.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{code}: {message}")]
pub struct CoreError {
    pub code: ProblemCode,
    pub message: String,
    pub printer_code: Option<i64>,
    /// For `validation_failed`.
    pub field_errors: Vec<FieldError>,
    /// For `camera_unavailable`.
    pub camera: Option<Box<CameraStatus>>,
}

impl CoreError {
    pub fn new(code: ProblemCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), printer_code: None, field_errors: Vec::new(), camera: None }
    }

    pub fn validation(field_errors: Vec<FieldError>) -> Self {
        Self { field_errors, ..Self::new(ProblemCode::ValidationFailed, "request validation failed") }
    }

    /// The problem body for the v2 API.
    pub fn to_problem(&self) -> Problem {
        let mut problem = Problem::new(self.code, self.message.clone());
        problem.printer_code = self.printer_code;
        problem.errors = self.field_errors.clone();
        problem.camera = self.camera.as_deref().cloned();
        problem
    }
}

/// The core's API for the HTTP surfaces.
pub trait CoreApi: Send + Sync + 'static {
    // ----- system -------------------------------------------------------

    /// `getHealth`. Never fails; the bridge is healthy while the printer is offline.
    fn health(&self) -> Health;

    /// `getSystem`. Never returns credentials.
    fn system_info(&self) -> BoxFuture<'_, CoreResult<SystemInfo>>;

    /// `getUpdateStatus`. Reads the cached check only; never blocks on GitHub.
    fn update_status(&self) -> BoxFuture<'_, CoreResult<UpdateStatus>>;

    /// `checkForUpdate`. At most once per 60 s (`rate_limited` otherwise).
    fn check_for_update(&self) -> BoxFuture<'_, CoreResult<UpdateStatus>>;

    /// `getPreferences`.
    fn preferences(&self) -> BoxFuture<'_, CoreResult<Preferences>>;

    /// `updatePreferences`. Touches only the named fields; applied live.
    fn update_preferences(&self, patch: PreferencesPatch) -> BoxFuture<'_, CoreResult<Preferences>>;

    // ----- printer state and controls -----------------------------------

    /// `getPrinterState`: the current snapshot.
    fn printer_state(&self) -> Arc<PrinterState>;

    /// Every new snapshot. `/api/v2/stream` sends `event: state` from it
    /// (coalesced to 2/s there) and the Moonraker WebSocket derives
    /// `notify_status_update` from it.
    fn subscribe_state(&self) -> watch::Receiver<Arc<PrinterState>>;

    /// `setLight`. `202`; the state changes only on `light/report`.
    fn set_light(&self, request: LightRequest) -> BoxFuture<'_, CoreResult<CommandAccepted>>;

    /// `setFan`.
    fn set_fan(&self, request: FanRequest) -> BoxFuture<'_, CoreResult<CommandAccepted>>;

    /// `setSpeedMode`. `no_active_print` unless a print runs.
    fn set_speed_mode(&self, request: SpeedModeRequest) -> BoxFuture<'_, CoreResult<CommandAccepted>>;

    /// `setTemperatures` (also Moonraker `SET_HEATER_TEMPERATURE`/`M104`/`M140`).
    /// The core picks the wire form by phase (protocol.md §8.3).
    fn set_temperatures(&self, request: TemperaturesRequest) -> BoxFuture<'_, CoreResult<CommandAccepted>>;

    /// `listPrinterStorage`, with `file_id` resolved for known files.
    fn printer_storage(&self) -> BoxFuture<'_, CoreResult<PrinterStorage>>;

    /// `deletePrinterStorageFile`. Refused (`job_conflict`) for an active job's file.
    fn delete_printer_storage_file(&self, printer_filename: String) -> BoxFuture<'_, CoreResult<()>>;

    // ----- camera ---------------------------------------------------------

    /// `getCameraStatus`.
    fn camera_status(&self) -> CameraStatus;

    /// `getCameraSnapshot`. `camera_unavailable` (with `camera`) when stale or absent.
    fn camera_snapshot(&self, max_age: Duration) -> BoxFuture<'_, CoreResult<CameraFrame>>;

    /// `getCameraStream`: one JPEG per message, after the first frame arrived.
    fn camera_stream(&self) -> BoxFuture<'_, CoreResult<broadcast::Receiver<Bytes>>>;

    /// `setCameraCapture`. Start waits up to 8 s for confirmation (`printer_timeout`).
    fn set_camera_capture(&self, enabled: bool) -> BoxFuture<'_, CoreResult<CameraStatus>>;

    /// `resetCamera`.
    fn reset_camera(&self) -> CameraStatus;

    // ----- filament -------------------------------------------------------

    /// `listFilamentSlots`. Also the source of the Moonraker `lane_data`
    /// and `mmu` shapes (served from state, never a per-request MQTT query).
    fn filament_slots(&self) -> FilamentSlots;

    /// `updateFilamentSlot`. Printer-side fields stay pending until reported.
    fn update_filament_slot(&self, slot_index: u8, update: SlotUpdate) -> BoxFuture<'_, CoreResult<FilamentSlot>>;

    /// `feedFilamentSlot`. Refused while a job is active.
    fn feed_filament_slot(
        &self,
        slot_index: u8,
        direction: FeedDirection,
    ) -> BoxFuture<'_, CoreResult<CommandAccepted>>;

    /// `listFilamentProfiles`.
    fn filament_profiles(&self, query: FilamentProfilesQuery) -> BoxFuture<'_, CoreResult<FilamentProfiles>>;

    /// `importFilamentProfiles`: OrcaSlicer JSON or a ZIP of them, staged on disk.
    fn import_filament_profiles(&self, upload: StagedUpload) -> BoxFuture<'_, CoreResult<ProfileImport>>;

    /// `deleteFilamentProfile`. System profiles cannot be deleted.
    fn delete_filament_profile(&self, profile_id: String) -> BoxFuture<'_, CoreResult<()>>;

    // ----- files ----------------------------------------------------------

    /// Directory for [`StagedUpload`]s, on the store's filesystem.
    fn staging_dir(&self) -> PathBuf;

    /// `listFiles`.
    fn list_files(&self, query: FilesQuery) -> BoxFuture<'_, CoreResult<FilesPage>>;

    /// `uploadFile`. Content-addressed; `paint_info` injected before hashing.
    fn upload_file(&self, upload: StagedUpload) -> BoxFuture<'_, CoreResult<UploadOutcome>>;

    /// `getFile`.
    fn get_file(&self, file_id: FileId) -> BoxFuture<'_, CoreResult<StoredFile>>;

    /// `deleteFile`. `job_conflict` while a non-terminal job uses it.
    fn delete_file(&self, file_id: FileId) -> BoxFuture<'_, CoreResult<()>>;

    /// `getFileThumbnail`: PNG bytes.
    fn file_thumbnail(&self, file_id: FileId) -> BoxFuture<'_, CoreResult<Bytes>>;

    /// `downloadFile`.
    fn file_content(&self, file_id: FileId) -> BoxFuture<'_, CoreResult<FileContent>>;

    /// `listPresets`.
    fn presets(&self) -> PresetCatalog;

    /// `getSettings`: what a job may change in them.
    fn settings(&self) -> Arc<SettingsCatalog>;

    /// `getJobRequest`: what a job was created from.
    fn job_request(&self, job_id: JobId) -> BoxFuture<'_, CoreResult<JobCreate>>;

    /// `getFileGeometry`: the meshes of a model.
    fn file_geometry(&self, file_id: FileId) -> BoxFuture<'_, CoreResult<Bytes>>;

    /// `getFileToolpath`: the moves of a G-code file.
    fn file_toolpath(&self, file_id: FileId) -> BoxFuture<'_, CoreResult<Bytes>>;

    // ----- jobs -----------------------------------------------------------

    /// `listJobs`.
    fn list_jobs(&self, query: JobsQuery) -> BoxFuture<'_, CoreResult<JobsPage>>;

    /// `createJob`. Never touches the printer.
    fn create_job(&self, surface: Surface, request: JobCreate) -> BoxFuture<'_, CoreResult<Job>>;

    /// `getJob`.
    fn get_job(&self, job_id: JobId) -> BoxFuture<'_, CoreResult<Job>>;

    /// `getJobPreview`: PNG bytes.
    fn job_preview(&self, job_id: JobId) -> BoxFuture<'_, CoreResult<Bytes>>;

    /// `sendJob`: upload only, never `print/start` (scope item 34).
    fn send_job(&self, surface: Surface, job_id: JobId) -> BoxFuture<'_, CoreResult<Job>>;

    /// `printJob`: the single start function, with the checks of jobs.md §3
    /// for `surface` (scope items 35-36a). Only `Ui` and `Mcp` call it.
    fn print_job(&self, surface: Surface, job_id: JobId, request: PrintRequest) -> BoxFuture<'_, CoreResult<Job>>;

    /// `pauseJob` (also Moonraker `PAUSE`/`M25` on the active job).
    fn pause_job(&self, surface: Surface, job_id: JobId) -> BoxFuture<'_, CoreResult<Job>>;

    /// `resumeJob` (also Moonraker `RESUME`/`M24`).
    fn resume_job(&self, surface: Surface, job_id: JobId) -> BoxFuture<'_, CoreResult<Job>>;

    /// `cancelJob` (also Moonraker `CANCEL_PRINT`/`M524`, with `confirm: true`).
    fn cancel_job(&self, surface: Surface, job_id: JobId, request: CancelRequest) -> BoxFuture<'_, CoreResult<Job>>;

    /// `discardJob`.
    fn discard_job(&self, surface: Surface, job_id: JobId, request: DiscardRequest) -> BoxFuture<'_, CoreResult<Job>>;

    /// The active job, if any (`PrinterState.active_job_id` resolved). Used by
    /// the Moonraker G-code script commands, which name no job.
    fn active_job(&self) -> BoxFuture<'_, CoreResult<Option<Job>>>;

    /// Every job row change, including progress, for the SSE `event: job`.
    /// Not replayed; lagging receivers just miss rows.
    fn subscribe_jobs(&self) -> broadcast::Receiver<Job>;

    // ----- events ---------------------------------------------------------

    /// `listEvents` (api/events.md §3). `invalid_cursor` for a malformed cursor.
    fn events_page(&self, query: EventsQuery) -> BoxFuture<'_, CoreResult<EventsPage>>;

    /// Changes after every append to the event log. `/api/v2/stream` waits on
    /// it and then reads [`CoreApi::events_page`] from its last cursor, so SSE
    /// ids are exactly the log cursors.
    fn subscribe_log(&self) -> watch::Receiver<()>;

    // ----- Moonraker (OrcaSlicer) -----------------------------------------

    /// `POST /server/files/upload`: store, upload to printer storage, wrap in
    /// a `sent` job with origin `orca`. Never starts a print, whatever Orca's
    /// `print` field says (moonraker-compat §2.5, decision C5). `.gcode` only
    /// (`.gcode.3mf` is `unsupported_file_type`, decision D7).
    fn orca_upload(&self, upload: StagedUpload) -> BoxFuture<'_, CoreResult<OrcaUpload>>;

    /// `POST /printer/print/start {"filename"}`: resolve that file's job (not
    /// the last upload) and run the single start function with the Orca
    /// checks; the click is the confirmation (`orca_click`, decision D6).
    fn orca_print_start(&self, printer_filename: String) -> BoxFuture<'_, CoreResult<Job>>;
}
