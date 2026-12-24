//! Writes a plate laid out by hand as a 3MF project the CLI slices in place.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use kx_core::mesh::{self, Geometry, Mesh, PAINT_ATTRIBUTES, paint_code};
use kx_types::{FileId, FileKind, Matrix, PaintRun, Scene, ScenePart, Settings};
use quick_xml::escape::escape;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::presets::Preset;
use crate::project::{MODEL_SETTINGS, PROJECT_SETTINGS, ProjectError, ROOT_MODEL};

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>"#;
const RELATIONS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#;

/// The files a scene's parts come from.
pub type Sources = HashMap<FileId, (PathBuf, FileKind)>;

#[derive(Debug, thiserror::Error)]
pub enum SceneError {
    #[error("{file}: {why}")]
    Model { file: String, why: String },
    #[error("{0} has no mesh {1}")]
    NoMesh(String, u32),
    #[error(transparent)]
    Write(#[from] ProjectError),
}

impl From<std::io::Error> for SceneError {
    fn from(error: std::io::Error) -> Self {
        Self::Write(error.into())
    }
}

impl From<zip::result::ZipError> for SceneError {
    fn from(error: zip::result::ZipError) -> Self {
        Self::Write(error.into())
    }
}

/// Writes `scene` to `target`, its origin in the middle of `bed`.
pub fn write(
    scene: &Scene,
    sources: &Sources,
    settings: &Preset,
    bed: (f64, f64),
    target: &Path,
) -> Result<(), SceneError> {
    let mut models: HashMap<&FileId, Geometry> = HashMap::new();
    for part in scene.objects.iter().flat_map(|o| &o.parts) {
        if !models.contains_key(&part.file_id) {
            let failed = |why: String| SceneError::Model { file: part.file_id.to_string(), why };
            let (path, kind) = sources.get(&part.file_id).ok_or_else(|| failed("is not there".to_owned()))?;
            models.insert(&part.file_id, mesh::read(path, *kind, "").map_err(failed)?);
        }
    }
    let mesh = |part: &ScenePart| {
        let mesh = models[&part.file_id].meshes.get(part.mesh as usize);
        mesh.ok_or_else(|| SceneError::NoMesh(part.file_id.to_string(), part.mesh))
    };

    let options = SimpleFileOptions::default().large_file(true);
    let mut archive = ZipWriter::new(BufWriter::new(File::create(target)?));
    for (name, content) in [("[Content_Types].xml", CONTENT_TYPES), ("_rels/.rels", RELATIONS)] {
        archive.start_file(name, options)?;
        archive.write_all(content.as_bytes())?;
    }

    // Each part is a resource, and its object puts them together: the ids
    // count up in that order.
    archive.start_file(ROOT_MODEL, options)?;
    let mut model = BufWriter::with_capacity(1 << 16, &mut archive);
    // The CLI refuses a project unless it says which version wrote it.
    write!(
        model,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:BambuStudio="http://schemas.bambulab.com/package/2021">
<metadata name="Application">BambuStudio-02.06.00.51</metadata><metadata name="OrcaSlicer">{}</metadata><metadata name="BambuStudio:3mfVersion">1</metadata>
<resources>"#,
        settings["version"].as_str().unwrap_or_default()
    )?;
    let mut config = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>");
    let (mut items, mut instances) = (String::new(), String::new());
    let mut id = 0;
    for object in &scene.objects {
        // The CLI ignores the filament of a part that is alone in its object.
        let own_paint = match object.parts.as_slice() {
            [only] => only.paint_index.unwrap_or(object.paint_index),
            _ => object.paint_index,
        };
        let (mut components, mut parts) = (String::new(), String::new());
        for part in &object.parts {
            id += 1;
            write_mesh(&mut model, id, mesh(part)?, part)?;
            components += &format!(r#"<component objectid="{id}" transform="{}"/>"#, transform(&part.matrix));
            parts += &format!(r#"<part id="{id}" subtype="{}">"#, part.kind);
            parts += &metadata("name", part.name.as_deref().unwrap_or(&object.name));
            // The place is in the component already.
            parts += &metadata("matrix", "1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1");
            if let Some(paint) = part.paint_index {
                parts += &metadata("extruder", &(paint + 1).to_string());
            }
            parts += &all_metadata(&part.settings);
            parts += "</part>";
        }
        id += 1;
        write!(model, r#"<object id="{id}" type="model"><components>{components}</components></object>"#)?;
        let centre = Matrix([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, bed.0 / 2.0, bed.1 / 2.0, 0.0]);
        let place = transform(&object.matrix.then(&centre));
        items += &format!(r#"<item objectid="{id}" transform="{place}" printable="1"/>"#);
        config += &format!(r#"<object id="{id}">"#);
        config += &metadata("name", &object.name);
        config += &metadata("extruder", &(own_paint + 1).to_string());
        config += &all_metadata(&object.settings);
        config += &parts;
        config += "</object>";
        instances += "<model_instance>";
        instances += &metadata("object_id", &id.to_string());
        instances += &metadata("instance_id", "0");
        instances += "</model_instance>";
    }
    write!(model, "</resources><build>{items}</build></model>")?;
    model.flush()?;
    drop(model);

    let plate = [metadata("plater_id", "1"), metadata("locked", "false")].concat();
    config += &format!("<plate>{plate}{instances}</plate></config>");
    for (name, content) in
        [(MODEL_SETTINGS, config.into_bytes()), (PROJECT_SETTINGS, serde_json::to_vec(settings).unwrap_or_default())]
    {
        archive.start_file(name, options)?;
        archive.write_all(&content)?;
    }
    archive.finish()?.flush()?;
    Ok(())
}

fn transform(matrix: &Matrix) -> String {
    matrix.0.map(|n| n.to_string()).join(" ")
}

fn metadata(key: &str, value: &str) -> String {
    format!(r#"<metadata key="{}" value="{}"/>"#, escape(key), escape(value))
}

fn all_metadata(settings: &Settings) -> String {
    settings.iter().map(|(key, value)| metadata(key, value)).collect()
}

fn write_mesh(output: &mut impl Write, id: u32, mesh: &Mesh, part: &ScenePart) -> std::io::Result<()> {
    write!(output, r#"<object id="{id}" type="model"><mesh><vertices>"#)?;
    for [x, y, z] in &mesh.vertices {
        write!(output, r#"<vertex x="{x}" y="{y}" z="{z}"/>"#)?;
    }
    write!(output, "</vertices><triangles>")?;
    let count = mesh.triangles.len();
    let painting = part.painting.clone().unwrap_or_default();
    let layers = [painting.supports, painting.seam, painting.color].map(|runs| runs.map(|runs| states(&runs, count)));
    for (index, [a, b, c]) in mesh.triangles.iter().enumerate() {
        write!(output, r#"<triangle v1="{a}" v2="{b}" v3="{c}""#)?;
        for ((attribute, layer), own) in PAINT_ATTRIBUTES.iter().zip(&layers).zip(&mesh.paint) {
            let code = match layer {
                Some(states) => paint_code(states[index]).into(),
                None => own.get(&(index as u32)).cloned().unwrap_or_default(),
            };
            if !code.is_empty() {
                write!(output, r#" {attribute}="{code}""#)?;
            }
        }
        write!(output, "/>")?;
    }
    writeln!(output, "</triangles></mesh></object>")
}

/// The state of each triangle.
fn states(runs: &[PaintRun], count: usize) -> Vec<u8> {
    let mut states = vec![0; count];
    for [start, length, state] in runs {
        let start = (*start as usize).min(count);
        let end = start.saturating_add(*length as usize).min(count);
        states[start..end].fill(*state as u8);
    }
    states
}

#[cfg(test)]
mod tests {
    use kx_types::{Painting, PartKind, SceneObject};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    /// What is written reads back the same.
    #[test]
    fn a_scene_survives_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let stl = dir.path().join("a.stl");
        let facet = "facet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\n";
        std::fs::write(&stl, format!("solid\n{facet}{}", facet.replace("0 1 0", "0 0 1"))).unwrap();
        let file_id: FileId = "0".repeat(64).parse().unwrap();
        let part = |kind, painting| ScenePart {
            name: None,
            file_id: file_id.clone(),
            mesh: 0,
            matrix: Matrix([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 3.0, 0.0, 0.0]),
            kind,
            paint_index: (kind == PartKind::Modifier).then_some(1),
            settings: Settings::new(),
            painting,
        };
        let painting = Painting { color: Some(vec![[1, 99, 3]]), ..Painting::default() };
        let object = SceneObject {
            name: "a \"b\" <c>".into(),
            matrix: Matrix([-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0, 10.0, -20.0, 0.0]),
            paint_index: 2,
            settings: Settings::from([("wall_loops".into(), "6".into())]),
            parts: vec![part(PartKind::Normal, Some(painting)), part(PartKind::Modifier, None)],
        };
        let scene = Scene { objects: vec![object.clone(), object], prime_tower: None };
        let sources = Sources::from([(file_id.clone(), (stl, FileKind::ModelStl))]);
        let settings = Preset::from_iter([
            ("version".to_owned(), json!("2.4.2")),
            ("printable_area".to_owned(), json!(["0x0", "260x0", "260x260", "0x260"])),
        ]);
        let target = dir.path().join("scene.3mf");
        write(&scene, &sources, &settings, (260.0, 260.0), &target).unwrap();

        let geometry = mesh::read(&target, FileKind::Model3mf, "").unwrap();
        assert_eq!((geometry.objects.len(), geometry.plates.len()), (2, 1));
        assert_eq!(geometry.plates[0][1].matrix, scene.objects[1].matrix, "around the middle of the plate");
        let object = &geometry.objects[1];
        assert_eq!((object.name.as_str(), object.paint_index), ("a \"b\" <c>", 2));
        assert_eq!(object.settings["wall_loops"], "6");
        let parts: Vec<_> = object.parts.iter().map(|p| (p.kind, p.paint_index, p.matrix.0[9])).collect();
        assert_eq!(parts, [(PartKind::Normal, None, 3.0), (PartKind::Modifier, Some(1), 3.0)]);
        let paint = &geometry.meshes[object.parts[0].mesh as usize].paint[2];
        assert_eq!((paint.len(), paint[&1].as_ref()), (1, "0C"));
    }
}
