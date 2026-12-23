//! Jobs (`/api/v2/jobs`): the job row, slicing result, slot mapping and the
//! request bodies of the job operations. Lifecycle: docs/rewrite/jobs.md.

use serde::{Deserialize, Serialize};

use crate::{ColorHex, FileId, JobError, JobId, JobOrigin, JobStatus, Paint, Timestamp};

/// openapi `Job`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub id: JobId,
    pub origin: JobOrigin,
    pub status: JobStatus,
    pub name: String,
    pub file_id: Option<FileId>,
    pub printer_filename: Option<String>,
    pub process_preset: Option<String>,
    pub slot_mapping: Option<SlotMapping>,
    pub slice: Option<SliceResult>,
    pub confirmation: Option<Confirmation>,
    /// `taskid` from `print/report`, once confirmed.
    pub printer_task_id: Option<String>,
    pub progress: Option<JobProgress>,
    pub created_at: Timestamp,
    pub started_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
    pub error: Option<JobError>,
    /// Most recent recoverable error (for example a failed upload).
    pub last_error: Option<JobError>,
    /// Links an observed job to the job whose start timed out, or a lost job
    /// to its successor.
    pub related_job_id: Option<JobId>,
}

impl Job {
    /// At most one job is active at a time (jobs.md §2 rule 2): `starting`,
    /// `preparing`, `printing`, `paused`, or `sending` toward a print (with
    /// a confirmation).
    pub fn is_active(&self) -> bool {
        self.status.is_on_printer() || (self.status == JobStatus::Sending && self.confirmation.is_some())
    }
}

string_enum! {
    /// How the human confirmed that the bed is clear (`Job.confirmation.confirmed_via`).
    pub enum ConfirmedVia {
        UiDialog = "ui_dialog",
        McpElicitation = "mcp_elicitation",
        McpReview = "mcp_review",
        /// An OrcaSlicer Print click (decision D6). Never accepted in a request body.
        OrcaClick = "orca_click",
    }
}

string_enum! {
    /// The `confirmed_via` values a `PrintRequest` may carry. `orca_click` is
    /// absent on purpose (jobs.md §3).
    pub enum ConfirmationChannel {
        UiDialog = "ui_dialog",
        McpElicitation = "mcp_elicitation",
        McpReview = "mcp_review",
    }
}

impl From<ConfirmationChannel> for ConfirmedVia {
    fn from(value: ConfirmationChannel) -> Self {
        match value {
            ConfirmationChannel::UiDialog => Self::UiDialog,
            ConfirmationChannel::McpElicitation => Self::McpElicitation,
            ConfirmationChannel::McpReview => Self::McpReview,
        }
    }
}

/// `Job.confirmation`: the stored audit record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Confirmation {
    pub bed_clear: bool,
    pub plate_in_place: bool,
    pub confirmed_via: ConfirmedVia,
    pub confirmed_at: Timestamp,
}

/// `Job.progress`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobProgress {
    pub fraction: f64,
    pub layer: Option<u32>,
    pub total_layers: Option<u32>,
    pub remaining_s: Option<u64>,
}

string_enum! {
    /// `SlotMapping.status`.
    pub enum SlotMappingStatus {
        /// Every used paint has exactly one best slot.
        Resolved = "resolved",
        /// Several slots fit equally; candidates are listed.
        Ambiguous = "ambiguous",
        /// No loaded slot of that family, or no colour within tolerance.
        Unsatisfiable = "unsatisfiable",
    }
}

string_enum! {
    /// `SlotMapping.entries[].resolution` (the schema's `null` is `Option::None`).
    pub enum SlotResolution {
        Explicit = "explicit",
        OnlyMatch = "only_match",
        BestColor = "best_color",
        /// OrcaSlicer upload: paint N -> slot N (jobs.md §4).
        Positional = "positional",
    }
}

/// openapi `SlotMapping`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotMapping {
    pub status: SlotMappingStatus,
    pub entries: Vec<SlotMappingEntry>,
    /// `observed_at` of the slot data used. Re-validated at print time.
    pub resolved_against: Option<Timestamp>,
}

/// `SlotMapping.entries[]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotMappingEntry {
    pub paint_index: u32,
    pub requested: MaterialRequest,
    pub slot_index: Option<u8>,
    pub resolution: Option<SlotResolution>,
    /// CIEDE2000 distance between requested and slot colour.
    pub delta_e: Option<f64>,
    /// Slot indices that fit, best first.
    pub candidates: Vec<u8>,
}

/// openapi `MaterialRequest`: a material named by type (and optionally
/// colour), not by slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialRequest {
    /// Filament channel; omitted means channel 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paint_index: Option<u32>,
    /// Family or variant as the user names it (PLA, PLA Matte, PETG).
    pub material: String,
    /// Desired colour; `None` (absent or `null`) means any colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<ColorHex>,
    /// Explicit slot 0..3, which bypasses resolution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_index: Option<u8>,
}

/// openapi `SliceResult`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliceResult {
    pub slice_id: String,
    /// The produced G-code, stored like any upload (with `paint_info`).
    pub gcode_file_id: FileId,
    pub process_preset: Option<String>,
    pub filament_presets: Vec<String>,
    pub presets_revision: Option<String>,
    pub slicer_version: Option<String>,
    /// From `; estimated printing time (normal mode) =`.
    pub estimated_duration_s: Option<u64>,
    /// From `; total filament used [g] =`.
    pub total_grams: Option<f64>,
    pub paints: Vec<Paint>,
    pub layer_count: Option<u32>,
    pub layer_height_mm: Option<f64>,
    pub sliced_at: Timestamp,
    /// For example "G-code was sliced for a different printer".
    pub warnings: Vec<String>,
}

/// openapi `JobCreate`: body of `POST /api/v2/jobs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobCreate {
    pub file_id: FileId,
    /// Defaults to the file name without extension.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Defaults to `preferences.default_process_preset`. Ignored for G-code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_preset: Option<String>,
    /// 3MF plate to slice, 1-based; see [`JobCreate::plate`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plate: Option<u32>,
    /// Required for models (`minItems: 1`). For G-code, defaults to the
    /// materials declared in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub materials: Option<Vec<MaterialRequest>>,
}

impl JobCreate {
    /// The plate, with the contract default 1.
    pub fn plate(&self) -> u32 {
        self.plate.unwrap_or(1)
    }
}

/// openapi `PrintRequest`: body of `POST /api/v2/jobs/{id}/print`.
///
/// Deliberately loose on the confirmation, like the schema: a missing
/// confirmation or a missing/false flag must reach the handler so it can
/// answer `422 confirmation_required` before any field error (printJob rule 1).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrintRequest {
    /// Required when `job.slice` is non-null and equal to its `slice_id`;
    /// absent when `job.slice` is null.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slice_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmation: Option<PrintConfirmation>,
    /// Explicit paint -> slot mapping. Required when `job.slot_mapping.status`
    /// is not `resolved`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_mapping: Option<Vec<PaintSlot>>,
    /// Defaults to `preferences.auto_leveling`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_leveling: Option<bool>,
    /// Object skip is deferred (decision D5): a non-empty list answers
    /// `422 validation_failed` in v1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_objects: Option<Vec<String>>,
}

/// `PrintRequest.confirmation`, loose on purpose (see [`PrintRequest`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrintConfirmation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bed_clear: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plate_in_place: Option<bool>,
    /// Kept as text so an unknown or misplaced value (for example
    /// `orca_click`) is judged by the handler after rule 1; see
    /// [`PrintConfirmation::channel`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_via: Option<String>,
}

impl PrintConfirmation {
    /// Both flags are present and `true` (printJob rule 1).
    pub fn is_confirmed(&self) -> bool {
        self.bed_clear == Some(true) && self.plate_in_place == Some(true)
    }

    /// The channel, or `None` when absent or not a request channel.
    pub fn channel(&self) -> Option<ConfirmationChannel> {
        self.confirmed_via.as_deref()?.parse().ok()
    }
}

/// `PrintRequest.slot_mapping[]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaintSlot {
    pub paint_index: u32,
    /// 0..3.
    pub slot_index: u8,
}

/// Body of `POST /api/v2/jobs/{id}/cancel`. `confirm` must be `true`
/// (`const: true`); the handler answers `422 validation_failed` otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelRequest {
    pub confirm: bool,
}

/// Optional body of `POST /api/v2/jobs/{id}/discard`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscardRequest {
    #[serde(default)]
    pub delete_from_printer: bool,
}

string_enum! {
    /// `listJobs` `state` filter.
    pub enum JobListState {
        /// Any non-terminal status.
        Active = "active",
        /// Terminal statuses (history).
        Ended = "ended",
        All = "all",
    }
}

/// Query of `GET /api/v2/jobs` (`listJobs`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobsQuery {
    /// Default `all`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<JobListState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<JobStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<JobOrigin>,
    /// 1..200, default 50.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_token: Option<String>,
}

/// Response of `listJobs`, newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobsPage {
    pub jobs: Vec<Job>,
    pub next_page_token: Option<String>,
}
