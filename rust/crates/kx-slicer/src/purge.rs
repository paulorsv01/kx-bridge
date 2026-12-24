//! How much filament to purge between two colours, as OrcaSlicer's desktop app
//! calculates it. The CLI takes the volumes from the project.

use kx_types::ColorHex;

/// What stays in the nozzle, in mm³.
const NOZZLE_VOLUME: f64 = 79.0;

/// The volumes in mm³, from each colour (rows) to each other (columns).
pub fn matrix(colors: &[ColorHex]) -> Vec<String> {
    let volume = |from: usize, to: usize| if from == to { 0.0 } else { volume(colors[from], colors[to]) };
    let pairs = (0..colors.len()).flat_map(|from| (0..colors.len()).map(move |to| (from, to)));
    pairs.map(|(from, to)| volume(from, to).round().to_string()).collect()
}

/// Covering a dark colour with a light one takes the most.
fn volume(from: ColorHex, to: ColorHex) -> f64 {
    let channels = |c: ColorHex| c.rgb().map(|n| f64::from(n) / 255.0);
    let luminance = |[r, g, b]: [f64; 3]| r * 0.3 + g * 0.59 + b * 0.11;
    let (from, to) = (channels(from), channels(to));
    // Hue and saturation as a point, further out the brighter the colour.
    let point = |rgb: [f64; 3]| {
        let (hue, saturation, value) = hsv(rgb);
        (hue.cos() * saturation * value, hue.sin() * saturation * value, value)
    };
    let (a, b) = (point(from), point(to));
    let mut tint = (a.0 - b.0).hypot(a.1 - b.1).min(1.2);
    let brighter = luminance(to) - luminance(from);
    let light = if brighter >= 0.0 {
        brighter.powf(0.7) * 560.0
    } else {
        tint = tint.min(0.67 * b.2 + 0.33 * a.2);
        -brighter * 80.0
    };
    let tint = 230.0 * tint;
    // The third side of a triangle with 120 degrees between these two.
    (tint * tint + light * light + tint * light).sqrt().max(60.0) + NOZZLE_VOLUME
}

/// The hue in radians, and saturation and value from 0 to 1.
fn hsv([r, g, b]: [f64; 3]) -> (f64, f64, f64) {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let range = max - min;
    let sixth = if range == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / range).rem_euclid(6.0)
    } else if max == g {
        (b - r) / range + 2.0
    } else {
        (r - g) / range + 4.0
    };
    (sixth * std::f64::consts::FRAC_PI_3, if max == 0.0 { 0.0 } else { range / max }, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_light_colour_after_a_dark_one_purges_most() {
        let colors = ["#000000", "#FFFFFF", "#F0F0F0"].map(|c| ColorHex::parse(c).unwrap());
        let matrix: Vec<i32> = matrix(&colors).iter().map(|v| v.parse().unwrap()).collect();
        assert_eq!([matrix[0], matrix[4], matrix[8]], [0, 0, 0]);
        // 560 and 80 for the whole range of light, plus what the nozzle holds.
        assert_eq!((matrix[1], matrix[3]), (639, 159));
        assert_eq!(matrix[5], 139, "the least");
    }
}
