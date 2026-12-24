//! Turns any 3MF project into a single-material Kobra X project.
//!
//! Projects from MakerWorld carry another printer, up to 16 filaments and
//! plates laid out for another bed. Loading presets on top is not enough: the
//! CLI keeps the project's other filaments, and an object on filament 2 would
//! print with a tool change.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, Writer, XmlVersion};
use serde_json::Value;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::presets::{Preset, bed_size};

pub const PROJECT_SETTINGS: &str = "Metadata/project_settings.config";
pub const MODEL_SETTINGS: &str = "Metadata/model_settings.config";
pub const ROOT_MODEL: &str = "3D/3dmodel.model";
/// OrcaSlicer leaves a fifth of the bed between plates.
const PLATE_STRIDE: f64 = 1.2;
/// Plate settings that name another printer's bed or filaments.
const FOREIGN_PLATE_KEYS: [&str; 3] = ["bed_type", "filament_map_mode", "filament_maps"];

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("not a readable 3MF: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("broken XML in the 3MF: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// The 3MF was saved by OrcaSlicer or a relative, with plates and settings.
/// Any other 3MF only holds geometry.
pub fn is_project(path: &Path) -> Result<bool, ProjectError> {
    Ok(ZipArchive::new(File::open(path)?)?.index_for_name(MODEL_SETTINGS).is_some())
}

/// Writes `source` to `target` with `settings` as its only printer, process
/// and filament. Geometry, orientation and per-object settings stay.
pub fn prepare(source: &Path, target: &Path, settings: &Preset, bed: (f64, f64)) -> Result<(), ProjectError> {
    let mut archive = ZipArchive::new(File::open(source)?)?;
    let model_settings = read(&mut archive, MODEL_SETTINGS)?;
    let old_settings: Value = serde_json::from_slice(&read(&mut archive, PROJECT_SETTINGS)?).unwrap_or_default();
    let old_bed = bed_size(&old_settings["printable_area"]).unwrap_or(bed);
    let (model_settings, plates) = single_material(&model_settings)?;

    let mut output = ZipWriter::new(File::create(target)?);
    let options = SimpleFileOptions::default();
    for (name, content) in [
        (PROJECT_SETTINGS, serde_json::to_vec_pretty(settings).unwrap_or_default()),
        (MODEL_SETTINGS, model_settings),
        (ROOT_MODEL, move_plates(&read(&mut archive, ROOT_MODEL)?, &plates, old_bed, bed)?),
    ] {
        output.start_file(name, options)?;
        output.write_all(&content)?;
    }
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index)?;
        let name = entry.name()?.into_owned();
        let is_replaced = [PROJECT_SETTINGS, MODEL_SETTINGS, ROOT_MODEL].contains(&name.as_str());
        // Another slicer's result for these plates.
        let is_stale = name.starts_with("Metadata/plate_") && (name.ends_with(".gcode") || name.ends_with(".md5"));
        if !is_replaced && !is_stale {
            output.raw_copy_file(entry)?;
        }
    }
    output.finish()?.sync_all()?;
    Ok(())
}

fn read(archive: &mut ZipArchive<File>, name: &str) -> Result<Vec<u8>, ProjectError> {
    let mut content = Vec::new();
    match archive.by_name(name) {
        Ok(mut entry) => {
            entry.read_to_end(&mut content)?;
            Ok(content)
        }
        Err(zip::result::ZipError::FileNotFound) => Ok(content),
        Err(error) => Err(error.into()),
    }
}

/// Which plate (from 0) an object's instance stands on, and how many exist.
#[derive(Debug, Default, PartialEq)]
struct Plates {
    count: usize,
    of: HashMap<(String, usize), usize>,
}

fn attribute(tag: &BytesStart<'_>, name: &str) -> Option<String> {
    let attribute = tag.try_get_attribute(name).ok()??;
    attribute.normalized_value(XmlVersion::default()).ok().map(|v| v.into_owned())
}

/// Puts every object and part on filament 1 and drops what the plates say
/// about the other printer.
fn single_material(xml: &[u8]) -> Result<(Vec<u8>, Plates), ProjectError> {
    let mut reader = Reader::from_reader(xml);
    let mut writer = Writer::new(Vec::with_capacity(xml.len()));
    let mut plates = Plates::default();
    let mut instance: Option<(Option<String>, usize)> = None;
    let mut buffer = Vec::new();
    loop {
        let event = reader.read_event_into(&mut buffer)?;
        match &event {
            Event::Eof => break,
            Event::Start(tag) if tag.name().as_ref() == "plate" => plates.count += 1,
            Event::Start(tag) if tag.name().as_ref() == "model_instance" => instance = Some((None, 0)),
            Event::End(tag) if tag.name().as_ref() == "model_instance" => {
                if let Some((Some(object), index)) = instance.take() {
                    plates.of.insert((object, index), plates.count.saturating_sub(1));
                }
            }
            Event::Empty(tag) if tag.name().as_ref() == "metadata" => {
                let key = attribute(tag, "key").unwrap_or_default();
                let value = attribute(tag, "value");
                match (key.as_str(), &mut instance) {
                    ("object_id", Some((object, _))) => *object = value,
                    ("instance_id", Some((_, index))) => {
                        *index = value.and_then(|v| v.parse().ok()).unwrap_or(0);
                    }
                    ("extruder", _) => {
                        let mut tag = BytesStart::new("metadata");
                        tag.extend_attributes([("key", "extruder"), ("value", "1")]);
                        writer.write_event(Event::Empty(tag))?;
                        buffer.clear();
                        continue;
                    }
                    (key, None) if plates.count > 0 && FOREIGN_PLATE_KEYS.contains(&key) => {
                        buffer.clear();
                        continue;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        writer.write_event(event)?;
        buffer.clear();
    }
    Ok((writer.into_inner(), plates))
}

/// Moves each plate's objects to where that plate is on `new_bed`, keeping
/// their distance to its centre. Plates lie on a grid as wide as the square
/// root of their number, spaced by the bed they were made for.
fn move_plates(xml: &[u8], plates: &Plates, old_bed: (f64, f64), new_bed: (f64, f64)) -> Result<Vec<u8>, ProjectError> {
    if old_bed == new_bed {
        return Ok(xml.to_vec());
    }
    let columns = (plates.count.max(1) as f64).sqrt().ceil() as usize;
    let centre = |plate: usize, bed: (f64, f64)| {
        let (column, row) = ((plate % columns) as f64, (plate / columns) as f64);
        (bed.0 * (column * PLATE_STRIDE + 0.5), bed.1 * (0.5 - row * PLATE_STRIDE))
    };
    let mut reader = Reader::from_reader(xml);
    let mut writer = Writer::new(Vec::with_capacity(xml.len()));
    let mut instances: HashMap<String, usize> = HashMap::new();
    let mut buffer = Vec::new();
    loop {
        let event = reader.read_event_into(&mut buffer)?;
        let moved = match &event {
            Event::Eof => break,
            Event::Empty(tag) | Event::Start(tag) if tag.name().as_ref() == "item" => {
                let object = attribute(tag, "objectid").unwrap_or_default();
                let nth = instances.entry(object.clone()).or_default();
                let plate = plates.of.get(&(object, *nth)).copied().unwrap_or(0);
                *nth += 1;
                let (old, new) = (centre(plate, old_bed), centre(plate, new_bed));
                attribute(tag, "transform").and_then(|t| translate(&t, new.0 - old.0, new.1 - old.1)).map(|transform| {
                    let mut item = BytesStart::new("item");
                    for attribute in tag.attributes().flatten() {
                        if attribute.key.as_ref() == "transform" {
                            item.push_attribute(("transform", transform.as_str()));
                        } else {
                            item.push_attribute(attribute);
                        }
                    }
                    if matches!(event, Event::Empty(_)) { Event::Empty(item) } else { Event::Start(item) }
                })
            }
            _ => None,
        };
        writer.write_event(moved.unwrap_or(event))?;
        buffer.clear();
    }
    Ok(writer.into_inner())
}

/// A 3MF transform is 12 numbers; the last three are the translation.
fn translate(transform: &str, dx: f64, dy: f64) -> Option<String> {
    let mut numbers = transform.split_whitespace().map(|n| n.parse().ok()).collect::<Option<Vec<f64>>>()?;
    let [.., x, y, _] = numbers.as_mut_slice() else { return None };
    *x += dx;
    *y += dy;
    Some(numbers.iter().map(f64::to_string).collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    const SETTINGS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<config>
  <object id="2">
    <metadata key="name" value="K&amp;&quot;rper"/>
    <metadata key="extruder" value="2"/>
    <metadata key="wall_loops" value="4"/>
    <part id="1" subtype="normal_part"><metadata key="extruder" value="3"/></part>
  </object>
  <plate>
    <metadata key="plater_id" value="1"/>
    <metadata key="bed_type" value="Cool Plate"/>
    <metadata key="filament_maps" value="1 1 1 1"/>
    <model_instance><metadata key="object_id" value="2"/><metadata key="instance_id" value="0"/></model_instance>
  </plate>
  <plate>
    <metadata key="plater_id" value="2"/>
    <model_instance><metadata key="object_id" value="2"/><metadata key="instance_id" value="1"/></model_instance>
  </plate>
</config>"#;
    /// An A1 mini project: 180 mm bed, one copy in the middle of each plate.
    const MODEL: &str = r#"<model><resources/><build p:UUID="b">
  <item objectid="2" p:UUID="i" transform="1 0 0 0 1 0 0 0 1 90 90 5.5" printable="1"/>
  <item objectid="2" transform="1 0 0 0 1 0 0 0 1 306 100 5.5"/>
 </build></model>"#;

    #[test]
    fn every_object_goes_to_filament_one() {
        let (xml, plates) = single_material(SETTINGS.as_bytes()).unwrap();
        let xml = String::from_utf8(xml).unwrap();
        assert_eq!(xml.matches(r#"key="extruder" value="1""#).count(), 2);
        assert_eq!(xml.matches(r#"key="extruder""#).count(), 2);
        assert!(!xml.contains("bed_type") && !xml.contains("filament_maps"));
        assert!(xml.contains(r#"<metadata key="wall_loops" value="4"/>"#), "the designer's settings stay");
        assert!(xml.contains("K&amp;&quot;rper"));
        assert_eq!(plates.count, 2);
        assert_eq!(plates.of[&("2".to_owned(), 1)], 1);
    }

    /// Otherwise plate 2 of a smaller printer's project falls off the bed.
    #[test]
    fn plates_move_to_the_new_beds_grid() {
        let (_, plates) = single_material(SETTINGS.as_bytes()).unwrap();
        let moved = move_plates(MODEL.as_bytes(), &plates, (180.0, 180.0), (260.0, 260.0)).unwrap();
        let moved = String::from_utf8(moved).unwrap();
        assert!(moved.contains(r#"transform="1 0 0 0 1 0 0 0 1 130 130 5.5" printable="1""#), "{moved}");
        // 10 mm off the centre of plate 2, which starts at 312 mm.
        assert!(moved.contains(r#"transform="1 0 0 0 1 0 0 0 1 442 140 5.5""#), "{moved}");
        assert!(moved.contains(r#"p:UUID="i""#));
    }

    #[test]
    fn a_project_is_rewritten_and_its_pictures_stay() {
        let dir = tempfile::tempdir().unwrap();
        let (source, target) = (dir.path().join("a.3mf"), dir.path().join("b.3mf"));
        let mut archive = ZipWriter::new(File::create(&source).unwrap());
        for (name, content) in [
            (ROOT_MODEL, MODEL),
            (MODEL_SETTINGS, SETTINGS),
            (PROJECT_SETTINGS, r#"{"printable_area":["0x0","180x0","180x180","0x180"]}"#),
            ("Metadata/plate_2.png", "png"),
            ("Metadata/plate_1.gcode", "G1"),
            ("Metadata/plate_1.gcode.md5", "x"),
        ] {
            archive.start_file(name, SimpleFileOptions::default()).unwrap();
            archive.write_all(content.as_bytes()).unwrap();
        }
        archive.finish().unwrap();
        assert!(is_project(&source).unwrap());

        let settings = Preset::from_iter([("layer_height".to_owned(), json!("0.2"))]);
        prepare(&source, &target, &settings, (260.0, 260.0)).unwrap();
        let mut archive = ZipArchive::new(File::open(&target).unwrap()).unwrap();
        assert_eq!(archive.len(), 4);
        assert_eq!(read(&mut archive, PROJECT_SETTINGS).unwrap(), serde_json::to_vec_pretty(&settings).unwrap());
        assert!(String::from_utf8(read(&mut archive, ROOT_MODEL).unwrap()).unwrap().contains("442 140"));
        assert_eq!(read(&mut archive, "Metadata/plate_2.png").unwrap(), b"png");
    }
}
