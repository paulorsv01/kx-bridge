//! The path of the nozzle, read from G-code: for the pictures of a part and
//! for the web interface's preview.

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use serde::Serialize;

/// One straight move across the plate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Move {
    pub from: [f32; 2],
    pub to: [f32; 2],
    /// The top of the layer.
    pub z: f32,
    pub height: f32,
    pub width: f32,
    /// In mm/min.
    pub speed: f32,
    pub tool: u8,
    /// It leaves filament behind.
    pub extrudes: bool,
}

/// Calls `visit` with each move and the feature it belongs to, as the slicer
/// names it. The presets use relative extrusion and no arcs.
pub fn walk(gcode: &Path, mut visit: impl FnMut(&Move, &str)) -> io::Result<()> {
    let mut reader = BufReader::with_capacity(1 << 20, File::open(gcode)?);
    let mut line = Vec::new();
    let mut feature = String::new();
    let mut at =
        Move { from: [0.0; 2], to: [0.0; 2], z: 0.0, height: 0.2, width: 0.45, speed: 0.0, tool: 0, extrudes: false };
    while reader.read_until(b'\n', &mut line)? > 0 {
        let text = std::str::from_utf8(&line).unwrap_or_default().trim_end();
        if let Some(comment) = text.strip_prefix(';') {
            let (key, value) = comment.split_once(':').unwrap_or_default();
            let number = |old: f32| value.parse().unwrap_or(old);
            match key {
                "Z" => at.z = number(at.z),
                "HEIGHT" => at.height = number(at.height),
                "WIDTH" => at.width = number(at.width),
                "TYPE" => value.clone_into(&mut feature),
                _ => {}
            }
        } else if text.starts_with("G1 ") || text.starts_with("G0 ") {
            at.from = at.to;
            at.extrudes = false;
            for word in text.split(';').next().unwrap_or_default().split_ascii_whitespace().skip(1) {
                let Some(value) = word.get(1..).and_then(|v| v.parse::<f32>().ok()) else { continue };
                match word.as_bytes()[0] {
                    b'X' => at.to[0] = value,
                    b'Y' => at.to[1] = value,
                    b'E' => at.extrudes = value > 0.0,
                    b'F' => at.speed = value,
                    _ => {}
                }
            }
            if at.from != at.to {
                visit(&at, &feature);
            }
        } else if let Some(number) = text.strip_prefix('T').and_then(|t| t.parse().ok()) {
            at.tool = number;
        }
        line.clear();
    }
    Ok(())
}

/// Beyond this a browser runs out of memory. The rest is left out.
const MAX_MOVES: usize = 6_000_000;
/// Plate coordinates start this far below zero: the nozzle leaves the plate to purge.
const MARGIN_MM: f32 = 30.0;
/// Steps per mm of a coordinate, and of a line's width or height.
const STEPS: f32 = 200.0;
const FINE_STEPS: f32 = 100.0;

#[derive(Serialize)]
struct Layer {
    z: f32,
    /// How many moves come before it.
    start: usize,
}

/// The answer of `getFileToolpath`: a JSON header after its length, padded to
/// 4 bytes, and 16 bytes for each move in printing order: from and to (four
/// u16 in 1/200 mm, 30 mm below zero), the layer's top (u16 in 1/200 mm), the
/// speed (u16 in mm/min), the line's width and height (u8 in 1/100 mm), the
/// feature and the tool (u8). Feature 0 is travel.
pub fn encode(gcode: &Path) -> io::Result<Vec<u8>> {
    let mut features = vec!["Travel".to_owned()];
    let mut layers: Vec<Layer> = Vec::new();
    let (mut moves, mut count) = (Vec::new(), 0);
    walk(gcode, |step, feature| {
        // What the printer does on its own before the first layer has no height.
        if step.z <= 0.0 || count == MAX_MOVES {
            return;
        }
        if layers.last().is_none_or(|layer| (layer.z - step.z).abs() > 1e-4) {
            layers.push(Layer { z: step.z, start: count });
        }
        let feature = if step.extrudes {
            features.iter().position(|f| f == feature).unwrap_or_else(|| {
                features.push(feature.to_owned());
                features.len() - 1
            })
        } else {
            0
        };
        let place = |mm: f32| ((mm + MARGIN_MM) * STEPS).round() as u16;
        let fine = |mm: f32| (mm * FINE_STEPS).round() as u8;
        for value in [step.from[0], step.from[1], step.to[0], step.to[1]].map(place) {
            moves.extend(value.to_le_bytes());
        }
        moves.extend(((step.z * STEPS).round() as u16).to_le_bytes());
        moves.extend((step.speed.round() as u16).to_le_bytes());
        moves.extend([fine(step.width), fine(step.height), feature as u8, step.tool]);
        count += 1;
    })?;
    let header = serde_json::json!({ "features": features, "layers": layers, "moves": count });
    let mut bytes = framed(&header)?;
    bytes.append(&mut moves);
    Ok(bytes)
}

/// A JSON header after its length, padded to 4 bytes so that a browser can
/// read the numbers behind it in place.
pub(crate) fn framed(header: &impl Serialize) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; 4];
    serde_json::to_writer(&mut bytes, header)?;
    bytes.resize(bytes.len().next_multiple_of(4), b' ');
    let length = u32::try_from(bytes.len() - 4).map_err(io::Error::other)?;
    bytes[..4].copy_from_slice(&length.to_le_bytes());
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_carry_their_layer_feature_speed_and_tool() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.gcode");
        let gcode = "G1 X5 Y5 F600\n;LAYER_CHANGE\n;Z:0.2\n;HEIGHT:0.2\nG1 X10 Y10 F12000\n;TYPE:Outer wall\n;WIDTH:0.42\n\
                     G1 F3000\nG1 X20 E.5\nG1 E-.8\nT1\n;Z:0.4\n;TYPE:Prime tower\nG1 X20 Y30 E.5\n";
        std::fs::write(&path, gcode).unwrap();
        let bytes = encode(&path).unwrap();
        let header = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        let json: serde_json::Value = serde_json::from_slice(&bytes[4..4 + header]).unwrap();
        assert_eq!(json["features"], serde_json::json!(["Travel", "Outer wall", "Prime tower"]));
        assert_eq!(json["moves"], 3);
        assert_eq!(json["layers"][1]["start"], 2);
        let wall = &bytes[4 + header + 16..4 + header + 32];
        let short = |i: usize| u16::from_le_bytes([wall[i], wall[i + 1]]);
        assert_eq!([short(0), short(4), short(8), short(10)], [8000, 10_000, 40, 3000]);
        assert_eq!(wall[12..], [42, 20, 1, 0]);
        assert_eq!(bytes[bytes.len() - 1], 1, "the second tool");
    }
}
