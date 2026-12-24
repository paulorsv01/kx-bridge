//! The geometry of a stored model: what the web interface shows and the
//! slicer gets back once the plate is laid out.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

use kx_types::{FileKind, Matrix, PartKind, Settings};
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use serde::Serialize;

/// Beyond this a browser cannot show the model anyway.
const MAX_TRIANGLES: usize = 8_000_000;
const MAX_XML_BYTES: u64 = 2 << 30;
const MAX_DEPTH: u32 = 8;

/// The triangle attributes with what was painted on a mesh.
pub const PAINT_ATTRIBUTES: [&str; 3] = ["paint_supports", "paint_seam", "paint_color"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// By [`PAINT_ATTRIBUTES`]: the painted triangles and OrcaSlicer's code.
    pub paint: [BTreeMap<u32, Box<str>>; 3],
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Geometry {
    pub meshes: Vec<Mesh>,
    pub objects: Vec<Object>,
    /// What stands on each plate, around its centre.
    pub plates: Vec<Vec<Item>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Object {
    pub name: String,
    pub paint_index: u32,
    pub settings: Settings,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Part {
    pub name: Option<String>,
    pub mesh: u32,
    pub matrix: Matrix,
    pub kind: PartKind,
    pub paint_index: Option<u32>,
    pub settings: Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Item {
    pub object: u32,
    pub matrix: Matrix,
}

/// Reads a model, or says why it cannot be shown.
pub fn read(path: &Path, kind: FileKind, name: &str) -> Result<Geometry, String> {
    let geometry = match kind {
        FileKind::ModelStl => {
            let file = File::open(path).map_err(|e| e.to_string())?;
            let size = file.metadata().map_err(|e| e.to_string())?.len();
            stl(BufReader::with_capacity(1 << 20, file), size, name)?
        }
        _ => {
            let (zip, archive) = Archive::open(path)?;
            archive.geometry(zip, name)?
        }
    };
    if geometry.meshes.iter().all(|m| m.triangles.is_empty()) {
        return Err("the model is empty".to_owned());
    }
    Ok(geometry)
}

impl Mesh {
    /// The corners of its box after `matrix`.
    fn bounds(&self, matrix: &Matrix) -> Option<([f64; 3], [f64; 3])> {
        let mut points = self.vertices.iter().map(|v| matrix.apply(v.map(f64::from)));
        let first = points.next()?;
        Some(points.fold((first, first), |(min, max), p| {
            (std::array::from_fn(|i| min[i].min(p[i])), std::array::from_fn(|i| max[i].max(p[i])))
        }))
    }
}

impl Geometry {
    /// Puts the middle of a plate's items over its centre, resting on it.
    fn centre(&self, items: &mut [Item]) {
        let boxes = items.iter().flat_map(|item| {
            let parts = &self.objects[item.object as usize].parts;
            parts
                .iter()
                .filter_map(|part| self.meshes[part.mesh as usize].bounds(&part.matrix.then(&item.matrix)))
                .collect::<Vec<_>>()
        });
        let Some((min, max)) = boxes
            .reduce(|a, b| (std::array::from_fn(|i| a.0[i].min(b.0[i])), std::array::from_fn(|i| a.1[i].max(b.1[i]))))
        else {
            return;
        };
        for item in items {
            item.matrix.0[9] -= f64::midpoint(min[0], max[0]);
            item.matrix.0[10] -= f64::midpoint(min[1], max[1]);
            item.matrix.0[11] -= min[2];
        }
    }

    /// Calls `draw` with each triangle that prints on the first plate: its
    /// corners and its paint.
    pub(crate) fn walk_first_plate(&self, mut draw: impl FnMut([[f32; 3]; 3], usize)) {
        for item in self.plates.iter().take(1).flatten() {
            let object = &self.objects[item.object as usize];
            for part in object.parts.iter().filter(|part| part.kind == PartKind::Normal) {
                let mesh = &self.meshes[part.mesh as usize];
                let place = part.matrix.then(&item.matrix);
                let own = part.paint_index.unwrap_or(object.paint_index) as usize;
                let [.., painted] = &mesh.paint;
                for (index, corners) in mesh.triangles.iter().enumerate() {
                    let state = painted.get(&(index as u32)).map_or(0, |code| main_state(code));
                    let paint = if state == 0 { own } else { state as usize - 1 };
                    let corner = |c: u32| place.apply(mesh.vertices[c as usize].map(f64::from)).map(|n| n as f32);
                    draw(corners.map(corner), paint);
                }
            }
        }
    }

    /// The answer of `getFileGeometry`: a JSON header after its length, padded
    /// to 4 bytes, and then each mesh's vertices (3 floats), triangles
    /// (3 indices) and one byte per triangle for each layer of paint it has.
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        #[derive(Serialize)]
        struct MeshHeader {
            vertices: usize,
            triangles: usize,
            painted: Vec<&'static str>,
        }
        #[derive(Serialize)]
        struct Header<'a> {
            meshes: Vec<MeshHeader>,
            objects: &'a [Object],
            plates: &'a [Vec<Item>],
        }
        let painted = |mesh: &Mesh| -> Vec<&'static str> {
            let layers = ["supports", "seam", "color"].into_iter().zip(&mesh.paint);
            layers.filter(|(_, paint)| !paint.is_empty()).map(|(name, _)| name).collect()
        };
        let header = Header {
            meshes: self
                .meshes
                .iter()
                .map(|m| MeshHeader { vertices: m.vertices.len(), triangles: m.triangles.len(), painted: painted(m) })
                .collect(),
            objects: &self.objects,
            plates: &self.plates,
        };
        let mut bytes = crate::toolpath::framed(&header)?;
        for mesh in &self.meshes {
            bytes.extend(mesh.vertices.iter().flatten().flat_map(|n| n.to_le_bytes()));
            bytes.extend(mesh.triangles.iter().flatten().flat_map(|n| n.to_le_bytes()));
            for paint in mesh.paint.iter().filter(|p| !p.is_empty()) {
                let start = bytes.len();
                bytes.resize(start + mesh.triangles.len(), 0);
                for (triangle, code) in paint {
                    if let Some(byte) = bytes[start..].get_mut(*triangle as usize) {
                        *byte = main_state(code);
                    }
                }
            }
            bytes.resize(bytes.len().next_multiple_of(4), 0);
        }
        Ok(bytes)
    }
}

/// OrcaSlicer's code for a triangle painted as a whole.
pub fn paint_code(state: u8) -> String {
    match state {
        0 => String::new(),
        1 | 2 => format!("{:X}", state << 2),
        _ => format!("{:X}C", state - 3),
    }
}

/// The state that covers most leaves of a painted triangle. The code is a tree
/// written backwards, one hex digit a node: its two low bits say into how many
/// more parts than one the triangle is split, the others which sides are split
/// or the leaf's state.
fn main_state(code: &str) -> u8 {
    let mut digits = code.bytes().rev().filter_map(|b| char::from(b).to_digit(16));
    let mut area = [0.0f32; 32];
    // Shares of the triangle still to read, the next one last.
    let mut open = vec![1.0f32];
    while let Some(share) = open.pop() {
        let Some(digit) = digits.next() else { break };
        let sides = digit & 3;
        if sides == 0 {
            let state = if digit >> 2 == 3 { 3 + digits.next().unwrap_or(0) } else { digit >> 2 };
            area[state as usize % 32] += share;
        } else {
            open.extend(std::iter::repeat_n(share / (sides + 1) as f32, sides as usize + 1));
        }
    }
    let best = (0..32).max_by(|a, b| area[*a].total_cmp(&area[*b])).unwrap_or(0);
    best as u8
}

// ----- STL ------------------------------------------------------------------

fn stl(mut source: impl BufRead, size: u64, name: &str) -> Result<Geometry, String> {
    let mut head = Vec::new();
    source.by_ref().take(84).read_to_end(&mut head).map_err(|e| e.to_string())?;
    let count = head.get(80..84).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let mut mesh = Welder::default();
    if count > 0 && size == 84 + u64::from(count) * 50 {
        let mut facet = [0; 50];
        for _ in 0..count {
            source.read_exact(&mut facet).map_err(|e| e.to_string())?;
            let float = |i: usize| f32::from_le_bytes([facet[i], facet[i + 1], facet[i + 2], facet[i + 3]]);
            mesh.add(std::array::from_fn(|v| std::array::from_fn(|axis| float(12 + v * 12 + axis * 4))))?;
        }
    } else {
        let mut corners = Vec::with_capacity(3);
        for line in head.chain(source).split(b'\n') {
            let line = line.map_err(|e| e.to_string())?;
            let line = String::from_utf8_lossy(&line);
            let Some(vertex) = line.trim_start().strip_prefix("vertex") else { continue };
            let numbers: Vec<f32> = vertex.split_ascii_whitespace().filter_map(|n| n.parse().ok()).collect();
            corners.push(<[f32; 3]>::try_from(numbers).map_err(|_| "the STL has a broken vertex")?);
            if let Ok(facet) = <[[f32; 3]; 3]>::try_from(corners.as_slice()) {
                mesh.add(facet)?;
                corners.clear();
            }
        }
    }
    let part = Part {
        name: None,
        mesh: 0,
        matrix: Matrix::default(),
        kind: PartKind::Normal,
        paint_index: None,
        settings: Settings::new(),
    };
    let object = Object { name: name.to_owned(), paint_index: 0, settings: Settings::new(), parts: vec![part] };
    let mut geometry = Geometry { meshes: vec![mesh.mesh], objects: vec![object], plates: Vec::new() };
    let mut items = vec![Item { object: 0, matrix: Matrix::default() }];
    geometry.centre(&mut items);
    geometry.plates.push(items);
    Ok(geometry)
}

/// An STL repeats each corner for every triangle around it.
#[derive(Default)]
struct Welder {
    mesh: Mesh,
    known: HashMap<[u32; 3], u32>,
}

impl Welder {
    fn add(&mut self, corners: [[f32; 3]; 3]) -> Result<(), String> {
        if corners.iter().flatten().any(|n| !n.is_finite()) {
            return Err("the STL has a coordinate that is not a number".to_owned());
        }
        let triangle = corners.map(|corner| {
            // Adding zero turns -0 into 0.
            *self.known.entry(corner.map(|n| (n + 0.0).to_bits())).or_insert_with(|| {
                self.mesh.vertices.push(corner);
                self.mesh.vertices.len() as u32 - 1
            })
        });
        push(&mut self.mesh, triangle)
    }
}

/// Keeps triangles that have an area by their corners.
fn push(mesh: &mut Mesh, triangle: [u32; 3]) -> Result<(), String> {
    let [a, b, c] = triangle;
    if a != b && b != c && a != c {
        mesh.triangles.push(triangle);
    }
    if mesh.triangles.len() > MAX_TRIANGLES { Err("the model has too many triangles".to_owned()) } else { Ok(()) }
}

// ----- 3MF ------------------------------------------------------------------

/// An object in one of the archive's model files.
type Id = (String, u32);

#[derive(Default)]
struct Shape {
    mesh: Option<u32>,
    components: Vec<(Id, Matrix)>,
    name: Option<String>,
}

type Zip = zip::ZipArchive<File>;

struct Archive {
    root: String,
    shapes: HashMap<Id, Shape>,
    build: Vec<(Id, Matrix)>,
    geometry: Geometry,
}

/// What `model_settings.config` says about an object or a part.
#[derive(Default)]
struct Described {
    settings: Settings,
    kind: Option<PartKind>,
}

#[derive(Default)]
struct Project {
    objects: HashMap<u32, (Described, HashMap<u32, Described>)>,
    /// For each plate, its objects and which copy of each.
    plates: Vec<Vec<(u32, usize)>>,
}

fn attribute(tag: &BytesStart<'_>, name: &str) -> Option<String> {
    let attribute = tag.try_get_attribute(name).ok()??;
    attribute.normalized_value(XmlVersion::default()).ok().map(|v| v.into_owned())
}

fn number<T: std::str::FromStr>(tag: &BytesStart<'_>, name: &str) -> Option<T> {
    attribute(tag, name)?.trim().parse().ok()
}

fn matrix(tag: &BytesStart<'_>) -> Result<Matrix, String> {
    let Some(text) = attribute(tag, "transform") else { return Ok(Matrix::default()) };
    let numbers: Vec<f64> = text.split_ascii_whitespace().filter_map(|n| n.parse().ok()).collect();
    <[f64; 12]>::try_from(numbers).map(Matrix).map_err(|_| "the 3MF has a broken transform".to_owned())
}

impl Archive {
    fn open(path: &Path) -> Result<(Zip, Self), String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let zip = Zip::new(file).map_err(|e| e.to_string())?;
        let models: Vec<String> = zip.file_names().flatten().map(|n| n.to_string()).collect();
        let is_model = |name: &&String| name.to_ascii_lowercase().ends_with(".model");
        let root = models
            .iter()
            .find(|n| n.eq_ignore_ascii_case("3D/3dmodel.model"))
            .or_else(|| models.iter().find(is_model))
            .ok_or("the 3MF holds no model")?
            .clone();
        Ok((zip, Self { root, shapes: HashMap::new(), build: Vec::new(), geometry: Geometry::default() }))
    }

    fn geometry(mut self, mut zip: Zip, name: &str) -> Result<Geometry, String> {
        let mut pending = vec![self.root.clone()];
        let mut seen = Vec::new();
        while let Some(path) = pending.pop() {
            if seen.contains(&path) {
                continue;
            }
            let xml = zip.by_name(&path).map_err(|_| format!("the 3MF lacks {path}"))?;
            pending.extend(self.model(&path, BufReader::with_capacity(1 << 16, xml.take(MAX_XML_BYTES)))?);
            seen.push(path);
        }
        let mut entry = |name: &str| {
            let mut bytes = Vec::new();
            zip.by_name(name).ok()?.take(MAX_XML_BYTES).read_to_end(&mut bytes).ok()?;
            Some(bytes)
        };
        let project = entry("Metadata/model_settings.config").map(|xml| Project::parse(&xml)).unwrap_or_default();
        let bed = entry("Metadata/project_settings.config").and_then(|json| bed_size(&json));
        self.arrange(&project, bed, name)?;
        Ok(self.geometry)
    }

    /// Reads one model file and returns the others it refers to.
    fn model(&mut self, path: &str, xml: impl BufRead) -> Result<Vec<String>, String> {
        let mut reader = quick_xml::Reader::from_reader(xml);
        let (mut others, mut buffer) = (Vec::new(), Vec::new());
        let (mut id, mut shape, mut mesh, mut scale) = (0u32, Shape::default(), Mesh::default(), 1.0f32);
        loop {
            match reader.read_event_into(&mut buffer).map_err(|e| format!("broken XML in the 3MF: {e}"))? {
                Event::Eof => break,
                Event::Start(tag) | Event::Empty(tag) => match tag.local_name().as_ref() {
                    "model" => scale = unit(&attribute(&tag, "unit").unwrap_or_default()),
                    "object" => {
                        id = number(&tag, "id").ok_or("the 3MF has an object without an id")?;
                        shape = Shape { name: attribute(&tag, "name").filter(|n| !n.is_empty()), ..Shape::default() };
                    }
                    "vertex" => {
                        let axis = |name| number::<f32>(&tag, name).filter(|n| n.is_finite()).map(|n| n * scale);
                        let (Some(x), Some(y), Some(z)) = (axis("x"), axis("y"), axis("z")) else {
                            return Err("the 3MF has a broken vertex".to_owned());
                        };
                        mesh.vertices.push([x, y, z]);
                    }
                    "triangle" => triangle(&mut mesh, &tag)?,
                    "component" => {
                        let target = number(&tag, "objectid").ok_or("the 3MF has a broken component")?;
                        let file = tag.attributes().flatten().find(|a| a.key.local_name().as_ref() == "path");
                        let file = file.map(|a| a.value.trim_start_matches('/').to_owned());
                        others.extend(file.clone());
                        let place = scaled(matrix(&tag)?, scale);
                        shape.components.push(((file.unwrap_or_else(|| path.to_owned()), target), place));
                    }
                    "item" if path == self.root => {
                        let target = number(&tag, "objectid").ok_or("the 3MF has a broken build item")?;
                        self.build.push(((path.to_owned(), target), scaled(matrix(&tag)?, scale)));
                    }
                    _ => {}
                },
                Event::End(tag) if tag.local_name().as_ref() == "object" => {
                    if !mesh.triangles.is_empty() {
                        shape.mesh = Some(self.geometry.meshes.len() as u32);
                        self.geometry.meshes.push(std::mem::take(&mut mesh));
                        if self.geometry.meshes.iter().map(|m| m.triangles.len()).sum::<usize>() > MAX_TRIANGLES {
                            return Err("the model has too many triangles".to_owned());
                        }
                    }
                    mesh = Mesh::default();
                    self.shapes.insert((path.to_owned(), id), std::mem::take(&mut shape));
                }
                _ => {}
            }
            buffer.clear();
        }
        Ok(others)
    }

    /// The meshes of an object, each with the id a project knows its part by.
    fn parts(&self, id: &Id, place: &Matrix, part: u32, depth: u32, found: &mut Vec<(u32, u32, Matrix)>) {
        let Some(shape) = self.shapes.get(id).filter(|_| depth < MAX_DEPTH) else { return };
        if let Some(mesh) = shape.mesh {
            found.push((part, mesh, *place));
        }
        for (target, matrix) in &shape.components {
            let part = if depth == 0 { target.1 } else { part };
            self.parts(target, &matrix.then(place), part, depth + 1, found);
        }
    }

    fn arrange(&mut self, project: &Project, bed: Option<[f64; 2]>, name: &str) -> Result<(), String> {
        if self.build.is_empty() {
            let mut loose: Vec<Id> = self.shapes.keys().filter(|(path, _)| *path == self.root).cloned().collect();
            loose.sort();
            self.build = loose.into_iter().map(|id| (id, Matrix::default())).collect();
        }
        let mut objects: HashMap<Id, u32> = HashMap::new();
        let mut copies: HashMap<u32, usize> = HashMap::new();
        let mut plates = vec![Vec::new(); project.plates.len().max(1)];
        for (id, place) in self.build.clone() {
            let object = if let Some(object) = objects.get(&id) {
                *object
            } else {
                let Some(object) = self.object(&id, project, name) else { continue };
                self.geometry.objects.push(object);
                let index = self.geometry.objects.len() as u32 - 1;
                objects.insert(id.clone(), index);
                index
            };
            let copy = copies.entry(id.1).or_default();
            let plate = project.plates.iter().position(|items| items.contains(&(id.1, *copy)));
            *copy += 1;
            // An object outside every plate would not print either.
            let Some(plate) = plate.or(project.plates.is_empty().then_some(0)) else { continue };
            plates[plate].push(Item { object, matrix: place });
        }
        let columns = (plates.len() as f64).sqrt().ceil() as usize;
        for (index, items) in plates.iter_mut().enumerate() {
            if let (Some([width, depth]), false) = (bed, project.plates.is_empty()) {
                // Plates lie on a grid, a fifth of a bed apart.
                let (column, row) = ((index % columns) as f64, (index / columns) as f64);
                for item in items {
                    item.matrix.0[9] -= width * (column * 1.2 + 0.5);
                    item.matrix.0[10] -= depth * (0.5 - row * 1.2);
                }
            } else {
                self.geometry.centre(items);
            }
        }
        self.geometry.plates = plates;
        Ok(())
    }

    fn object(&self, id: &Id, project: &Project, fallback: &str) -> Option<Object> {
        let mut found = Vec::new();
        self.parts(id, &Matrix::default(), id.1, 0, &mut found);
        if found.is_empty() {
            return None;
        }
        let described = project.objects.get(&id.1);
        let own = described.map(|(object, _)| &object.settings);
        let part = |(part, mesh, matrix): (u32, u32, Matrix)| {
            let described = described.and_then(|(_, parts)| parts.get(&part));
            let settings = described.map(|d| d.settings.clone()).unwrap_or_default();
            Part {
                name: settings.get("name").cloned(),
                mesh,
                matrix,
                kind: described.and_then(|d| d.kind).unwrap_or_default(),
                paint_index: extruder(&settings),
                settings,
            }
        };
        let name = own.and_then(|s| s.get("name")).or(self.shapes.get(id)?.name.as_ref()).cloned();
        Some(Object {
            name: name.unwrap_or_else(|| fallback.to_owned()),
            paint_index: own.and_then(extruder).unwrap_or(0),
            settings: own.cloned().unwrap_or_default(),
            parts: found.into_iter().map(part).collect(),
        })
    }
}

/// Filaments count from 1, and 0 means the object's own.
fn extruder(settings: &Settings) -> Option<u32> {
    settings.get("extruder")?.parse::<u32>().ok()?.checked_sub(1)
}

fn triangle(mesh: &mut Mesh, tag: &BytesStart<'_>) -> Result<(), String> {
    let mut corners = [0u32; 3];
    let index = mesh.triangles.len() as u32;
    for attribute in tag.attributes().flatten() {
        let value = attribute.value.as_ref();
        let key = attribute.key.as_ref();
        if let Some(corner) = ["v1", "v2", "v3"].iter().position(|name| *name == key) {
            corners[corner] = value.parse().map_err(|_| "the 3MF has a broken triangle")?;
        } else if let Some(layer) = PAINT_ATTRIBUTES.iter().position(|name| *name == key)
            && !value.is_empty()
            && value.bytes().all(|b| b.is_ascii_hexdigit())
        {
            mesh.paint[layer].insert(index, value.into());
        }
    }
    if corners.iter().any(|c| *c as usize >= mesh.vertices.len()) {
        return Err("the 3MF has a triangle without its corners".to_owned());
    }
    push(mesh, corners)?;
    if mesh.triangles.len() as u32 == index {
        mesh.paint.iter_mut().for_each(|paint| drop(paint.remove(&index)));
    }
    Ok(())
}

fn unit(name: &str) -> f32 {
    match name {
        "micron" => 0.001,
        "centimeter" => 10.0,
        "inch" => 25.4,
        "foot" => 304.8,
        "meter" => 1000.0,
        _ => 1.0,
    }
}

fn scaled(mut matrix: Matrix, scale: f32) -> Matrix {
    matrix.0[9..].iter_mut().for_each(|n| *n *= f64::from(scale));
    matrix
}

fn bed_size(json: &[u8]) -> Option<[f64; 2]> {
    let project: serde_json::Value = serde_json::from_slice(json).ok()?;
    let corners = project["printable_area"].as_array()?.iter().map(|point| {
        let (x, y) = point.as_str()?.split_once('x')?;
        Some([x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?])
    });
    let corners = corners.collect::<Option<Vec<_>>>()?;
    let extent = |axis: usize| {
        let of = corners.iter().map(|c| c[axis]);
        of.clone().fold(f64::MIN, f64::max) - of.fold(f64::MAX, f64::min)
    };
    (corners.len() > 2).then(|| [extent(0), extent(1)])
}

impl Project {
    fn parse(xml: &[u8]) -> Self {
        let mut project = Self::default();
        let mut reader = quick_xml::Reader::from_reader(xml);
        let mut buffer = Vec::new();
        let (mut object, mut part) = (None::<u32>, None::<u32>);
        let mut instance = None::<(u32, usize)>;
        while let Ok(event) = reader.read_event_into(&mut buffer) {
            match event {
                Event::Eof => break,
                Event::Start(tag) | Event::Empty(tag) => match tag.name().as_ref() {
                    "object" => object = number(&tag, "id"),
                    "part" => {
                        part = number(&tag, "id");
                        if let (Some(object), Some(part)) = (object, part) {
                            let kind = attribute(&tag, "subtype").and_then(|k| k.parse().ok());
                            let parts = &mut project.objects.entry(object).or_default().1;
                            parts.entry(part).or_default().kind = kind;
                        }
                    }
                    "plate" => project.plates.push(Vec::new()),
                    "model_instance" => instance = Some((0, 0)),
                    "metadata" => {
                        let (Some(key), Some(value)) = (attribute(&tag, "key"), attribute(&tag, "value")) else {
                            continue;
                        };
                        if let Some((id, copy)) = &mut instance {
                            match key.as_str() {
                                "object_id" => *id = value.parse().unwrap_or(0),
                                "instance_id" => *copy = value.parse().unwrap_or(0),
                                _ => {}
                            }
                        } else if let Some(object) = object {
                            let (own, parts) = project.objects.entry(object).or_default();
                            let target = part.map_or(own, |part| parts.entry(part).or_default());
                            target.settings.insert(key, value);
                        }
                    }
                    _ => {}
                },
                Event::End(tag) => match tag.name().as_ref() {
                    "object" => object = None,
                    "part" => part = None,
                    "model_instance" => {
                        if let (Some(item), Some(plate)) = (instance.take(), project.plates.last_mut()) {
                            plate.push(item);
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
            buffer.clear();
        }
        project
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::model::tests::project_3mf;

    fn tetrahedron(size: f32) -> Vec<u8> {
        let corners = [[0.0, 0.0, 0.0], [size, 0.0, 0.0], [0.0, size, 0.0], [0.0, 0.0, size]];
        let faces = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        let mut stl = vec![0; 80];
        stl.extend(4u32.to_le_bytes());
        for face in faces {
            stl.extend([0; 12]);
            stl.extend(face.iter().flat_map(|c: &usize| corners[*c]).flat_map(f32::to_le_bytes));
            stl.extend([0; 2]);
        }
        stl
    }

    #[test]
    fn an_stl_is_welded_and_stands_on_the_centre() {
        let read = |bytes: &[u8], name| stl(bytes, bytes.len() as u64, name).unwrap();
        let geometry = read(&tetrahedron(10.0), "wedge");
        assert_eq!((geometry.meshes[0].vertices.len(), geometry.meshes[0].triangles.len()), (4, 4));
        assert_eq!(geometry.plates[0][0].matrix.0[9..], [-5.0, -5.0, 0.0]);
        let text =
            "solid a\nfacet normal 0 0 1\nouter loop\nvertex 0 0 5\nvertex 1 0 5\nvertex 0 1 5\nendloop\nendfacet\n";
        let geometry = read(text.as_bytes(), "a");
        assert_eq!(geometry.meshes[0].triangles, [[0, 1, 2]]);
        assert_eq!(geometry.plates[0][0].matrix.0[11], -5.0);
    }

    const TRIANGLES: &str = r#"<vertices><vertex x="0" y="0" z="0"/><vertex x="2" y="0" z="0"/><vertex x="0" y="2" z="0"/><vertex x="0" y="0" z="2"/></vertices>
        <triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3" paint_color="0C" paint_supports="4"/></triangles>"#;

    /// A project as OrcaSlicer saves it: the meshes in another file, two
    /// parts, and a second copy of the object on the second plate.
    #[test]
    fn an_orca_project_keeps_its_parts_plates_and_paint() {
        let root = r#"<model unit="millimeter" xmlns:p="x"><resources><object id="3"><components>
            <component p:path="/3D/Objects/a.model" objectid="1" transform="1 0 0 0 1 0 0 0 1 5 0 0"/>
            <component p:path="/3D/Objects/a.model" objectid="2"/></components></object></resources>
            <build><item objectid="3" transform="1 0 0 0 1 0 0 0 1 90 90 0"/><item objectid="3" transform="1 0 0 0 1 0 0 0 1 316 90 0"/></build></model>"#;
        let part = format!(
            r#"<model><resources><object id="1"><mesh>{TRIANGLES}</mesh></object><object id="2"><mesh>{TRIANGLES}</mesh></object></resources></model>"#
        );
        let settings = r#"<config><object id="3"><metadata key="name" value="Box"/><metadata key="extruder" value="2"/><metadata key="wall_loops" value="5"/>
            <part id="1" subtype="normal_part"><metadata key="extruder" value="4"/></part><part id="2" subtype="modifier_part"/></object>
            <plate><model_instance><metadata key="object_id" value="3"/><metadata key="instance_id" value="0"/></model_instance></plate>
            <plate><model_instance><metadata key="object_id" value="3"/><metadata key="instance_id" value="1"/></model_instance></plate></config>"#;
        let file = project_3mf(&[
            ("3D/3dmodel.model", root.as_bytes()),
            ("3D/Objects/a.model", part.as_bytes()),
            ("Metadata/model_settings.config", settings.as_bytes()),
            ("Metadata/project_settings.config", br#"{"printable_area":["0x0","180x0","180x180","0x180"]}"#),
        ]);
        let geometry = read(file.path(), FileKind::Model3mf, "file").unwrap();
        let [object] = geometry.objects.as_slice() else { panic!("one object") };
        assert_eq!((object.name.as_str(), object.paint_index), ("Box", 1));
        assert_eq!(object.settings["wall_loops"], "5");
        let parts: Vec<_> = object.parts.iter().map(|p| (p.kind, p.paint_index, p.matrix.0[9])).collect();
        assert_eq!(parts, [(PartKind::Normal, Some(3), 5.0), (PartKind::Modifier, None, 0.0)]);
        let places: Vec<_> = geometry.plates.iter().map(|p| (p.len(), p[0].matrix.0[9])).collect();
        assert_eq!(places, [(1, 0.0), (1, 10.0)], "around each plate's centre");
        assert_eq!(geometry.meshes[0].paint[2][&1].as_ref(), "0C");
        let mut printed = Vec::new();
        geometry.walk_first_plate(|corners, paint| printed.push((corners[0][0], paint)));
        assert_eq!(printed, [(5.0, 3), (5.0, 2)], "the first plate, without its modifier");

        let bytes = geometry.encode().unwrap();
        let header = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        let json: serde_json::Value = serde_json::from_slice(&bytes[4..4 + header]).unwrap();
        assert_eq!(json["meshes"][0]["painted"], serde_json::json!(["supports", "color"]));
        let paint = 4 + header + 4 * 12 + 2 * 12;
        assert_eq!(bytes[paint..paint + 4], [0, 1, 0, 3]);
    }

    #[test]
    fn a_plain_3mf_in_inches_is_converted_and_centred() {
        let model = format!(
            r#"<model unit="inch"><resources><object id="1" name="Wedge"><mesh>{TRIANGLES}</mesh></object></resources><build><item objectid="1" transform="1 0 0 0 1 0 0 0 1 1 1 1"/></build></model>"#
        );
        let file = project_3mf(&[("3D/3dmodel.model", model.as_bytes())]);
        let geometry = read(file.path(), FileKind::Model3mf, "file").unwrap();
        assert_eq!(geometry.objects[0].name, "Wedge");
        assert_eq!(geometry.meshes[0].vertices[1][0], 50.8);
        let centre = geometry.plates[0][0].matrix.0[9..].to_vec();
        assert!((centre[0] + 25.4).abs() < 1e-3 && centre[2].abs() < 1e-3, "{centre:?}");
    }

    #[test]
    fn paint_codes_match_orcaslicers() {
        assert_eq!([0, 1, 2, 3, 4].map(paint_code), ["", "4", "8", "0C", "1C"]);
        for state in 1..=8 {
            assert_eq!(main_state(&paint_code(state)), state);
        }
        // Split in four, three quarters of it state 2.
        assert_eq!(main_state("48883"), 2);
    }

    #[test]
    fn a_triangle_without_its_corners_is_an_error() {
        let model = r#"<model><resources><object id="1"><mesh><vertices/><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object></resources></model>"#;
        let file = project_3mf(&[("3D/3dmodel.model", model.as_bytes())]);
        assert!(read(file.path(), FileKind::Model3mf, "file").is_err());
    }
}
