//! Filament profiles and slot edits (`/api/v2/filament/*`).

use serde::{Deserialize, Serialize};

use crate::{ColorHex, FieldError, Patch};

string_enum! {
    /// `FilamentProfile.source`.
    pub enum ProfileSource {
        System = "system",
        User = "user",
    }
}

/// openapi `FilamentProfile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilamentProfile {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub material_family: String,
    pub source: ProfileSource,
    pub nozzle_temp: Option<i64>,
    pub bed_temp: Option<i64>,
}

/// Query of `GET /api/v2/filament/profiles` (`listFilamentProfiles`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilamentProfilesQuery {
    /// Material family, for example `PLA`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ProfileSource>,
}

/// Response of `listFilamentProfiles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilamentProfiles {
    pub profiles: Vec<FilamentProfile>,
}

/// `201` answer of `POST /api/v2/filament/profiles` (`importFilamentProfiles`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileImport {
    pub imported: Vec<FilamentProfile>,
    /// Per-file warnings, for example a non-unique `filament_id`.
    pub warnings: Vec<String>,
}

/// Merge-patch body of `PATCH /api/v2/filament/slots/{slot_index}`
/// (`updateFilamentSlot`). `material`/`color` go to the printer;
/// `profile_id` is a bridge-side override (`null` removes it).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<ColorHex>,
    #[serde(default, skip_serializing_if = "Patch::is_unchanged")]
    pub profile_id: Patch<String>,
}

impl SlotUpdate {
    /// `minProperties: 1`.
    pub fn validate(&self) -> Result<(), Vec<FieldError>> {
        if self.material.is_none() && self.color.is_none() && self.profile_id.is_unchanged() {
            Err(vec![FieldError::new("", "set material, color or profile_id")])
        } else {
            Ok(())
        }
    }
}

string_enum! {
    /// `feedFilamentSlot` direction (MQTT `feedFilament` type 1/2).
    pub enum FeedDirection {
        Load = "load",
        Unload = "unload",
    }
}

/// Body of `POST /api/v2/filament/slots/{slot_index}/feed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedRequest {
    pub direction: FeedDirection,
}
