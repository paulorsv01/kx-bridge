//! Draws the part from its G-code or its model: as it stands on the bed, in
//! the colour of its filament.

use std::io::{self, Cursor};
use std::path::Path;

use image::imageops::{self, FilterType};
use image::{ImageFormat, Rgba, RgbaImage};
use kx_types::ColorHex;

use crate::mesh::Geometry;
use crate::toolpath::{self, Move};

const SIZE: u32 = 768;
/// Drawn larger and scaled down, for smooth edges.
const CANVAS: u32 = SIZE * 2;
const MIDDLE: f32 = CANVAS as f32 / 2.0;
const MARGIN: f32 = 24.0;
const GREY: ColorHex = ColorHex::from_rgb(0x9A, 0xA5, 0xAB);

/// The camera stands in front of the bed, to its right and above it.
const YAW: f32 = 0.6;
const ELEVATION: f32 = 0.45;

/// A PNG of the part on a transparent ground, or `None` when nothing in the
/// file is part of one. `colors` has one entry per tool.
pub fn render(gcode: &Path, colors: &[Option<ColorHex>]) -> io::Result<Option<Vec<u8>>> {
    let mut bounds = Bounds::default();
    walk(gcode, |bead| {
        for z in [bead.z, bead.z - bead.height] {
            bounds.add([bead.from[0], bead.from[1], z]);
            bounds.add([bead.to[0], bead.to[1], z]);
        }
    })?;
    let Some(view) = bounds.view() else { return Ok(None) };
    let mut canvas = Canvas::new(colors, view);
    walk(gcode, |bead| canvas.bead(bead))?;
    canvas.encode().map(Some)
}

/// The same picture of a model's first plate. `colors` has one entry per paint.
pub(crate) fn render_model(geometry: &Geometry, colors: &[Option<ColorHex>]) -> io::Result<Option<Vec<u8>>> {
    let mut bounds = Bounds::default();
    geometry.walk_first_plate(|corners, _| corners.into_iter().for_each(|corner| bounds.add(corner)));
    let Some(view) = bounds.view() else { return Ok(None) };
    let mut canvas = Canvas::new(colors, view);
    geometry.walk_first_plate(|corners, paint| canvas.facet(corners, paint));
    canvas.encode().map(Some)
}

/// One straight extrusion of the part.
struct Bead {
    from: [f32; 2],
    to: [f32; 2],
    /// Its top.
    z: f32,
    height: f32,
    width: f32,
    /// On the outside of the part, so its side shows.
    outer: bool,
    tool: usize,
}

/// Calls `draw` with each extrusion of the part.
fn walk(gcode: &Path, mut draw: impl FnMut(&Bead)) -> io::Result<()> {
    toolpath::walk(gcode, |step, feature| {
        let is_part =
            !["", "Custom", "Skirt", "Brim", "Prime tower"].contains(&feature) && !feature.starts_with("Support");
        if step.extrudes && is_part {
            let Move { from, to, z, height, width, tool, .. } = *step;
            let outer = ["Outer wall", "Overhang wall"].contains(&feature);
            draw(&Bead { from, to, z, height, width, outer, tool: tool.into() });
        }
    })
}

/// A point or a direction as the camera sees it: right, up and away, in
/// millimetres.
fn project([x, y, z]: [f32; 3]) -> [f32; 3] {
    let away = y * YAW.cos() - x * YAW.sin();
    [
        x * YAW.cos() + y * YAW.sin(),
        z * ELEVATION.cos() + away * ELEVATION.sin(),
        away * ELEVATION.cos() - z * ELEVATION.sin(),
    ]
}

/// Turns a surface's normal to the side that shows.
fn facing(normal: [f32; 3]) -> [f32; 3] {
    let [_, _, away] = project(normal);
    if away > 0.0 { normal.map(|n| -n) } else { normal }
}

/// How bright a surface is. The light comes from above, the left and the front,
/// and an underside still gets some.
fn light([x, y, z]: [f32; 3]) -> f32 {
    let front = x * YAW.sin() - y * YAW.cos();
    let right = x * YAW.cos() + y * YAW.sin();
    (0.5 + 0.5 * z + 0.18 * front - 0.26 * right).max(0.25)
}

#[derive(Default)]
struct Bounds {
    corners: Option<([f32; 2], [f32; 2])>,
}

/// Fits the part into the canvas.
struct View {
    /// Pixels per millimetre.
    scale: f32,
    center: [f32; 2],
}

impl Bounds {
    fn add(&mut self, point: [f32; 3]) {
        let [u, v, _] = project(point);
        let (low, high) = self.corners.get_or_insert(([u, v], [u, v]));
        *low = [low[0].min(u), low[1].min(v)];
        *high = [high[0].max(u), high[1].max(v)];
    }

    fn view(self) -> Option<View> {
        let (low, high) = self.corners?;
        let extent = (high[0] - low[0]).max(high[1] - low[1]).max(1.0);
        let scale = 2.0 * (MIDDLE - MARGIN) / extent;
        Some(View { scale, center: [f32::midpoint(low[0], high[0]), f32::midpoint(low[1], high[1])] })
    }
}

struct Canvas {
    view: View,
    pixels: RgbaImage,
    depth: Vec<f32>,
    colors: Vec<[f32; 3]>,
}

impl Canvas {
    fn new(colors: &[Option<ColorHex>], view: View) -> Self {
        let [r, g, b] = colors.iter().flatten().next().unwrap_or(&GREY).rgb();
        // Black filament needs some light to show its shape.
        let lit = |color: &Option<ColorHex>| {
            color.unwrap_or(GREY).rgb().map(|c| 48.0 + f32::from(c) * (255.0 - 48.0) / 255.0)
        };
        Self {
            view,
            // Transparent, but in the part's colour: scaling mixes the edges.
            pixels: RgbaImage::from_pixel(CANVAS, CANVAS, Rgba([r, g, b, 0])),
            depth: vec![f32::INFINITY; (CANVAS * CANVAS) as usize],
            colors: colors.iter().map(lit).collect(),
        }
    }

    fn encode(&self) -> io::Result<Vec<u8>> {
        let picture = imageops::resize(&self.pixels, SIZE, SIZE, FilterType::Triangle);
        let mut png = Cursor::new(Vec::new());
        picture.write_to(&mut png, ImageFormat::Png).map_err(io::Error::other)?;
        Ok(png.into_inner())
    }

    fn bead(&mut self, bead: &Bead) {
        let Bead { from, to, z, height, width, outer, tool } = *bead;
        let along = [to[0] - from[0], to[1] - from[1]];
        let length = along[0].hypot(along[1]);
        let normal = facing([-along[1] / length, along[0] / length, 0.0]);
        let edge = |p: [f32; 2], side: f32, z: f32| {
            [p[0] + normal[0] * width / 2.0 * side, p[1] + normal[1] * width / 2.0 * side, z]
        };
        let top = self.paint(tool, [0.0, 0.0, 1.0]);
        self.quad([edge(from, 1.0, z), edge(to, 1.0, z), edge(to, -1.0, z), edge(from, -1.0, z)], top);
        if outer {
            let (side, low) = (self.paint(tool, normal), z - height);
            self.quad([edge(from, 1.0, z), edge(to, 1.0, z), edge(to, 1.0, low), edge(from, 1.0, low)], side);
        }
    }

    /// A triangle of a model.
    fn facet(&mut self, [a, b, c]: [[f32; 3]; 3], paint: usize) {
        let [u, v] = [b, c].map(|corner| [corner[0] - a[0], corner[1] - a[1], corner[2] - a[2]]);
        let normal = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let length = normal.iter().map(|n| n * n).sum::<f32>().sqrt();
        let color = self.paint(paint, facing(normal.map(|n| n / length)));
        let corners = [a, b, c].map(|corner| self.place(corner));
        self.triangle(corners, color);
    }

    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to 0..=255")]
    fn paint(&self, tool: usize, normal: [f32; 3]) -> Rgba<u8> {
        let color = self.colors.get(tool).copied().unwrap_or(GREY.rgb().map(f32::from));
        let [r, g, b] = color.map(|c| (c * light(normal)).clamp(0.0, 255.0) as u8);
        Rgba([r, g, b, 255])
    }

    /// A point on the canvas, in pixels, and how far away it is.
    fn place(&self, point: [f32; 3]) -> [f32; 3] {
        let View { scale, center, .. } = self.view;
        let [u, v, away] = project(point);
        [MIDDLE + (u - center[0]) * scale, MIDDLE - (v - center[1]) * scale, away]
    }

    fn quad(&mut self, corners: [[f32; 3]; 4], color: Rgba<u8>) {
        let [a, b, c, d] = corners.map(|corner| self.place(corner));
        self.triangle([a, b, c], color);
        self.triangle([a, c, d], color);
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "pixel positions, clamped to the canvas"
    )]
    fn triangle(&mut self, [a, b, c]: [[f32; 3]; 3], color: Rgba<u8>) {
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area.abs() < f32::EPSILON {
            return;
        }
        let pixels = |low: f32, high: f32| {
            let last = (high.ceil().max(0.0) as u32).min(CANVAS - 1);
            low.floor().max(0.0) as u32..=last
        };
        for y in pixels(a[1].min(b[1]).min(c[1]), a[1].max(b[1]).max(c[1])) {
            let py = y as f32 + 0.5;
            // Only the pixels between two edges: a model has long thin triangles.
            let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
            for (p, q) in [(a, b), (b, c), (c, a)] {
                if (p[1] <= py) != (q[1] <= py) {
                    let x = p[0] + (py - p[1]) * (q[0] - p[0]) / (q[1] - p[1]);
                    (left, right) = (left.min(x), right.max(x));
                }
            }
            for x in pixels(left, right) {
                let px = x as f32 + 0.5;
                let wb = ((px - a[0]) * (c[1] - a[1]) - (py - a[1]) * (c[0] - a[0])) / area;
                let wc = ((b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0])) / area;
                if wb < 0.0 || wc < 0.0 || wb + wc > 1.0 {
                    continue;
                }
                let away = a[2] + wb * (b[2] - a[2]) + wc * (c[2] - a[2]);
                let depth = &mut self.depth[(y * CANVAS + x) as usize];
                if away < *depth {
                    *depth = away;
                    self.pixels.put_pixel(x, y, color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use kx_types::FileKind;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::mesh;
    use crate::model::tests::project_3mf;

    /// A 10 mm square tube, 20 mm tall, beside a skirt that must not show.
    fn tube(dir: &Path) -> std::path::PathBuf {
        use std::fmt::Write as _;
        let mut gcode = String::from(";TYPE:Skirt\nG1 X0 Y0\nG1 X200 Y200 E1\n");
        for layer in 1..=100 {
            let z = f64::from(layer) * 0.2;
            write!(gcode, ";Z:{z:.1}\n;HEIGHT:0.2\nG1 X100 Y100 F15000\n;TYPE:Outer wall\n;WIDTH:0.5\n").unwrap();
            gcode.push_str("G1 X110 Y100 E.3\nG1 X110 Y110 E.3\nG1 X100 Y110 E.3\nG1 X100 Y100 E.3\nG1 E-.8 F1800\n");
        }
        let path = dir.join("tube.gcode");
        std::fs::write(&path, gcode).unwrap();
        path
    }

    #[test]
    fn a_part_fills_the_picture_in_its_filament_colour() {
        let dir = tempfile::tempdir().unwrap();
        let png = render(&tube(dir.path()), &[ColorHex::parse("#C81E1E").ok()]).unwrap().unwrap();
        let picture = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(picture.dimensions(), (SIZE, SIZE));
        let [r, g, b, a] = picture.get_pixel(SIZE / 2, SIZE / 2).0;
        assert!(a == 255 && r > 2 * g && r > 2 * b, "a red wall, not {:?}", [r, g, b, a]);
        assert_eq!(picture.get_pixel(20, SIZE / 2).0[3], 0, "the skirt would reach the sides");
        let rows = |y: u32| (0..SIZE).any(|x| picture.get_pixel(x, y).0[3] > 0);
        assert!(rows(20) && rows(SIZE - 21), "it is as tall as the picture");
    }

    /// A red block with a blue one behind it, seen from their corner.
    #[test]
    fn a_model_is_lit_and_shows_all_objects_in_their_colours() {
        let corners = |x: u8, y: u8, z: u8| format!(r#"<vertex x="{x}" y="{y}" z="{z}"/>"#);
        let vertices: String = (0..8).map(|i| corners(i % 2 * 10, i / 2 % 2 * 10, i / 4 * 10)).collect();
        let sides = [[0, 1, 5, 4], [1, 3, 7, 5], [3, 2, 6, 7], [2, 0, 4, 6], [4, 5, 7, 6], [0, 2, 3, 1]];
        let triangle = |a: u8, b: u8, c: u8| format!(r#"<triangle v1="{a}" v2="{b}" v3="{c}"/>"#);
        let triangles: String = sides.iter().map(|[a, b, c, d]| triangle(*a, *b, *c) + &triangle(*a, *c, *d)).collect();
        let mesh = format!("<mesh><vertices>{vertices}</vertices><triangles>{triangles}</triangles></mesh>");
        let model = format!(
            r#"<model><resources><object id="1">{mesh}</object><object id="2">{mesh}</object></resources><build>
            <item objectid="1"/><item objectid="2" transform="1 0 0 0 1 0 0 0 1 0 40 0"/></build></model>"#
        );
        let settings = r#"<config><object id="2"><metadata key="extruder" value="2"/></object></config>"#;
        let file = project_3mf(&[
            ("3D/3dmodel.model", model.as_bytes()),
            ("Metadata/model_settings.config", settings.as_bytes()),
        ]);
        let geometry = mesh::read(file.path(), FileKind::Model3mf, "").unwrap();
        let colors = [ColorHex::parse("#C81E1E").ok(), ColorHex::parse("#1E1EC8").ok()];
        let png = render_model(&geometry, &colors).unwrap().unwrap();
        let picture = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!((picture.dimensions(), picture.get_pixel(0, 0).0[3]), ((SIZE, SIZE), 0));
        let shades = |channel: usize| {
            let solid = picture.pixels().filter(|p| p.0[3] == 255 && p.0[channel] / 2 > p.0[2 - channel]);
            solid.map(|p| p.0[channel]).collect::<std::collections::BTreeSet<_>>()
        };
        for channel in [0, 2] {
            let shades = shades(channel);
            let (dark, bright) = (shades.first().unwrap(), shades.last().unwrap());
            assert!(*bright > 200 && *dark < 150, "the top and the sides differ: {shades:?}");
        }
    }

    #[test]
    fn a_file_without_a_part_has_no_picture() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.gcode");
        std::fs::write(&path, "G1 X1 Y1 E1\n;TYPE:Custom\nG1 X9 E1\n").unwrap();
        assert_eq!(render(&path, &[]).unwrap(), None);
    }
}
