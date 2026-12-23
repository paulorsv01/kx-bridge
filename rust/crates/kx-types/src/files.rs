//! Stored files (`/api/v2/files`) and their metadata.

use serde::{Deserialize, Serialize};

use crate::{ColorHex, FileId, Timestamp};

string_enum! {
    /// openapi `FileKind`. The extension decides it (.gcode, .3mf, .stl;
    /// case-insensitive).
    pub enum FileKind {
        Gcode = "gcode",
        Model3mf = "model_3mf",
        ModelStl = "model_stl",
    }
}

impl FileKind {
    /// The kind for an upload name, or `None` for an unsupported extension
    /// (`415 unsupported_file_type`, scope item 22). `.gcode.3mf` and
    /// `.bgcode` are rejected in v1 (decision D7).
    pub fn from_filename(filename: &str) -> Option<Self> {
        let lower = filename.to_ascii_lowercase();
        if lower.ends_with(".gcode.3mf") {
            None
        } else if lower.ends_with(".gcode") {
            Some(Self::Gcode)
        } else if lower.ends_with(".3mf") {
            Some(Self::Model3mf)
        } else if lower.ends_with(".stl") {
            Some(Self::ModelStl)
        } else {
            None
        }
    }

    pub const fn is_model(self) -> bool {
        matches!(self, Self::Model3mf | Self::ModelStl)
    }
}

/// openapi `StoredFile`. Content-addressed: `id` is the SHA-256 of the bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredFile {
    pub id: FileId,
    pub kind: FileKind,
    /// Display name. Untrusted text; escape before rendering.
    pub filename: String,
    pub size_bytes: u64,
    pub uploaded_at: Timestamp,
    pub has_thumbnail: bool,
    pub metadata: FileMetadata,
}

/// `StoredFile.metadata`: `GcodeMetadata` or `ModelMetadata`, told apart by
/// their `type` field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum FileMetadata {
    #[serde(rename = "gcode")]
    Gcode(GcodeMetadata),
    #[serde(rename = "model")]
    Model(ModelMetadata),
}

/// openapi `GcodeMetadata` (without its `type` tag, see [`FileMetadata`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GcodeMetadata {
    /// From `; printer_model =`. Another model is a warning before print.
    pub printer_model: Option<String>,
    /// From `; print_settings_id =`.
    pub process_preset: Option<String>,
    pub estimated_duration_s: Option<u64>,
    pub layer_height_mm: Option<f64>,
    pub first_layer_height_mm: Option<f64>,
    pub layer_count: Option<u32>,
    /// One entry per filament channel (T-number) in the G-code.
    pub paints: Vec<Paint>,
    pub total_grams: Option<f64>,
    /// Object names for skip (from G-code labels when present).
    pub objects: Vec<String>,
}

/// openapi `ModelMetadata` (without its `type` tag, see [`FileMetadata`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelMetadata {
    /// Plates in a 3MF project; 1 for STL.
    pub plates: u32,
    /// Filament channels the 3MF assigns. Empty for STL.
    pub paints: Vec<Paint>,
}

/// openapi `Paint`: one filament channel (G-code tool `T<n>`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paint {
    /// G-code tool number, 0-based. Not a slot index.
    pub paint_index: u32,
    pub material: Option<String>,
    pub color: Option<ColorHex>,
    pub used: bool,
    pub grams: Option<f64>,
}

/// Query of `GET /api/v2/files` (`listFiles`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<FileKind>,
    /// Case-insensitive substring match on filename.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    /// 1..200, default 50.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_token: Option<String>,
}

/// Response of `listFiles`, newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesPage {
    pub files: Vec<StoredFile>,
    pub next_page_token: Option<String>,
}
