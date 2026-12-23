//! Printer state (`GET /api/v2/printer`), filament slots and printer storage.

use serde::{Deserialize, Serialize};

use crate::{ColorHex, ErrorId, FileId, JobId, LinkReason, LinkStatus, PrinterPhase, Timestamp};

/// The printer model string the contract fixes (`PrinterState.printer.model`).
pub const PRINTER_MODEL: &str = "Anycubic Kobra X";

/// openapi `PrinterState`: the snapshot owned by the bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrinterState {
    pub link: Link,
    pub printer: PrinterInfo,
    /// The job that owns the current print, including observed prints.
    pub active_job_id: Option<JobId>,
    /// `None` when no print is active.
    pub progress: Option<PrintProgress>,
    pub temperatures: Temperatures,
    pub fan: Fan,
    pub light: Light,
    pub speed_mode: SpeedModeState,
    pub filament: FilamentState,
    /// From `buried/report`; `None` until the first print after startup.
    pub storage: Option<StorageUsage>,
    /// Set while paused with a printer-supplied reason.
    pub pause: Option<PauseReason>,
    pub updated_at: Timestamp,
}

/// openapi `Link`: connectivity, modelled apart from the print phase
/// (README decision C1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub status: LinkStatus,
    /// `None` while online.
    pub reason: Option<LinkReason>,
    pub since: Timestamp,
    pub message: Option<String>,
}

/// `PrinterState.printer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrinterInfo {
    pub name: String,
    /// Always [`PRINTER_MODEL`].
    pub model: String,
    pub firmware_version: Option<String>,
    pub phase: PrinterPhase,
    /// Last raw state string, for diagnostics only. Clients must not branch on it.
    pub raw_state: Option<String>,
    /// Raw sub-step while `phase` is `preparing`. Never produces events.
    pub preparation_step: Option<String>,
}

/// `PrinterState.progress`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrintProgress {
    /// 0..1, frozen during preparation steps (upstream issue 102).
    pub fraction: f64,
    pub layer: Option<u32>,
    pub total_layers: Option<u32>,
    /// Printer `print_time` (minutes on the wire) in seconds.
    pub elapsed_s: Option<u64>,
    /// Printer `remain_time` (minutes on the wire) in seconds.
    pub remaining_s: Option<u64>,
    pub slicer_estimate_s: Option<u64>,
    /// `first_layer_height + (layer - 1) * layer_height`; the printer reports no Z.
    pub z_mm_estimated: Option<f64>,
}

/// `PrinterState.temperatures`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Temperatures {
    pub nozzle: Heater,
    pub bed: Heater,
}

/// openapi `Heater`, in °C.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Heater {
    pub current: Option<f64>,
    pub target: Option<f64>,
}

/// `PrinterState.fan`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fan {
    pub part_cooling_percent: Option<u8>,
}

/// `PrinterState.light`. `on` and `brightness_percent` come only from
/// `light/report`; `requested` is the last command, kept apart so the state
/// is never written optimistically (scope item 20).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Light {
    pub on: Option<bool>,
    pub brightness_percent: Option<u8>,
    pub requested: Option<LightRequested>,
}

/// `PrinterState.light.requested`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightRequested {
    pub on: bool,
    pub brightness_percent: u8,
    pub at: Timestamp,
}

string_enum! {
    /// openapi `SpeedMode`. Wire values: 1 quiet, 2 normal, 3 sport.
    pub enum SpeedMode {
        Quiet = "quiet",
        Normal = "normal",
        Sport = "sport",
    }
}

impl SpeedMode {
    /// The MQTT `print_speed_mode` value.
    pub const fn wire_value(self) -> u8 {
        match self {
            Self::Quiet => 1,
            Self::Normal => 2,
            Self::Sport => 3,
        }
    }

    pub const fn from_wire_value(value: i64) -> Option<Self> {
        match value {
            1 => Some(Self::Quiet),
            2 => Some(Self::Normal),
            3 => Some(Self::Sport),
            _ => None,
        }
    }
}

/// `PrinterState.speed_mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeedModeState {
    pub mode: Option<SpeedMode>,
    /// Wire value: 1 quiet, 2 normal, 3 sport.
    pub raw: Option<i64>,
}

string_enum! {
    /// openapi `FilamentMode`: topology from the multiColorBox box ids. The
    /// live Kobra X reports `toolhead` (box id -1).
    pub enum FilamentMode {
        Toolhead = "toolhead",
        AceDirect = "ace_direct",
        AceHub = "ace_hub",
    }
}

/// `PrinterState.filament`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilamentState {
    pub mode: FilamentMode,
    pub active_slot: Option<u8>,
    pub slots: Vec<FilamentSlot>,
}

string_enum! {
    /// `FilamentSlot.status`.
    pub enum SlotStatus {
        /// Raw status 5, the only value upstream understands.
        Loaded = "loaded",
        Empty = "empty",
        Unknown = "unknown",
    }
}

string_enum! {
    /// `FilamentSlot.activity`.
    pub enum SlotActivity {
        Idle = "idle",
        Loading = "loading",
        Unloading = "unloading",
    }
}

string_enum! {
    /// `FilamentSlot.profile.source`.
    pub enum SlotProfileSource {
        UserOverride = "user_override",
        RfidMatch = "rfid_match",
        Generic = "generic",
    }
}

/// openapi `FilamentSlot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilamentSlot {
    /// Global slot index 0..3; equals `ams_index` for `print/start` in toolhead mode.
    pub index: u8,
    pub status: SlotStatus,
    pub raw_status: Option<i64>,
    /// Printer-reported type, verbatim (may be a combined RFID string).
    pub material: Option<String>,
    /// Normalized family, for example `PLA`.
    pub material_family: Option<String>,
    pub color: Option<ColorHex>,
    pub sku: Option<String>,
    pub remaining_percent: Option<i64>,
    pub spool_weight_g: Option<i64>,
    pub profile: Option<SlotProfile>,
    pub activity: SlotActivity,
    /// Loaded in the toolhead right now.
    pub is_active: bool,
}

/// `FilamentSlot.profile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotProfile {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub source: SlotProfileSource,
}

/// `PrinterState.storage`, from `buried/report`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StorageUsage {
    pub total_bytes: u64,
    pub used_bytes: u64,
}

/// `PrinterState.pause`. `message` is untrusted printer text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PauseReason {
    pub printer_code: Option<i64>,
    pub message: String,
    pub help_url: Option<String>,
    /// The raised `printer.error` for this pause.
    pub error_id: ErrorId,
}

/// Response of `GET /api/v2/filament/slots` (`listFilamentSlots`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilamentSlots {
    pub mode: FilamentMode,
    /// Slot loaded in the toolhead, `None` if none.
    pub active_slot: Option<u8>,
    /// Ordered by index.
    pub slots: Vec<FilamentSlot>,
    pub observed_at: Timestamp,
}

/// openapi `PrinterStorageFile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrinterStorageFile {
    pub filename: String,
    pub size_bytes: u64,
    pub modified_at: Timestamp,
    /// Matching stored file when the bridge knows it.
    pub file_id: Option<FileId>,
}

/// Response of `GET /api/v2/printer/storage` (`listPrinterStorage`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrinterStorage {
    pub files: Vec<PrinterStorageFile>,
    pub total_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
}
