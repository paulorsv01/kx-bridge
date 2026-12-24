//! The filament profile library: OrcaSlicer's system profiles bundled with
//! the bridge, the user's imports, and which one a slot uses.

use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use kx_types::{FilamentProfile, ProfileSource, SlotProfile, SlotProfileSource};
use serde::Deserialize;
use serde_json::Value;

use crate::material;

/// Generated from OrcaSlicer's system profiles.
static SYSTEM: LazyLock<Vec<FilamentProfile>> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct Entry {
        id: String,
        name: String,
        vendor: String,
        #[serde(rename = "type")]
        material: String,
    }
    let entries: Vec<Entry> =
        serde_json::from_str(include_str!("../data/orca_filaments.json")).expect("the bundled library is valid");
    entries
        .into_iter()
        .map(|e| FilamentProfile {
            material_family: material::family(&e.material),
            id: e.id,
            name: e.name,
            vendor: e.vendor,
            source: ProfileSource::System,
            nozzle_temp: None,
            bed_temp: None,
        })
        .collect()
});

const MAX_PROFILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_PROFILES: usize = 1000;

/// The merged library. User profiles come first and win over a system one
/// with the same id.
#[derive(Debug, Default, Clone)]
pub struct Library {
    user: Vec<FilamentProfile>,
}

impl Library {
    pub fn new(user: Vec<FilamentProfile>) -> Self {
        Self { user }
    }

    pub fn iter(&self) -> impl Iterator<Item = &FilamentProfile> {
        let shadowed = |p: &&FilamentProfile| !self.user.iter().any(|u| u.id == p.id);
        self.user.iter().chain(SYSTEM.iter().filter(shadowed))
    }

    pub fn get(&self, id: &str) -> Option<&FilamentProfile> {
        self.iter().find(|p| p.id == id)
    }

    /// The family of what the printer reports for a slot, seeing through a
    /// vendor prefix.
    pub fn slot_family(&self, raw: &str) -> String {
        self.rfid(raw).map_or_else(|| material::family(raw), |tag| tag.family)
    }

    fn rfid(&self, raw: &str) -> Option<material::RfidMaterial> {
        material::parse_rfid(raw, self.iter().map(|p| p.vendor.as_str()))
    }

    /// The profile a slot uses: the user's choice while the loaded material
    /// is still of that family, else the RFID tag's best match, else
    /// `Generic <material>`, else `Generic <family>`.
    pub fn for_slot(&self, raw: &str, chosen: Option<&str>) -> SlotProfile {
        let family = self.slot_family(raw);
        if let Some(profile) = chosen.and_then(|id| self.get(id)).filter(|p| p.material_family == family) {
            return slot_profile(profile, SlotProfileSource::UserOverride);
        }
        if let Some(tag) = self.rfid(raw) {
            let score = |p: &FilamentProfile| -> usize {
                let name = p.name.to_lowercase();
                let words: Vec<&str> = name.split_whitespace().collect();
                tag.variant
                    .iter()
                    .map(|v| if words.iter().any(|w| w.starts_with(v)) { 2 } else { usize::from(name.contains(v)) })
                    .sum()
            };
            let mut best: Option<(&FilamentProfile, usize)> = None;
            for profile in self.iter().filter(|p| p.vendor == tag.vendor && p.material_family == tag.family) {
                let points = score(profile);
                if best.is_none_or(|(_, top)| points > top) {
                    best = Some((profile, points));
                }
            }
            if let Some((profile, _)) = best {
                return slot_profile(profile, SlotProfileSource::RfidMatch);
            }
        }
        let generic = format!("Generic {family}");
        let exact = format!("GENERIC {}", material::normalize(raw));
        let system = SYSTEM.iter().find(|p| material::normalize(&p.name) == exact);
        match system.or_else(|| SYSTEM.iter().find(|p| p.name == generic)) {
            Some(profile) => slot_profile(profile, SlotProfileSource::Generic),
            None => SlotProfile {
                id: generic.clone(),
                name: generic,
                vendor: "Generic".to_owned(),
                source: SlotProfileSource::Generic,
            },
        }
    }
}

fn slot_profile(profile: &FilamentProfile, source: SlotProfileSource) -> SlotProfile {
    SlotProfile { id: profile.id.clone(), name: profile.name.clone(), vendor: profile.vendor.clone(), source }
}

/// Reads an OrcaSlicer filament preset, or a ZIP of them. Returns the
/// profiles and one warning per file that was skipped or is ambiguous.
pub fn read_import(
    path: &Path,
    filename: &str,
    library: &Library,
) -> Result<(Vec<FilamentProfile>, Vec<String>), String> {
    let mut found = Vec::new();
    let mut warnings = Vec::new();
    if filename.to_ascii_lowercase().ends_with(".zip") {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|_| "not a ZIP archive".to_owned())?;
        for index in 0..archive.len().min(MAX_PROFILES) {
            let Ok(entry) = archive.by_index(index) else { continue };
            let Ok(name) = entry.name().map(|n| n.into_owned()) else { continue };
            if !entry.is_file() || !name.to_ascii_lowercase().ends_with(".json") {
                continue;
            }
            let mut bytes = Vec::new();
            if entry.take(MAX_PROFILE_BYTES).read_to_end(&mut bytes).is_ok() {
                collect(&name, &bytes, library, &mut found, &mut warnings);
            }
        }
    } else {
        let mut bytes = Vec::new();
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        file.take(MAX_PROFILE_BYTES).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        collect(filename, &bytes, library, &mut found, &mut warnings);
    }
    if found.is_empty() {
        return Err(warnings.pop().unwrap_or_else(|| "no filament profile found".to_owned()));
    }
    Ok((found, warnings))
}

fn collect(name: &str, bytes: &[u8], library: &Library, found: &mut Vec<FilamentProfile>, warnings: &mut Vec<String>) {
    match parse_preset(bytes, library) {
        Ok(profile) => {
            if let Some(other) =
                found.iter().chain(library.iter()).find(|p| p.id == profile.id && p.name != profile.name)
            {
                warnings.push(format!("{name}: filament_id {} is also used by {:?}", profile.id, other.name));
            }
            found.retain(|p| p.id != profile.id);
            found.push(profile);
        }
        Err(reason) => warnings.push(format!("{name}: {reason}")),
    }
}

/// OrcaSlicer writes most values as one-element lists and leaves out what it
/// inherits, which the system library then supplies.
fn parse_preset(bytes: &[u8], library: &Library) -> Result<FilamentProfile, String> {
    let preset: Value = serde_json::from_slice(bytes).map_err(|_| "not valid JSON".to_owned())?;
    let text = |key: &str| {
        let value = match &preset[key] {
            Value::Array(items) => items.first()?.as_str()?,
            other => other.as_str()?,
        };
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_owned())
    };
    if text("type").is_some_and(|t| t != "filament") {
        return Err("not a filament preset".to_owned());
    }
    // "Anycubic PLA @Kobra X 0.4 nozzle" is the profile "Anycubic PLA".
    let clean = |name: String| name.split('@').next().unwrap_or_default().trim().to_owned();
    let parent = text("inherits").map(clean).and_then(|name| library.iter().find(|p| p.name == name));
    let name = text("name").or_else(|| text("filament_settings_id")).map(clean).ok_or("it has no name")?;
    let family = text("filament_type")
        .map(|t| material::family(&t))
        .or_else(|| parent.map(|p| p.material_family.clone()))
        .ok_or("it names no filament_type")?;
    let number = |key: &str| text(key).and_then(|v| v.parse::<f64>().ok()).map(|v| v.round() as i64);
    Ok(FilamentProfile {
        id: text("filament_id").or_else(|| parent.map(|p| p.id.clone())).ok_or("it has no filament_id")?,
        name,
        vendor: text("filament_vendor")
            .or_else(|| parent.map(|p| p.vendor.clone()))
            .unwrap_or_else(|| "Generic".to_owned()),
        material_family: family,
        source: ProfileSource::User,
        nozzle_temp: number("nozzle_temperature"),
        bed_temp: number("textured_plate_temp").or_else(|| number("hot_plate_temp")),
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn user(id: &str, name: &str, vendor: &str, family: &str) -> FilamentProfile {
        FilamentProfile {
            id: id.into(),
            name: name.into(),
            vendor: vendor.into(),
            material_family: family.into(),
            source: ProfileSource::User,
            nozzle_temp: None,
            bed_temp: None,
        }
    }

    #[test]
    fn a_slot_uses_the_choice_then_the_tag_then_the_generic_profile() {
        let library = Library::new(vec![
            user("KX", "Anycubic PLA KX", "Anycubic", "PLA"),
            user("G1", "Geeetech PLA Matte", "Geeetech", "PLA"),
            user("G2", "Geeetech PLA Basic", "Geeetech", "PLA"),
        ]);
        let pick = |raw, chosen| {
            let profile = library.for_slot(raw, chosen);
            (profile.name, profile.source)
        };
        assert_eq!(pick("PLA", Some("KX")), ("Anycubic PLA KX".into(), SlotProfileSource::UserOverride));
        assert_eq!(pick("PETG", Some("KX")), ("Generic PETG".into(), SlotProfileSource::Generic), "another family");
        assert_eq!(pick("GEEETECH PLA Bas", None), ("Geeetech PLA Basic".into(), SlotProfileSource::RfidMatch));
        assert_eq!(library.slot_family("GEEETECH PLA Bas"), "PLA");
        assert_eq!(pick("Wood", None).0, "Generic WOOD");
        assert_eq!(pick("PLASILK", None).0, "Generic PLA Silk");
        assert_eq!(pick("PLA-CF", None).0, "Generic PLA-CF");
        assert_eq!(pick("PLA+", None).0, "Generic PLA", "no profile of its own");
    }

    #[test]
    fn imports_resolve_what_a_preset_inherits() {
        let library = Library::default();
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            file.path(),
            r#"{"type":"filament","name":"Anycubic PLA KX","inherits":"Anycubic PLA @Anycubic Kobra X 0.4 nozzle",
                "filament_id":"PKXPLA01","nozzle_temperature":["205"]}"#,
        )
        .unwrap();
        let (profiles, warnings) = read_import(file.path(), "kx.json", &library).unwrap();
        assert_eq!(warnings, [""; 0]);
        assert_eq!(profiles[0].id, "PKXPLA01");
        assert_eq!((profiles[0].vendor.as_str(), profiles[0].material_family.as_str()), ("Anycubic", "PLA"));
        assert_eq!(profiles[0].nozzle_temp, Some(205));

        std::fs::write(file.path(), r#"{"type":"process","name":"x"}"#).unwrap();
        assert!(read_import(file.path(), "x.json", &library).unwrap_err().contains("not a filament preset"));
    }
}
