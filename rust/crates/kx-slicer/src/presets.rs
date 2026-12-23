//! The preset catalogue under `presets/`, with every `inherits` chain merged.
//!
//! The OrcaSlicer CLI takes each preset file as a flat config and resolves
//! `inherits` only for Bambu printers. A key missing from a user preset would
//! silently become an OrcaSlicer default, so the chains are merged here.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use kx_core::material;
use kx_types::{DEFAULT_PROCESS_PRESET, FilamentPreset, PresetCatalog, ProcessPreset};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

pub type Preset = Map<String, Value>;

/// Settings that describe a preset instead of a print.
const IDENTITY_KEYS: [&str; 12] = [
    "type",
    "from",
    "inherits",
    "name",
    "instantiation",
    "version",
    "setting_id",
    "filament_id",
    "compatible_printers",
    "compatible_prints",
    "compatible_printers_condition",
    "compatible_prints_condition",
];
/// Connection settings have no place in a slice.
const DROPPED_KEYS: [&str; 4] = ["print_host", "print_host_webui", "printhost_apikey", "printhost_cafile"];

#[derive(Debug, Clone, Deserialize)]
struct Manifest {
    orca_version: String,
    bed_type: String,
    machine: String,
    process: Vec<String>,
    filament: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PresetError {
    #[error("{path}: {source}")]
    Read { path: String, source: std::io::Error },
    #[error("{path}: {source}")]
    Json { path: String, source: serde_json::Error },
    #[error("{kind} preset {name:?} not found")]
    Missing { kind: &'static str, name: String },
    #[error("{kind} preset {name:?} inherits from itself")]
    Cycle { kind: &'static str, name: String },
    #[error("preset {name:?} has no valid {key}")]
    Invalid { name: String, key: &'static str },
}

#[derive(Debug)]
pub struct Presets {
    pub orca_version: String,
    pub bed_type: String,
    pub machine: Preset,
    pub catalog: PresetCatalog,
    process: BTreeMap<String, Preset>,
    filament: BTreeMap<String, Preset>,
}

fn read(path: &Path) -> Result<Vec<u8>, PresetError> {
    std::fs::read(path).map_err(|source| PresetError::Read { path: path.display().to_string(), source })
}

fn parse<T: serde::de::DeserializeOwned>(path: &Path, bytes: &[u8]) -> Result<T, PresetError> {
    serde_json::from_slice(bytes).map_err(|source| PresetError::Json { path: path.display().to_string(), source })
}

/// Presets of one kind by their `name` field, which is what `inherits` holds.
type Named = BTreeMap<String, Preset>;

fn load_dir(dir: &Path, hash: &mut Sha256) -> Result<Named, PresetError> {
    let entries = std::fs::read_dir(dir)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|source| PresetError::Read { path: dir.display().to_string(), source })?;
    let mut paths: Vec<_> =
        entries.into_iter().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    paths.sort();
    let mut named = Named::new();
    for path in paths {
        let bytes = read(&path)?;
        hash.update(&bytes);
        let preset: Preset = parse(&path, &bytes)?;
        named.insert(text(&preset, "name").to_owned(), preset);
    }
    Ok(named)
}

fn text<'a>(preset: &'a Preset, key: &str) -> &'a str {
    preset.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Merges `name` over its ancestors, the most distant first.
fn flatten(kind: &'static str, name: &str, user: &Named, system: &Named) -> Result<Preset, PresetError> {
    let leaf = user.get(name).ok_or_else(|| PresetError::Missing { kind, name: name.to_owned() })?;
    let mut chain = vec![leaf];
    let mut seen = HashSet::from([name]);
    let mut parent = text(leaf, "inherits");
    while !parent.is_empty() {
        if !seen.insert(parent) {
            return Err(PresetError::Cycle { kind, name: parent.to_owned() });
        }
        let preset = system.get(parent).ok_or_else(|| PresetError::Missing { kind, name: parent.to_owned() })?;
        chain.push(preset);
        parent = text(preset, "inherits");
    }
    let mut merged: Preset = chain.into_iter().rev().flat_map(|p| p.clone()).collect();
    merged.insert("name".into(), json!(name));
    // The CLI refuses a preset without these two.
    merged.insert("from".into(), json!("User"));
    merged.insert("type".into(), json!(kind));
    merged.insert("inherits".into(), json!(text(leaf, "inherits")));
    merged.remove("instantiation");
    merged.retain(|key, _| !DROPPED_KEYS.contains(&key.as_str()));
    Ok(merged)
}

impl Presets {
    pub fn load(dir: &Path) -> Result<Self, PresetError> {
        let path = dir.join("manifest.json");
        let bytes = read(&path)?;
        let manifest: Manifest = parse(&path, &bytes)?;
        let mut hash = Sha256::new_with_prefix(&bytes);
        let mut flat = |kind: &'static str, names: &[String]| -> Result<BTreeMap<String, Preset>, PresetError> {
            let user = load_dir(&dir.join("user").join(kind), &mut hash)?;
            let system = load_dir(&dir.join("system/Anycubic").join(kind), &mut hash)?;
            names.iter().map(|name| Ok((name.clone(), flatten(kind, name, &user, &system)?))).collect()
        };
        let mut machines = flat("machine", std::slice::from_ref(&manifest.machine))?;
        let process = flat("process", &manifest.process)?;
        let filament = flat("filament", &manifest.filament)?;
        let machine = machines.remove(&manifest.machine).unwrap_or_default();
        if !process.contains_key(DEFAULT_PROCESS_PRESET) {
            return Err(PresetError::Missing { kind: "process", name: DEFAULT_PROCESS_PRESET.to_owned() });
        }

        let revision = hex::encode(hash.finalize());
        let catalog = PresetCatalog {
            revision: revision[..12].to_owned(),
            printer: text(&machine, "inherits").to_owned(),
            default_process: DEFAULT_PROCESS_PRESET.to_owned(),
            process: manifest
                .process
                .iter()
                .map(|name| {
                    let height = text(&process[name], "layer_height").parse().ok();
                    Ok(ProcessPreset {
                        id: name.clone(),
                        layer_height_mm: height
                            .ok_or_else(|| PresetError::Invalid { name: name.clone(), key: "layer_height" })?,
                        is_default: name == DEFAULT_PROCESS_PRESET,
                    })
                })
                .collect::<Result<_, _>>()?,
            filament: manifest
                .filament
                .iter()
                .map(|name| {
                    let family = filament[name].get("filament_type").and_then(|v| v.get(0)).and_then(Value::as_str);
                    Ok(FilamentPreset {
                        id: name.clone(),
                        material_family: family
                            .map(material::family)
                            .ok_or_else(|| PresetError::Invalid { name: name.clone(), key: "filament_type" })?,
                    })
                })
                .collect::<Result<_, _>>()?,
        };
        Ok(Self {
            orca_version: manifest.orca_version,
            bed_type: manifest.bed_type,
            machine,
            catalog,
            process,
            filament,
        })
    }

    pub fn process(&self, name: &str) -> Option<&Preset> {
        self.process.get(name)
    }

    pub fn filament(&self, name: &str) -> Option<&Preset> {
        self.filament.get(name)
    }

    /// The `project_settings.config` of a single-material project.
    pub fn project_settings(&self, process: &Preset, filament: &Preset, color: Option<&str>) -> Preset {
        let mut settings = Preset::new();
        for preset in [&self.machine, process, filament] {
            let usable = preset.iter().filter(|(key, _)| !IDENTITY_KEYS.contains(&key.as_str()));
            settings.extend(usable.map(|(k, v)| (k.clone(), v.clone())));
        }
        let parents = [process, filament, &self.machine].map(|p| text(p, "inherits"));
        let version = self.orca_version.split('-').next().unwrap_or_default();
        let identity = [
            ("printer_settings_id", json!(text(&self.machine, "name"))),
            ("print_settings_id", json!(text(process, "name"))),
            ("filament_settings_id", json!([text(filament, "name")])),
            ("inherits_group", json!(parents)),
            // The desktop app keeps the plate outside the presets. Without it
            // the CLI assumes a cool plate: 35 °C instead of 60 °C for PLA.
            ("curr_bed_type", json!(self.bed_type)),
            ("version", json!(version)),
        ];
        settings.extend(identity.map(|(k, v)| (k.to_owned(), v)));
        if let Some(color) = color {
            for key in ["filament_colour", "default_filament_colour", "extruder_colour"] {
                settings.insert(key.to_owned(), json!([color]));
            }
        }
        settings
    }

    /// The plate's width and depth in mm.
    pub fn bed_size(&self) -> Option<(f64, f64)> {
        bed_size(self.machine.get("printable_area")?)
    }
}

/// The extent of a `printable_area` (`["0x0", "260x0", ...]`).
pub fn bed_size(area: &Value) -> Option<(f64, f64)> {
    let points = area.as_array()?.iter().map(|point| {
        let (x, y) = point.as_str()?.split_once('x')?;
        Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?))
    });
    let points = points.collect::<Option<Vec<_>>>()?;
    let extent = |of: fn(&(f64, f64)) -> f64| {
        let (min, max) = points.iter().map(of).fold((f64::MAX, f64::MIN), |(min, max), v| (min.min(v), max.max(v)));
        (max > min).then_some(max - min)
    };
    Some((extent(|p| p.0)?, extent(|p| p.1)?))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;

    use pretty_assertions::assert_eq;

    use super::*;

    pub(crate) fn dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../presets")
    }

    /// Scope items 30 and 31, on the presets the bridge ships.
    #[test]
    fn the_shipped_presets_load() {
        let presets = Presets::load(&dir()).unwrap();
        let heights: Vec<_> =
            presets.catalog.process.iter().map(|p| (p.id.as_str(), p.layer_height_mm, p.is_default)).collect();
        assert_eq!(
            heights,
            [
                ("Quality 0.12 @Kobra X", 0.12, false),
                ("Quality Fast 0.12 @Kobra X", 0.12, false),
                ("Balanced 0.20 @Kobra X", 0.2, false),
                ("Balanced Fast 0.20 @Kobra X", 0.2, true),
                ("Fast 0.28 @Kobra X", 0.28, false),
            ]
        );
        assert_eq!(presets.catalog.printer, "Anycubic Kobra X 0.4 nozzle");
        assert_eq!(presets.catalog.filament[0].material_family, "PLA");
        assert_eq!(presets.bed_size(), Some((260.0, 260.0)));
        // Only the vendor's base has these; without them the CLI exits 205.
        assert!(text(&presets.machine, "machine_start_gcode").contains("G9111"));
        assert!(presets.machine.contains_key("layer_change_gcode"));
        assert!(!presets.machine.contains_key("print_host"));
    }

    fn preset(name: &str, inherits: &str, extra: &[(&str, &str)]) -> (String, Preset) {
        let mut preset = Preset::from_iter([("name".into(), json!(name)), ("inherits".into(), json!(inherits))]);
        preset.extend(extra.iter().map(|(k, v)| ((*k).to_owned(), json!(v))));
        (name.to_owned(), preset)
    }

    #[test]
    fn a_preset_wins_over_its_parents() {
        let user = Named::from([preset("mine", "base", &[("a", "mine"), ("print_host", "10.0.0.1")])]);
        let system = Named::from([
            preset("base", "root", &[("a", "base"), ("b", "base")]),
            preset("root", "", &[("c", "root")]),
        ]);
        let flat = flatten("process", "mine", &user, &system).unwrap();
        let values = ["a", "b", "c", "name", "inherits", "from", "type"].map(|key| text(&flat, key));
        assert_eq!(values, ["mine", "base", "root", "mine", "base", "User", "process"]);
        assert!(!flat.contains_key("print_host"));
    }

    #[test]
    fn a_broken_chain_is_an_error() {
        let user = Named::from([preset("orphan", "gone", &[]), preset("loop", "a", &[])]);
        let system = Named::from([preset("a", "b", &[]), preset("b", "a", &[])]);
        assert!(
            matches!(flatten("process", "orphan", &user, &system), Err(PresetError::Missing { name, .. }) if name == "gone")
        );
        assert!(matches!(flatten("process", "loop", &user, &system), Err(PresetError::Cycle { .. })));
    }

    #[test]
    fn project_settings_name_their_presets_and_plate() {
        let presets = Presets::load(&dir()).unwrap();
        let process = presets.process(DEFAULT_PROCESS_PRESET).unwrap();
        let filament = presets.filament("Anycubic PLA KX").unwrap();
        let settings = presets.project_settings(process, filament, Some("#75787B"));
        assert_eq!(settings["curr_bed_type"], "Textured PEI Plate");
        assert_eq!(settings["print_settings_id"], DEFAULT_PROCESS_PRESET);
        assert_eq!(settings["filament_settings_id"], json!(["Anycubic PLA KX"]));
        assert_eq!(settings["filament_colour"], json!(["#75787B"]));
        assert_eq!(settings["version"], "2.4.2");
        assert!(!settings.contains_key("compatible_printers"));
    }
}
