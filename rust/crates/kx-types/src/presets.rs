//! Slicing presets (`GET /api/v2/presets`).

use serde::{Deserialize, Serialize};

/// The default process preset (README §2, scope item 31).
pub const DEFAULT_PROCESS_PRESET: &str = "Balanced Fast 0.20 @Kobra X";

/// openapi `PresetCatalog`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetCatalog {
    /// Changes with the content of `presets/` (12 hex characters).
    pub revision: String,
    /// For example `Anycubic Kobra X 0.4 nozzle`.
    pub printer: String,
    /// Always [`DEFAULT_PROCESS_PRESET`].
    pub default_process: String,
    pub process: Vec<ProcessPreset>,
    pub filament: Vec<FilamentPreset>,
}

/// `PresetCatalog.process[]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessPreset {
    /// For example `Balanced Fast 0.20 @Kobra X`.
    pub id: String,
    pub layer_height_mm: f64,
    pub is_default: bool,
}

/// `PresetCatalog.filament[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilamentPreset {
    /// For example `Anycubic PLA KX`.
    pub id: String,
    pub material_family: String,
}
