//! Jobs (`/api/v2/jobs`): the job row, slicing result, slot mapping and the
//! request bodies of the job operations. Lifecycle: docs/jobs.md.

use serde::{Deserialize, Serialize};

use crate::{ColorHex, FileId, JobError, JobId, JobOrigin, JobStatus, Paint, Settings, Timestamp};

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
        /// An OrcaSlicer Print click (docs/design.md D6). Never accepted in a
        /// request body.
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// Changes to the process preset, for this job only.
    #[serde(default, skip_serializing_if = "Settings::is_empty")]
    pub process_settings: Settings,
    /// Changes to the filament preset of each material, in their order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filament_settings: Vec<Settings>,
    /// What stands on the plate. Without it, the file as it comes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<Scene>,
}

/// openapi `Scene`: a plate laid out by hand. Its origin is the middle of the
/// plate, in mm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub objects: Vec<SceneObject>,
    /// The front left corner of the prime tower.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prime_tower: Option<[f64; 2]>,
}

/// `Scene.objects[]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneObject {
    pub name: String,
    pub matrix: Matrix,
    /// The `paint_index` of its material.
    #[serde(default)]
    pub paint_index: u32,
    #[serde(default, skip_serializing_if = "Settings::is_empty")]
    pub settings: Settings,
    pub parts: Vec<ScenePart>,
}

/// `Scene.objects[].parts[]`: one mesh of a stored model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenePart {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub file_id: FileId,
    /// Its position in the file's geometry.
    #[serde(default)]
    pub mesh: u32,
    /// Its place inside the object.
    #[serde(default)]
    pub matrix: Matrix,
    #[serde(default)]
    pub kind: PartKind,
    /// Absent means the object's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paint_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Settings::is_empty")]
    pub settings: Settings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub painting: Option<Painting>,
}

/// A 3MF transform: three rows for the axes and one for the position, in mm.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Matrix(pub [f64; 12]);

impl Default for Matrix {
    fn default() -> Self {
        Self([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])
    }
}

impl Matrix {
    pub fn apply(&self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        let m = &self.0;
        std::array::from_fn(|i| x * m[i] + y * m[3 + i] + z * m[6 + i] + m[9 + i])
    }

    /// First `self`, then `outer`.
    pub fn then(&self, outer: &Self) -> Self {
        let mut result = [0.0; 12];
        for row in 0..4 {
            for column in 0..3 {
                let own = &self.0[row * 3..row * 3 + 3];
                result[row * 3 + column] = (0..3).map(|k| own[k] * outer.0[k * 3 + column]).sum::<f64>()
                    + if row == 3 { outer.0[9 + column] } else { 0.0 };
            }
        }
        Self(result)
    }

    /// Finite and not flat, so the model keeps a volume.
    pub fn is_solid(&self) -> bool {
        let m = &self.0;
        let determinant = m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6])
            + m[2] * (m[3] * m[7] - m[4] * m[6]);
        m.iter().all(|n| n.is_finite() && n.abs() < 1e5) && determinant.abs() > 1e-9
    }
}

string_enum! {
    /// `ScenePart.kind`, by OrcaSlicer's names.
    #[derive(Default)]
    pub enum PartKind {
        #[default]
        Normal = "normal_part",
        /// Carved out of the object.
        Negative = "negative_part",
        /// Changes the settings of what lies inside it.
        Modifier = "modifier_part",
        SupportEnforcer = "support_enforcer",
        SupportBlocker = "support_blocker",
    }
}

/// `ScenePart.painting`: marks on the mesh's triangles. A layer that is absent
/// stays as the file has it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Painting {
    /// 1 enforces supports, 2 blocks them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports: Option<Vec<PaintRun>>,
    /// 1 attracts the seam, 2 keeps it away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seam: Option<Vec<PaintRun>>,
    /// The material's `paint_index` plus 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Vec<PaintRun>>,
}

/// `[first triangle, how many, value]`.
pub type PaintRun = [u32; 3];

impl JobCreate {
    /// Everything but the file at its default.
    pub fn new(file_id: FileId) -> Self {
        Self {
            file_id,
            name: None,
            process_preset: None,
            plate: None,
            materials: None,
            process_settings: Settings::new(),
            filament_settings: Vec::new(),
            scene: None,
        }
    }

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
    /// Object skip is not supported (docs/design.md D5): a non-empty list
    /// answers `422 validation_failed`.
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
