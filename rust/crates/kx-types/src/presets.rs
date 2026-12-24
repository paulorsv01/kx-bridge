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

/// Slicing settings by OrcaSlicer's names, as OrcaSlicer writes the values:
/// `{"wall_loops": "4", "sparse_infill_density": "25%"}`.
pub type Settings = std::collections::BTreeMap<String, String>;

string_enum! {
    /// `SettingDefinition.kind`: what a value looks like.
    pub enum SettingKind {
        /// `0` or `1`.
        Toggle = "toggle",
        Integer = "integer",
        Number = "number",
        /// `15%`.
        Percent = "percent",
        /// `0.42` or `105%`.
        NumberOrPercent = "number_or_percent",
        /// One of `choices`.
        Choice = "choice",
    }
}

string_enum! {
    /// `SettingDefinition.level`: who the setting is for.
    pub enum SettingLevel {
        Simple = "simple",
        Advanced = "advanced",
        Expert = "expert",
    }
}

/// openapi `SettingsCatalog`: every setting a job may change, laid out like
/// OrcaSlicer's own tabs, and what each preset says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsCatalog {
    pub process: Vec<SettingsPage>,
    pub filament: Vec<SettingsPage>,
    pub presets: PresetValues,
}

/// `SettingsCatalog.presets`: the values of each preset, by its id.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetValues {
    pub process: std::collections::BTreeMap<String, Settings>,
    pub filament: std::collections::BTreeMap<String, Settings>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsPage {
    pub title: String,
    pub groups: Vec<SettingsGroup>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsGroup {
    pub title: String,
    pub settings: Vec<SettingDefinition>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingDefinition {
    pub key: String,
    pub label: String,
    /// The label outside its group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_label: Option<String>,
    pub kind: SettingKind,
    pub help: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    pub level: SettingLevel,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<SettingChoice>,
    /// An object or a part may have its own value.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub per_object: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingChoice {
    pub value: String,
    pub label: String,
}

/// Where a changed setting applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingScope {
    Process,
    /// One object or part.
    Object,
    Filament,
}

impl SettingsCatalog {
    fn definition(&self, scope: SettingScope, key: &str) -> Option<&SettingDefinition> {
        let pages = if scope == SettingScope::Filament { &self.filament } else { &self.process };
        let mut settings = pages.iter().flat_map(|page| &page.groups).flat_map(|group| &group.settings);
        settings.find(|s| s.key == key && (scope != SettingScope::Object || s.per_object))
    }

    /// Refuses a setting that is not in the catalogue: OrcaSlicer has some
    /// that run programs or write files. The error starts with the key.
    pub fn check(&self, scope: SettingScope, settings: &Settings) -> Result<(), String> {
        for (key, value) in settings {
            let definition =
                self.definition(scope, key).ok_or_else(|| format!("{key}: not a setting that can change here"))?;
            definition.check(value).map_err(|why| format!("{key}: {why}"))?;
        }
        Ok(())
    }
}

impl SettingDefinition {
    /// Whether OrcaSlicer and the printer take `value`, or why not.
    pub fn check(&self, value: &str) -> Result<(), String> {
        let (number, is_percent) = match value.strip_suffix('%') {
            Some(number) => (number, true),
            None => (value, false),
        };
        match self.kind {
            SettingKind::Toggle if ["0", "1"].contains(&value) => return Ok(()),
            SettingKind::Toggle => return Err(format!("{value:?} is neither 0 nor 1")),
            SettingKind::Choice if self.choices.iter().any(|c| c.value == value) => return Ok(()),
            SettingKind::Choice => return Err(format!("{value:?} is not one of its choices")),
            SettingKind::Integer if value.parse::<i32>().is_err() => {
                return Err(format!("{value:?} is not an integer"));
            }
            SettingKind::Integer | SettingKind::Number if is_percent => {
                return Err(format!("{value:?} is not a number"));
            }
            SettingKind::Percent if !is_percent => return Err(format!("{value:?} is not a percentage")),
            _ => {}
        }
        let number: f64 = number.parse().ok().filter(|n: &f64| n.is_finite()).ok_or("not a number")?;
        // The limits of a length say nothing about a share of another one.
        if self.kind == SettingKind::NumberOrPercent && is_percent {
            return if (0.0..=1000.0).contains(&number) { Ok(()) } else { Err(format!("{value} is out of range")) };
        }
        let (min, max) = (self.min.unwrap_or(-1e6), self.max.unwrap_or(1e6));
        if (min..=max).contains(&number) { Ok(()) } else { Err(format!("{value} is not between {min} and {max}")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(kind: SettingKind) -> SettingDefinition {
        SettingDefinition {
            key: "k".into(),
            label: "K".into(),
            full_label: None,
            kind,
            help: String::new(),
            unit: None,
            min: Some(0.0),
            max: Some(100.0),
            level: SettingLevel::Simple,
            choices: vec![SettingChoice { value: "grid".into(), label: "Grid".into() }],
            per_object: false,
        }
    }

    #[test]
    fn values_have_the_form_of_their_kind() {
        use SettingKind::{Choice, Integer, Number, NumberOrPercent, Percent, Toggle};
        for (kind, good, bad) in [
            (Toggle, vec!["0", "1"], vec!["true", ""]),
            (Integer, vec!["4"], vec!["4.5", "4%", "101", "-1"]),
            (Number, vec!["0.42"], vec!["42%", "NaN", "inf", "1\n; G28"]),
            (Percent, vec!["15%"], vec!["15", "120%"]),
            (NumberOrPercent, vec!["0.4", "105%"], vec!["101", "wide"]),
            (Choice, vec!["grid"], vec!["Grid", "rm -rf"]),
        ] {
            let definition = setting(kind);
            for value in good {
                assert_eq!(definition.check(value), Ok(()), "{kind} {value:?}");
            }
            for value in bad {
                assert!(definition.check(value).is_err(), "{kind} {value:?}");
            }
        }
    }

    /// `post_process` is a list of programs to run on the server.
    #[test]
    fn a_setting_outside_the_catalogue_is_refused() {
        let group = SettingsGroup { title: String::new(), settings: vec![setting(SettingKind::Toggle)] };
        let page = SettingsPage { title: String::new(), groups: vec![group] };
        let catalog = SettingsCatalog { process: vec![page], filament: Vec::new(), presets: PresetValues::default() };
        let one = |key: &str| Settings::from([(key.to_owned(), "1".to_owned())]);
        assert!(catalog.check(SettingScope::Process, &one("k")).is_ok());
        assert!(catalog.check(SettingScope::Process, &one("post_process")).is_err());
        assert!(catalog.check(SettingScope::Object, &one("k")).is_err(), "not per object");
        assert!(catalog.check(SettingScope::Filament, &one("k")).is_err());
    }
}
