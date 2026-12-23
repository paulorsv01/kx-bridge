//! Request bodies of the printer control operations and their `202` answer.
//!
//! Range checks that serde cannot express live in `validate`, so the HTTP
//! layer answers `422 validation_failed` with JSON pointers into the body.

use serde::{Deserialize, Serialize};

use crate::{FieldError, SpeedMode, Timestamp};

/// Body of `POST /api/v2/printer/light` (`setLight`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightRequest {
    pub on: bool,
    /// 0..100. Defaults to the last reported brightness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness_percent: Option<u8>,
}

impl LightRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldError>> {
        collect([max_check("/brightness_percent", self.brightness_percent.map(u32::from), 100)])
    }
}

/// Body of `POST /api/v2/printer/fan` (`setFan`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FanRequest {
    /// 0..100.
    pub percent: u8,
}

impl FanRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldError>> {
        collect([max_check("/percent", Some(u32::from(self.percent)), 100)])
    }
}

/// Body of `POST /api/v2/printer/speed-mode` (`setSpeedMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeedModeRequest {
    pub mode: SpeedMode,
}

/// Body of `POST /api/v2/printer/temperatures` (`setTemperatures`). At least
/// one field (`minProperties: 1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemperaturesRequest {
    /// 0..300 °C.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nozzle_target: Option<u16>,
    /// 0..120 °C.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bed_target: Option<u16>,
}

impl TemperaturesRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldError>> {
        let mut errors = Vec::new();
        if self.nozzle_target.is_none() && self.bed_target.is_none() {
            errors.push(FieldError::new("", "set nozzle_target, bed_target or both"));
        }
        errors.extend(max_check("/nozzle_target", self.nozzle_target.map(u32::from), 300));
        errors.extend(max_check("/bed_target", self.bed_target.map(u32::from), 120));
        collect(errors.into_iter().map(Some))
    }
}

/// openapi `responses/CommandAccepted`: the command was published; the state
/// changes only when the printer reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandAccepted {
    /// MQTT `type/action` that was published, for example `light/control`.
    pub command: String,
    pub sent_at: Timestamp,
}

fn max_check(pointer: &str, value: Option<u32>, max: u32) -> Option<FieldError> {
    value.filter(|v| *v > max).map(|_| FieldError::new(pointer, format!("must be at most {max}")))
}

fn collect(errors: impl IntoIterator<Item = Option<FieldError>>) -> Result<(), Vec<FieldError>> {
    let errors: Vec<_> = errors.into_iter().flatten().collect();
    if errors.is_empty() { Ok(()) } else { Err(errors) }
}
