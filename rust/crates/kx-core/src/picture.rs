//! Draws the part from its G-code: as it stands on the bed, in the colour of
//! its filament. The PNG also says how high each pixel is, so that a client
//! can show the part as printed so far.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Cursor};
use std::path::Path;

use image::imageops::{self, FilterType};
use image::{DynamicImage, GrayImage, ImageFormat, Luma, Rgba, RgbaImage};
use kx_types::ColorHex;

const SIZE: u32 = 768;
/// Drawn larger and scaled down, for smooth edges.
const CANVAS: u32 = SIZE * 2;
const MARGIN: f32 = 24.0;
const GREY: ColorHex = ColorHex::from_rgb(0x9A, 0xA5, 0xAB);

/// The camera stands in front of the bed, to its right and above it.
const YAW: f32 = 0.6;
const ELEVATION: f32 = 0.45;

/// The PNG chunk with the heights: a grey PNG of the same size, where 0 is no
/// part and 255 is its top.
const HEIGHTS: &[u8; 4] = b"kxHt";

/// A PNG of the part on a transparent ground, or `None` when nothing in the
/// file is part of one. `colors` has one entry per tool.
pub fn render(gcode: &Path, colors: &[Option<ColorHex>]) -> io::Result<Option<Vec<u8>>> {
    let mut bounds = Bounds::default();
    walk(gcode, |bead| {
        bounds.top = bounds.top.max(bead.z);
        for z in [bead.z, bead.z - bead.height] {
            bounds.add(project([bead.from[0], bead.from[1], z]));
            bounds.add(project([bead.to[0], bead.to[1], z]));
        }
    })?;
    let Some(view) = bounds.view() else { return Ok(None) };
    let mut canvas = Canvas::new(colors);
    walk(gcode, |bead| canvas.bead(bead, &view))?;
    let heights = png(canvas.heights())?;
    let mut picture = png(imageops::resize(&canvas.pixels, SIZE, SIZE, FilterType::Triangle))?;
    let end = picture.len() - IEND_BYTES;
    picture.splice(end..end, chunk(*HEIGHTS, &heights));
    Ok(Some(picture))
}

fn png(image: impl Into<DynamicImage>) -> io::Result<Vec<u8>> {
    let mut png = Cursor::new(Vec::new());
    image.into().write_to(&mut png, ImageFormat::Png).map_err(io::Error::other)?;
    Ok(png.into_inner())
}

/// The last chunk, which has no data.
const IEND_BYTES: usize = 12;

fn chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut crc = crc32fast::Hasher::new();
    crc.update(&kind);
    crc.update(data);
    let length = u32::try_from(data.len()).unwrap_or_default().to_be_bytes();
    [&length[..], &kind, data, &crc.finalize().to_be_bytes()].concat()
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

/// Calls `draw` with each extrusion of the part. The presets use relative
/// extrusion and no arcs.
fn walk(gcode: &Path, mut draw: impl FnMut(&Bead)) -> io::Result<()> {
    let mut reader = BufReader::with_capacity(1 << 20, File::open(gcode)?);
    let mut line = Vec::new();
    let (mut at, mut z, mut height, mut width) = ([0.0f32; 2], 0.0, 0.2, 0.45);
    let (mut part, mut outer, mut tool) = (false, false, 0);
    while reader.read_until(b'\n', &mut line)? > 0 {
        let text = std::str::from_utf8(&line).unwrap_or_default().trim_end();
        if let Some(comment) = text.strip_prefix(';') {
            let (key, value) = comment.split_once(':').unwrap_or_default();
            let number = |old: f32| value.parse().unwrap_or(old);
            match key {
                "Z" => z = number(z),
                "HEIGHT" => height = number(height),
                "WIDTH" => width = number(width),
                "TYPE" => {
                    part =
                        !["Custom", "Skirt", "Brim", "Prime tower"].contains(&value) && !value.starts_with("Support");
                    outer = ["Outer wall", "Overhang wall"].contains(&value);
                }
                _ => {}
            }
        } else if text.starts_with("G1 ") || text.starts_with("G0 ") {
            let (mut to, mut extrudes) = (at, false);
            for word in text.split(';').next().unwrap_or_default().split_ascii_whitespace().skip(1) {
                let Some(value) = word.get(1..).and_then(|v| v.parse::<f32>().ok()) else { continue };
                match word.as_bytes()[0] {
                    b'X' => to[0] = value,
                    b'Y' => to[1] = value,
                    b'E' => extrudes = value > 0.0,
                    _ => {}
                }
            }
            if part && extrudes && to != at {
                draw(&Bead { from: at, to, z, height, width, outer, tool });
            }
            at = to;
        } else if let Some(number) = text.strip_prefix('T').and_then(|t| t.parse().ok()) {
            tool = number;
        }
        line.clear();
    }
    Ok(())
}

/// A point as the camera sees it: right, up and away, in millimetres.
fn project([x, y, z]: [f32; 3]) -> [f32; 3] {
    let away = y * YAW.cos() - x * YAW.sin();
    [
        x * YAW.cos() + y * YAW.sin(),
        z * ELEVATION.cos() + away * ELEVATION.sin(),
        away * ELEVATION.cos() - z * ELEVATION.sin(),
    ]
}

#[derive(Default)]
struct Bounds {
    corners: Option<([f32; 2], [f32; 2])>,
    top: f32,
}

/// Fits the part into the canvas.
struct View {
    /// Pixels per millimetre.
    scale: f32,
    center: [f32; 2],
    top: f32,
}

impl Bounds {
    fn add(&mut self, [u, v, _]: [f32; 3]) {
        let (low, high) = self.corners.get_or_insert(([u, v], [u, v]));
        *low = [low[0].min(u), low[1].min(v)];
        *high = [high[0].max(u), high[1].max(v)];
    }

    fn view(self) -> Option<View> {
        let (low, high) = self.corners?;
        let extent = (high[0] - low[0]).max(high[1] - low[1]).max(1.0);
        #[expect(clippy::cast_precision_loss, reason = "a small constant")]
        let scale = (CANVAS as f32 - 2.0 * MARGIN) / extent;
        Some(View { scale, center: [f32::midpoint(low[0], high[0]), f32::midpoint(low[1], high[1])], top: self.top })
    }
}

struct Canvas {
    pixels: RgbaImage,
    depth: Vec<f32>,
    height: Vec<u8>,
    colors: Vec<[f32; 3]>,
}

/// How a surface looks.
#[derive(Clone, Copy)]
struct Paint {
    color: Rgba<u8>,
    height: u8,
}

impl Canvas {
    fn new(colors: &[Option<ColorHex>]) -> Self {
        let [r, g, b] = colors.iter().flatten().next().unwrap_or(&GREY).rgb();
        // Black filament needs some light to show its shape.
        let lit = |color: &Option<ColorHex>| {
            color.unwrap_or(GREY).rgb().map(|c| 48.0 + f32::from(c) * (255.0 - 48.0) / 255.0)
        };
        let pixels = (CANVAS * CANVAS) as usize;
        Self {
            // Transparent, but in the part's colour: scaling mixes the edges.
            pixels: RgbaImage::from_pixel(CANVAS, CANVAS, Rgba([r, g, b, 0])),
            depth: vec![f32::INFINITY; pixels],
            height: vec![0; pixels],
            colors: colors.iter().map(lit).collect(),
        }
    }

    /// One pixel for each of the picture's.
    fn heights(&self) -> GrayImage {
        let at = |x: u32, y: u32| self.height[(y * CANVAS + x) as usize];
        GrayImage::from_fn(SIZE, SIZE, |x, y| {
            let (x, y) = (x * 2, y * 2);
            Luma([at(x, y).max(at(x + 1, y)).max(at(x, y + 1)).max(at(x + 1, y + 1))])
        })
    }

    fn bead(&mut self, bead: &Bead, view: &View) {
        let Bead { from, to, z, height, width, outer, tool } = *bead;
        let along = [to[0] - from[0], to[1] - from[1]];
        let length = along[0].hypot(along[1]);
        let mut normal = [-along[1] / length, along[0] / length];
        let half = [normal[0] * width / 2.0, normal[1] * width / 2.0];
        let corner = |p: [f32; 2], side: f32| [p[0] + half[0] * side, p[1] + half[1] * side, z];
        self.quad(
            [corner(from, 1.0), corner(to, 1.0), corner(to, -1.0), corner(from, -1.0)],
            self.paint(tool, 1.0, z / view.top),
            view,
        );
        if !outer {
            return;
        }
        // The side that shows is the one that faces the camera.
        let facing = |n: [f32; 2]| n[0] * YAW.sin() - n[1] * YAW.cos();
        if facing(normal) < 0.0 {
            normal = [-normal[0], -normal[1]];
        }
        let sideways = normal[0] * YAW.cos() + normal[1] * YAW.sin();
        let light = 0.5 + 0.18 * facing(normal) - 0.26 * sideways;
        let edge = |p: [f32; 2], z: f32| [p[0] + normal[0] * width / 2.0, p[1] + normal[1] * width / 2.0, z];
        let paint = self.paint(tool, light, z / view.top);
        self.quad([edge(from, z), edge(to, z), edge(to, z - height), edge(from, z - height)], paint, view);
    }

    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to 0..=255")]
    fn paint(&self, tool: usize, light: f32, height: f32) -> Paint {
        let color = self.colors.get(tool).copied().unwrap_or(GREY.rgb().map(f32::from));
        let [r, g, b] = color.map(|c| (c * light).clamp(0.0, 255.0) as u8);
        Paint { color: Rgba([r, g, b, 255]), height: (height * 255.0).ceil().clamp(1.0, 255.0) as u8 }
    }

    fn quad(&mut self, corners: [[f32; 3]; 4], paint: Paint, view: &View) {
        #[expect(clippy::cast_precision_loss, reason = "a small constant")]
        let middle = CANVAS as f32 / 2.0;
        let [a, b, c, d] = corners.map(|corner| {
            let [u, v, away] = project(corner);
            [middle + (u - view.center[0]) * view.scale, middle - (v - view.center[1]) * view.scale, away]
        });
        self.triangle([a, b, c], paint);
        self.triangle([a, c, d], paint);
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "pixel positions, clamped to the canvas"
    )]
    fn triangle(&mut self, [a, b, c]: [[f32; 3]; 3], paint: Paint) {
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area.abs() < f32::EPSILON {
            return;
        }
        let span = |i: usize| {
            let low = a[i].min(b[i]).min(c[i]).floor().max(0.0) as u32;
            let high = (a[i].max(b[i]).max(c[i]).ceil().max(0.0) as u32).min(CANVAS - 1);
            low..=high
        };
        for y in span(1) {
            for x in span(0) {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let wb = ((px - a[0]) * (c[1] - a[1]) - (py - a[1]) * (c[0] - a[0])) / area;
                let wc = ((b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0])) / area;
                if wb < 0.0 || wc < 0.0 || wb + wc > 1.0 {
                    continue;
                }
                let away = a[2] + wb * (b[2] - a[2]) + wc * (c[2] - a[2]);
                let pixel = (y * CANVAS + x) as usize;
                if away < self.depth[pixel] {
                    self.depth[pixel] = away;
                    self.height[pixel] = paint.height;
                    self.pixels.put_pixel(x, y, paint.color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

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

        let start = png.windows(4).position(|w| w == HEIGHTS).unwrap() + 4;
        let heights = image::load_from_memory(&png[start..]).unwrap().into_luma8();
        assert_eq!(heights.dimensions(), (SIZE, SIZE));
        let height = |y: u32| heights.get_pixel(SIZE / 2, y).0[0];
        assert_eq!((height(0), heights.pixels().map(|p| p.0[0]).max()), (0, Some(255)));
        assert!((100..160).contains(&height(SIZE * 55 / 100)), "{}", height(SIZE * 55 / 100));
    }

    #[test]
    fn a_file_without_a_part_has_no_picture() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.gcode");
        std::fs::write(&path, "G1 X1 Y1 E1\n;TYPE:Custom\nG1 X9 E1\n").unwrap();
        assert_eq!(render(&path, &[]).unwrap(), None);
    }
}
