//! Slices with the real OrcaSlicer CLI. Run it before changing a preset or
//! the slicer build:
//!
//! ```sh
//! ORCA_BIN=/path/to/orca-slicer KX_GOLDEN_MODEL=/path/to/razor-stand.3mf \
//!   cargo test -p kx-slicer --test golden -- --ignored
//! ```

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kx_core::ports::{SliceError, SliceFilament, SliceOutput, SliceRequest, SliceSource, Slicer};
use kx_slicer::{OrcaSlicer, SlicerConfig};
use kx_types::{
    ColorHex, DEFAULT_PROCESS_PRESET, FileId, FileKind, Matrix, Painting, PartKind, Scene, SceneObject, ScenePart,
    Settings,
};
use zip::write::SimpleFileOptions;

struct Sliced {
    output: SliceOutput,
    gcode: String,
    _work: tempfile::TempDir,
}

fn filament(color: &str) -> SliceFilament {
    SliceFilament { preset: "Anycubic PLA KX".into(), color: ColorHex::parse(color).ok(), settings: Settings::new() }
}

async fn slice(model: &Path, kind: FileKind, plate: u32) -> Result<Sliced, SliceError> {
    let source = SliceSource::File { path: model.to_owned(), kind, plate };
    slice_with(source, vec![filament("#75787B")], Settings::new()).await
}

async fn slice_with(
    source: SliceSource,
    filaments: Vec<SliceFilament>,
    process_settings: Settings,
) -> Result<Sliced, SliceError> {
    let slicer = OrcaSlicer::new(SlicerConfig {
        binary: std::env::var_os("ORCA_BIN").expect("ORCA_BIN names the slicer").into(),
        presets_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../presets"),
        timeout: Duration::from_secs(300),
    })
    .unwrap();
    let work = tempfile::tempdir().unwrap();
    let request = SliceRequest {
        source,
        process_preset: DEFAULT_PROCESS_PRESET.into(),
        process_settings,
        filaments,
        work_dir: work.path().to_owned(),
    };
    let output = slicer.slice(request).await?;
    let gcode = std::fs::read_to_string(&output.gcode_path).unwrap();
    Ok(Sliced { output, gcode, _work: work })
}

impl Sliced {
    fn header(&self, key: &str) -> &str {
        let prefix = format!("; {key} = ");
        self.gcode.lines().find_map(|l| l.strip_prefix(&prefix)).unwrap_or_else(|| panic!("no {key}"))
    }

    fn seconds(&self) -> f64 {
        let parts = self.header("estimated printing time (normal mode)").split_whitespace();
        parts
            .map(|part| {
                let (number, unit) = part.split_at(part.len() - 1);
                number.parse::<f64>().unwrap()
                    * [("d", 86400.0), ("h", 3600.0), ("m", 60.0), ("s", 1.0)]
                        .iter()
                        .find(|(u, _)| *u == unit)
                        .unwrap()
                        .1
            })
            .sum()
    }

    /// What a silently wrong preset would change.
    fn check_settings(&self) {
        assert_eq!(self.header("print_settings_id"), DEFAULT_PROCESS_PRESET);
        assert_eq!(self.header("printer_model"), "Anycubic Kobra X");
        assert_eq!(self.header("filament_colour"), "#75787B", "one filament");
        assert_eq!(self.header("curr_bed_type"), "Textured PEI Plate");
        assert!(self.gcode.contains("G9111 bedTemp=60"), "PLA on the textured plate");
        assert!(!self.gcode.lines().any(|l| l == "T1"));
    }

    /// The box the nozzle prints in.
    fn extent_x(&self) -> (f64, f64) {
        let body = self.gcode.split_once(";LAYER_CHANGE").unwrap().1;
        let xs = body
            .lines()
            .filter(|l| l.starts_with("G1 X") && l.contains(" E"))
            .filter_map(|l| l[4..].split_whitespace().next()?.parse::<f64>().ok());
        xs.fold((f64::MAX, f64::MIN), |(min, max), x| (min.min(x), max.max(x)))
    }
}

/// The reference is the same model sliced by the desktop build of 2.4.2-kx1.
#[tokio::test]
#[ignore = "needs the real slicer"]
async fn the_reference_model_matches_the_desktop_slicer() {
    let model = PathBuf::from(std::env::var_os("KX_GOLDEN_MODEL").expect("KX_GOLDEN_MODEL names the 3MF"));
    let sliced = slice(&model, FileKind::Model3mf, 1).await.unwrap();
    sliced.check_settings();
    let grams: f64 = sliced.header("total filament used [g]").parse().unwrap();
    println!("{} s, {grams} g", sliced.seconds());
    assert!((sliced.seconds() / 13_328.0 - 1.0).abs() < 0.01, "{} s", sliced.seconds());
    assert!((grams / 72.96 - 1.0).abs() < 0.01, "{grams} g");
    assert!(sliced.gcode.contains("; total layer number: 880"));
    assert!(sliced.gcode.contains("; thumbnail begin 230x110"));
    assert!(sliced.output.preview.is_some());
}

/// The extents of what each tool prints as part, by the feature comments.
fn extents(gcode: &str) -> [Option<[f64; 6]>; 4] {
    let mut found = [None; 4];
    let (mut tool, mut z, mut at, mut is_part) = (0, 0.0, [0.0; 2], false);
    for line in gcode.lines() {
        if let Some(height) = line.strip_prefix(";Z:") {
            z = height.parse().unwrap();
        } else if let Some(feature) = line.strip_prefix(";TYPE:") {
            is_part = !["Custom", "Skirt", "Brim", "Prime tower"].contains(&feature);
        } else if let Some(number) = line.strip_prefix('T').and_then(|t| t.parse().ok()) {
            tool = number;
        } else if line.starts_with("G1 X") {
            for word in line.split_whitespace() {
                let value = word[1..].parse().unwrap_or(0.0);
                match &word[..1] {
                    "X" => at[0] = value,
                    "Y" => at[1] = value,
                    "E" if value > 0.0 && is_part => {
                        let b: &mut [f64; 6] =
                            found[tool].get_or_insert([f64::MAX, f64::MIN, f64::MAX, f64::MIN, f64::MAX, f64::MIN]);
                        for (axis, value) in [at[0], at[1], z].into_iter().enumerate() {
                            b[axis * 2] = b[axis * 2].min(value);
                            b[axis * 2 + 1] = b[axis * 2 + 1].max(value);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    found
}

/// Two filaments, a painted face, a mirrored and turned object with a part of
/// its own, a hole and a setting of its own.
#[tokio::test]
#[ignore = "needs the real slicer"]
async fn a_scene_prints_where_and_with_what_it_says() {
    let dir = tempfile::tempdir().unwrap();
    let file: FileId = "0".repeat(64).parse().unwrap();
    let files = [(file.clone(), (stl(dir.path()), FileKind::ModelStl))].into();
    let part = |matrix: [f64; 12]| ScenePart {
        name: None,
        file_id: file.clone(),
        mesh: 0,
        matrix: Matrix(matrix),
        kind: PartKind::Normal,
        paint_index: None,
        settings: Settings::new(),
        painting: None,
    };
    let still = Matrix::default().0;
    let object = |x: f64, parts| SceneObject {
        name: "cube".into(),
        matrix: Matrix([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, x, 0.0, 0.0]),
        paint_index: 0,
        settings: Settings::new(),
        parts,
    };
    // The top of the first cube is the second filament's.
    let mut painted = part(still);
    painted.painting = Some(Painting { color: Some(vec![[2, 2, 2]]), ..Painting::default() });
    let mut hole = part([0.5, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, -1.0]);
    hole.kind = PartKind::Negative;
    // 10 mm further out on X, which the mirror turns to the left; twice as deep.
    let mut arm = part([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 10.0, 0.0, 0.0]);
    arm.paint_index = Some(1);
    // A peg on top of the last cube, the second filament's too.
    let mut peg = part([0.2, 0.0, 0.0, 0.0, 0.2, 0.0, 0.0, 0.0, 0.2, 8.0, 8.0, 20.0]);
    peg.paint_index = Some(1);
    let mut mirrored = object(-60.0, vec![arm]);
    mirrored.matrix = Matrix([-1.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.5, -60.0, 0.0, 0.0]);
    let scene = Scene {
        objects: vec![object(0.0, vec![painted]), object(40.0, vec![part(still), hole, peg]), mirrored],
        prime_tower: Some([60.0, 60.0]),
    };
    let settings = Settings::from([("wall_loops".into(), "5".into()), ("sparse_infill_density".into(), "30%".into())]);
    let source = SliceSource::Scene { scene, files };
    let sliced = slice_with(source, vec![filament("#FFFFFF"), filament("#000000")], settings).await.unwrap();
    assert_eq!((sliced.header("wall_loops"), sliced.header("sparse_infill_density")), ("5", "30%"));
    assert_eq!(sliced.header("filament_colour"), "#FFFFFF;#000000");
    assert!(sliced.output.preview.is_some());
    assert!(sliced.gcode.contains(";TYPE:Prime tower"));
    let [white, black, ..] = extents(&sliced.gcode);
    let is_near = |found: Option<[f64; 6]>, expected: [f64; 6]| {
        let found = found.unwrap();
        assert!(found.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1.0), "{found:?} is not {expected:?}");
    };
    is_near(white, [120.0, 180.0, 120.0, 140.0, 0.2, 20.0]);
    // From the mirrored arm, over the painted top, to the peg.
    is_near(black, [50.0, 180.0, 110.0, 150.0, 0.2, 24.0]);
}

const FACES: [[usize; 3]; 12] = [
    [0, 2, 1],
    [0, 3, 2],
    [4, 5, 6],
    [4, 6, 7],
    [0, 1, 5],
    [0, 5, 4],
    [1, 2, 6],
    [1, 6, 5],
    [2, 3, 7],
    [2, 7, 6],
    [3, 0, 4],
    [3, 4, 7],
];

/// A 20 mm cube standing on the origin's plane.
fn corners() -> [[f32; 3]; 8] {
    let (a, b) = (-10.0, 10.0);
    [[a, a, 0.0], [b, a, 0.0], [b, b, 0.0], [a, b, 0.0], [a, a, 20.0], [b, a, 20.0], [b, b, 20.0], [a, b, 20.0]]
}

fn stl(dir: &Path) -> PathBuf {
    let mut bytes = vec![0u8; 80];
    bytes.extend(12u32.to_le_bytes());
    for face in FACES {
        bytes.extend([0u8; 12]);
        for corner in face {
            bytes.extend(corners()[corner].iter().flat_map(|n| n.to_le_bytes()));
        }
        bytes.extend([0u8; 2]);
    }
    let path = dir.join("cube.stl");
    std::fs::write(&path, bytes).unwrap();
    path
}

/// A cube per position. With settings it is a project of another printer.
fn threemf(dir: &Path, positions: &[(f64, f64)], project: bool) -> PathBuf {
    let path = dir.join("cubes.3mf");
    let mut archive = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let vertices: String = corners().iter().map(|[x, y, z]| format!(r#"<vertex x="{x}" y="{y}" z="{z}"/>"#)).collect();
    let triangles: String =
        FACES.iter().map(|[a, b, c]| format!(r#"<triangle v1="{a}" v2="{b}" v3="{c}"/>"#)).collect();
    let items: String = positions
        .iter()
        .map(|(x, y)| format!(r#"<item objectid="1" transform="1 0 0 0 1 0 0 0 1 {x} {y} 0" printable="1"/>"#))
        .collect();
    let application = if project { r#"<metadata name="Application">BambuStudio-01.10.00.00</metadata>"# } else { "" };
    let model = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">{application}<resources><object id="1" type="model"><mesh><vertices>{vertices}</vertices><triangles>{triangles}</triangles></mesh></object></resources><build>{items}</build></model>"#
    );
    let types = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#;
    let mut files =
        vec![("[Content_Types].xml", types.to_owned()), ("_rels/.rels", rels.to_owned()), ("3D/3dmodel.model", model)];
    if project {
        let plates: String = (0..positions.len())
            .map(|n| format!(r#"<plate><metadata key="plater_id" value="{}"/><metadata key="bed_type" value="Cool Plate"/><model_instance><metadata key="object_id" value="1"/><metadata key="instance_id" value="{n}"/></model_instance></plate>"#, n + 1))
            .collect();
        let object = r#"<object id="1"><metadata key="name" value="cube"/><metadata key="extruder" value="2"/><part id="1" subtype="normal_part"><metadata key="name" value="cube"/></part></object>"#;
        files.push((
            "Metadata/model_settings.config",
            format!(r#"<?xml version="1.0" encoding="UTF-8"?><config>{object}{plates}</config>"#),
        ));
        let settings =
            r##"{"printable_area":["0x0","180x0","180x180","0x180"],"filament_colour":["#FFFFFF","#000000"]}"##;
        files.push(("Metadata/project_settings.config", settings.to_owned()));
    }
    for (name, content) in files {
        archive.start_file(name, SimpleFileOptions::default()).unwrap();
        archive.write_all(content.as_bytes()).unwrap();
    }
    archive.finish().unwrap();
    path
}

#[tokio::test]
#[ignore = "needs the real slicer"]
async fn a_bare_model_is_placed_on_the_plate() {
    let dir = tempfile::tempdir().unwrap();
    for (model, kind) in
        [(stl(dir.path()), FileKind::ModelStl), (threemf(dir.path(), &[(0.0, 0.0)], false), FileKind::Model3mf)]
    {
        let sliced = slice(&model, kind, 1).await.unwrap();
        sliced.check_settings();
        let (min, max) = sliced.extent_x();
        assert!(min > 0.0 && max < 260.0, "{kind}: {min}..{max}");
    }
}

/// Plate 2 of a project made for a 180 mm bed, 20 mm right of its centre.
#[tokio::test]
#[ignore = "needs the real slicer"]
async fn the_second_plate_of_a_smaller_printers_project_prints_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let model = threemf(dir.path(), &[(90.0, 90.0), (216.0 + 110.0, 90.0)], true);
    let sliced = slice(&model, FileKind::Model3mf, 2).await.unwrap();
    sliced.check_settings();
    let (min, max) = sliced.extent_x();
    assert!((138.0..142.0).contains(&min) && (158.0..162.0).contains(&max), "{min}..{max}");
}

#[tokio::test]
#[ignore = "needs the real slicer"]
async fn a_model_off_the_plate_is_the_models_fault() {
    let dir = tempfile::tempdir().unwrap();
    let model = threemf(dir.path(), &[(-200.0, 90.0)], true);
    let error = slice(&model, FileKind::Model3mf, 1).await.err().unwrap();
    assert!(matches!(error, SliceError::ModelInvalid(_)), "{error:?}");
}
