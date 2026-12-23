//! What the bridge reads from a 3MF or STL before slicing it.

use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;

use kx_types::{FileKind, ModelMetadata, Paint};
use quick_xml::events::Event;

use crate::gcode::parse_color;

const MAX_CONFIG_BYTES: u64 = 32 * 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug)]
pub struct Model {
    pub metadata: ModelMetadata,
    /// Plate 1's PNG.
    pub thumbnail: Option<Vec<u8>>,
}

/// Reads a model, or says why it is not one.
pub fn read(path: &Path, kind: FileKind) -> Result<Model, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    match kind {
        FileKind::ModelStl => {
            check_stl(&mut file)?;
            Ok(Model { metadata: ModelMetadata { plates: 1, paints: Vec::new() }, thumbnail: None })
        }
        _ => read_3mf(file),
    }
}

/// A binary STL's size follows from its triangle count; a text one starts
/// with `solid` and has facets.
fn check_stl(file: &mut File) -> Result<(), String> {
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut head = Vec::new();
    file.take(4096).read_to_end(&mut head).map_err(|e| e.to_string())?;
    let triangles = head.get(80..84).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let is_binary = triangles.is_some_and(|n| n > 0 && size == 84 + u64::from(n) * 50);
    let text = String::from_utf8_lossy(&head);
    let is_text = text.trim_start().starts_with("solid") && text.contains("facet");
    if is_binary || is_text { Ok(()) } else { Err("not an STL file".to_owned()) }
}

fn read_3mf(file: File) -> Result<Model, String> {
    let mut archive = zip::ZipArchive::new(file).map_err(|_| "not a 3MF file (no ZIP archive)".to_owned())?;
    if !archive.file_names().any(|n| n.is_ok_and(|n| n.to_ascii_lowercase().ends_with(".model"))) {
        return Err("not a 3MF file (it holds no model)".to_owned());
    }
    let settings = entry(&mut archive, "Metadata/model_settings.config", MAX_CONFIG_BYTES)
        .map(|xml| ModelSettings::parse(&xml))
        .unwrap_or_default();
    let project = entry(&mut archive, "Metadata/project_settings.config", MAX_CONFIG_BYTES)
        .and_then(|json| serde_json::from_slice::<serde_json::Value>(&json).ok())
        .unwrap_or_default();
    let texts = |key: &str| -> Vec<String> {
        let values = project[key].as_array().cloned().unwrap_or_default();
        values.iter().map(|v| v.as_str().unwrap_or_default().to_owned()).collect()
    };
    let (colors, materials) = (texts("filament_colour"), texts("filament_type"));
    let paints = (0..colors.len().max(materials.len()))
        .map(|index| Paint {
            paint_index: index as u32,
            material: materials.get(index).filter(|m| !m.is_empty()).cloned(),
            color: colors.get(index).and_then(|c| parse_color(c)),
            used: settings.extruders.contains(&(index as u32 + 1)) || (settings.extruders.is_empty() && index == 0),
            grams: None,
        })
        .collect();
    let thumbnail = ["Metadata/plate_1.png", "Metadata/thumbnail.png", "Thumbnails/thumbnail.png"]
        .iter()
        .find_map(|name| entry(&mut archive, name, MAX_IMAGE_BYTES))
        .filter(|png| png.starts_with(b"\x89PNG"));
    Ok(Model { metadata: ModelMetadata { plates: settings.plates.max(1), paints }, thumbnail })
}

/// An archive entry, unless it is missing or larger than `limit` unpacked.
fn entry<R: Read + Seek>(archive: &mut zip::ZipArchive<R>, name: &str, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    archive.by_name(name).ok()?.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

/// `Metadata/model_settings.config`: the plates, and the filament (counted
/// from 1) of every object and part.
#[derive(Default)]
struct ModelSettings {
    plates: u32,
    extruders: std::collections::BTreeSet<u32>,
}

impl ModelSettings {
    fn parse(xml: &[u8]) -> Self {
        let mut settings = Self::default();
        let mut reader = quick_xml::Reader::from_reader(xml);
        let mut buffer = Vec::new();
        while let Ok(event) = reader.read_event_into(&mut buffer) {
            match event {
                Event::Eof => break,
                Event::Start(tag) if tag.name().as_ref() == "plate" => settings.plates += 1,
                Event::Start(tag) | Event::Empty(tag) if tag.name().as_ref() == "metadata" => {
                    let value = |name: &str| Some(tag.try_get_attribute(name).ok()??.value.into_owned());
                    if value("key").as_deref() == Some("extruder")
                        && let Some(extruder) = value("value").and_then(|v| v.parse::<u32>().ok())
                    {
                        // 0 means "the object's default", which is filament 1.
                        settings.extruders.insert(extruder.max(1));
                    }
                }
                _ => {}
            }
            buffer.clear();
        }
        settings
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;

    use pretty_assertions::assert_eq;
    use zip::write::SimpleFileOptions;

    use super::*;

    pub(crate) const PNG: &[u8] = b"\x89PNG\r\n\x1a\nplate";

    pub(crate) fn project_3mf(entries: &[(&str, &[u8])]) -> tempfile::NamedTempFile {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut archive = zip::ZipWriter::new(file.reopen().unwrap());
        for (name, data) in entries {
            archive.start_file(*name, SimpleFileOptions::default()).unwrap();
            archive.write_all(data).unwrap();
        }
        archive.finish().unwrap();
        file
    }

    #[test]
    fn an_orca_project_lists_its_plates_paints_and_preview() {
        let settings = br#"<config>
            <object id="1"><metadata key="extruder" value="2"/><part id="1"><metadata key="extruder" value="0"/></part></object>
            <plate><metadata key="plater_id" value="1"/></plate><plate><metadata key="plater_id" value="2"/></plate>
        </config>"#;
        let project =
            br##"{"filament_colour":["#FFFFFF","#212721FF","#ff0000"],"filament_type":["PLA","PETG","PLA"]}"##;
        let file = project_3mf(&[
            ("3D/3dmodel.model", b"<model/>"),
            ("Metadata/model_settings.config", settings),
            ("Metadata/project_settings.config", project),
            ("Metadata/plate_1.png", PNG),
        ]);
        let model = read(file.path(), FileKind::Model3mf).unwrap();
        assert_eq!(model.metadata.plates, 2);
        let paints: Vec<_> = model.metadata.paints.iter().map(|p| (p.material.as_deref().unwrap(), p.used)).collect();
        assert_eq!(paints, [("PLA", true), ("PETG", true), ("PLA", false)]);
        assert_eq!(model.metadata.paints[1].color.unwrap().to_string(), "#212721");
        assert_eq!(model.thumbnail.as_deref(), Some(PNG));
    }

    #[test]
    fn plain_3mf_and_stl_files_are_models_and_other_bytes_are_not() {
        let plain = project_3mf(&[("3D/3dmodel.model", b"<model/>")]);
        assert_eq!(read(plain.path(), FileKind::Model3mf).unwrap().metadata.plates, 1);
        let archive = project_3mf(&[("readme.txt", b"hi")]);
        assert!(read(archive.path(), FileKind::Model3mf).is_err());

        let check = |bytes: &[u8]| {
            let file = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(file.path(), bytes).unwrap();
            read(file.path(), FileKind::ModelStl).is_ok()
        };
        let mut binary = vec![0; 80];
        binary.extend(1u32.to_le_bytes());
        binary.extend([0; 50]);
        assert!(check(&binary));
        assert!(check(b"solid cube\n facet normal 0 0 1\n"));
        assert!(!check(&binary[..100]), "a truncated upload");
        assert!(!check(b"<html>"));
    }
}
