//! Adds the preview the printer's screen shows. The OrcaSlicer CLI never
//! writes one: it would need OpenGL.

use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Cursor, Write};
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageFormat, RgbaImage};

/// The size in the Kobra X machine preset (`thumbnails = 230x110/PNG`).
const WIDTH: u32 = 230;
const HEIGHT: u32 = 110;
const LINE: usize = 78;

/// Scales a plate picture to the screen's size, on a transparent ground.
pub fn for_screen(png: &[u8]) -> Option<Vec<u8>> {
    let picture = image::load_from_memory_with_format(png, ImageFormat::Png).ok()?;
    let picture = picture.resize(WIDTH, HEIGHT, FilterType::Triangle).into_rgba8();
    let mut canvas = RgbaImage::new(WIDTH, HEIGHT);
    let (x, y) = ((WIDTH - picture.width()) / 2, (HEIGHT - picture.height()) / 2);
    imageops::overlay(&mut canvas, &picture, i64::from(x), i64::from(y));
    let mut png = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(canvas).write_to(&mut png, ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// Copies the G-code with a thumbnail block after its header, where the
/// desktop app writes it.
pub fn insert(gcode: &Path, png: &[u8], target: &Path) -> io::Result<()> {
    let mut reader = BufReader::new(File::open(gcode)?);
    let mut writer = BufWriter::new(File::create(target)?);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? > 0 {
        writer.write_all(&line)?;
        if line.trim_ascii_end() == b"; HEADER_BLOCK_END" {
            write_block(&mut writer, png)?;
            break;
        }
        line.clear();
    }
    io::copy(&mut reader, &mut writer)?;
    writer.flush()
}

fn write_block(writer: &mut impl Write, png: &[u8]) -> io::Result<()> {
    let encoded = STANDARD.encode(png);
    write!(writer, "\n; THUMBNAIL_BLOCK_START\n\n;\n; thumbnail begin {WIDTH}x{HEIGHT} {}\n", encoded.len())?;
    for chunk in encoded.as_bytes().chunks(LINE) {
        writer.write_all(b"; ")?;
        writer.write_all(chunk)?;
        writer.write_all(b"\n")?;
    }
    write!(writer, "; thumbnail end\n;\n\n; THUMBNAIL_BLOCK_END\n")
}

#[cfg(test)]
pub(crate) mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    pub(crate) fn picture(width: u32, height: u32) -> Vec<u8> {
        let mut png = Cursor::new(Vec::new());
        RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 30, 255]))
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        png.into_inner()
    }

    #[test]
    fn a_plate_picture_fits_the_screen_without_distortion() {
        let screen = image::load_from_memory(&for_screen(&picture(512, 512)).unwrap()).unwrap().into_rgba8();
        assert_eq!(screen.dimensions(), (WIDTH, HEIGHT));
        assert_eq!(screen.get_pixel(0, 55).0[3], 0, "the sides stay empty");
        assert_eq!(screen.get_pixel(115, 55).0, [200, 30, 30, 255]);
        assert_eq!(for_screen(b"not a picture"), None);
    }

    #[test]
    fn the_block_follows_the_header() {
        let dir = tempfile::tempdir().unwrap();
        let (source, target) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::write(&source, "; HEADER_BLOCK_START\n; HEADER_BLOCK_END\nG1 X1\n").unwrap();
        insert(&source, &[7u8; 100], &target).unwrap();
        let text = std::fs::read_to_string(&target).unwrap();
        let (before, after) = text.split_once("; thumbnail begin 230x110 136\n").unwrap();
        assert!(before.starts_with("; HEADER_BLOCK_START\n; HEADER_BLOCK_END\n"));
        assert!(after.contains("; thumbnail end\n") && after.ends_with("G1 X1\n"));
    }
}
