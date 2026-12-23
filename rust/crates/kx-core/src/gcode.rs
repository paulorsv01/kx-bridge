//! G-code metadata and the `paint_info` the printer's touchscreen needs.
//!
//! Files reach a gigabyte, so both passes stream: one reads the metadata, one
//! writes the stored copy and hashes it.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kx_types::{ColorHex, FileId, GcodeMetadata, PRINTER_MODEL, Paint};
use sha2::{Digest, Sha256};

/// A tool number above this is a firmware macro, not a filament.
const MAX_TOOL: u32 = 31;
const MAX_THUMBNAIL_BASE64: usize = 8 * 1024 * 1024;

/// What one read of the file found.
#[derive(Debug)]
pub struct Scan {
    pub metadata: GcodeMetadata,
    pub thumbnail: Option<Vec<u8>>,
    injection: Option<Injection>,
}

/// Where and what to insert so the touchscreen offers a spool mapping
/// (upstream issue 109).
#[derive(Debug, PartialEq, Eq)]
struct Injection {
    /// Byte offset of the `; HEADER_BLOCK_END` line.
    at: u64,
    /// `; paint_info = [...]`, without a line ending.
    line: String,
    newline: &'static str,
    ends_with_newline: bool,
}

#[derive(Default)]
struct Fields {
    estimated_s: Option<u64>,
    layer_height: Option<f64>,
    first_layer_height: Option<f64>,
    layers: Option<u32>,
    colors: Vec<String>,
    materials: Vec<String>,
    grams: Vec<f64>,
    total_grams: Option<f64>,
    printer_model: Option<String>,
    process_preset: Option<String>,
    /// `; filament: 1,3`, as written: counted from 1.
    header_filaments: Option<String>,
    from_orca: bool,
    has_paint_info: bool,
    header_end: Option<u64>,
    crlf: bool,
    tools: BTreeSet<u32>,
    objects: Vec<String>,
}

/// Reads metadata, the first PNG thumbnail and what to inject.
pub fn scan(path: &Path) -> io::Result<Scan> {
    let mut reader = BufReader::with_capacity(256 * 1024, File::open(path)?);
    let mut fields = Fields::default();
    let (mut in_header, mut thumbnail) = (false, None::<String>);
    let mut thumbnail_done = None;
    let (mut offset, mut line) = (0u64, Vec::new());
    let mut ends_with_newline = false;
    loop {
        line.clear();
        // A line is never longer than this in real files; a longer one is
        // read in pieces instead of filling the memory.
        let read = (&mut reader).take(1024 * 1024).read_until(b'\n', &mut line)?;
        if read == 0 {
            break;
        }
        let start = offset;
        offset += read as u64;
        ends_with_newline = line.ends_with(b"\n");
        let text = line.trim_ascii_end();
        match text.first() {
            Some(b';') => {
                let comment = String::from_utf8_lossy(text[1..].trim_ascii_start());
                match comment.as_ref() {
                    "HEADER_BLOCK_START" if fields.header_end.is_none() => in_header = true,
                    "HEADER_BLOCK_END" if in_header => {
                        in_header = false;
                        fields.header_end = Some(start);
                        fields.crlf = line.ends_with(b"\r\n");
                    }
                    "thumbnail end" => {
                        let encoded = thumbnail.take();
                        thumbnail_done =
                            thumbnail_done.or_else(|| STANDARD.decode(encoded?).ok().filter(|png| is_png(png)));
                    }
                    begin if begin.starts_with("thumbnail begin") && thumbnail_done.is_none() => {
                        thumbnail = Some(String::new());
                    }
                    other => match &mut thumbnail {
                        Some(encoded) if encoded.len() < MAX_THUMBNAIL_BASE64 => encoded.push_str(other),
                        Some(_) => {}
                        None => fields.comment(other, in_header),
                    },
                }
            }
            Some(_) => fields.command(text),
            None => {}
        }
    }
    let injection = fields.injection(ends_with_newline);
    Ok(Scan { metadata: fields.into_metadata(), thumbnail: thumbnail_done, injection })
}

fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

impl Fields {
    fn command(&mut self, line: &[u8]) {
        let line = line.trim_ascii_start();
        if let Some(rest) = line.strip_prefix(b"T") {
            let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
            let ends = rest.get(digits).is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_');
            if (1..=3).contains(&digits)
                && ends
                && let Ok(tool) = String::from_utf8_lossy(&rest[..digits]).parse::<u32>()
                && tool <= MAX_TOOL
            {
                self.tools.insert(tool);
            }
        } else if let Some(rest) = line.strip_prefix(b"EXCLUDE_OBJECT_DEFINE ") {
            let text = String::from_utf8_lossy(rest);
            if let Some(name) = text.split_whitespace().find_map(|word| word.strip_prefix("NAME="))
                && !self.objects.iter().any(|o| o == name)
            {
                self.objects.push(name.to_owned());
            }
        }
    }

    fn comment(&mut self, text: &str, in_header: bool) {
        if text.starts_with("generated by OrcaSlicer") {
            self.from_orca |= in_header;
            return;
        }
        if let Some((_, time)) = text.split_once("total estimated time:") {
            self.estimated_s = parse_duration(time).or(self.estimated_s);
            return;
        }
        let Some(split) = text.find(['=', ':']) else { return };
        let (key, value) = (text[..split].trim_end(), text[split + 1..].trim());
        let is_field = text.as_bytes()[split] == b'=';
        match (key, is_field) {
            ("estimated printing time (normal mode)", true) => {
                self.estimated_s = self.estimated_s.or_else(|| parse_duration(value));
            }
            ("layer_height", true) => self.layer_height = value.parse().ok(),
            ("initial_layer_print_height", true) => self.first_layer_height = value.parse().ok(),
            ("first_layer_height", true) if self.first_layer_height.is_none() => {
                self.first_layer_height = value.parse().ok();
            }
            ("total layer number", false) | ("total layers count", true) => {
                self.layers = value.parse().ok().or(self.layers);
            }
            ("filament_colour", true) => self.colors = list(value, &[';']),
            ("filament_multi_colour", true) if self.colors.is_empty() => self.colors = list(value, &[';']),
            ("filament_type", true) => self.materials = list(value, &[';', ',']),
            ("filament used [g]", true) => {
                self.grams = list(value, &[',', ';']).iter().filter_map(|g| g.parse().ok()).collect();
            }
            ("total filament used [g]", true) => self.total_grams = value.parse().ok(),
            ("printer_model", true) => self.printer_model = non_empty(value),
            ("print_settings_id", true) => self.process_preset = non_empty(value),
            ("filament", false) if in_header => self.header_filaments = non_empty(value),
            ("paint_info", true) => self.has_paint_info = true,
            _ => {}
        }
    }

    /// The filaments the header lists, counted from 0.
    fn header_tools(&self) -> Option<BTreeSet<u32>> {
        self.header_filaments
            .as_deref()?
            .split(',')
            .map(|n| n.trim().parse::<u32>().ok()?.checked_sub(1).filter(|n| *n <= MAX_TOOL))
            .collect()
    }

    /// Only for OrcaSlicer exports for the Kobra X that lack it; anything
    /// unexpected leaves the file as it is.
    fn injection(&self, ends_with_newline: bool) -> Option<Injection> {
        if !self.from_orca || self.has_paint_info || self.printer_model.as_deref() != Some(PRINTER_MODEL) {
            return None;
        }
        let entries = self
            .header_tools()?
            .into_iter()
            .map(|index| {
                let material = self.materials.get(index as usize).filter(|m| !m.is_empty())?;
                let [r, g, b] = parse_color(self.colors.get(index as usize)?)?.rgb();
                let material = serde_json::to_string(material).ok()?;
                Some(format!(r#"{{"material_type":{material},"paint_color":[{r},{g},{b}],"paint_index":{index}}}"#))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Injection {
            at: self.header_end?,
            line: format!("; paint_info = [{}]", entries.join(",")),
            newline: if self.crlf { "\r\n" } else { "\n" },
            ends_with_newline,
        })
    }

    fn into_metadata(self) -> GcodeMetadata {
        let from_header = self.header_tools().unwrap_or_default();
        // The tool changes in the body say what is really used; a file with
        // one filament often has none, and then the header does.
        let used = if self.tools.is_empty() { from_header } else { self.tools.clone() };
        let highest = used.last().map_or(0, |t| *t as usize + 1);
        let count = self.colors.len().max(self.materials.len()).max(self.grams.len()).max(highest);
        let grams_for = |index: usize| {
            if self.grams.len() == count {
                return self.grams.get(index).copied();
            }
            // Some builds list only the filaments in use, in order.
            let position = used.iter().position(|t| *t as usize == index)?;
            (self.grams.len() == used.len()).then(|| self.grams[position])
        };
        let paints = (0..count)
            .map(|index| Paint {
                paint_index: index as u32,
                material: self.materials.get(index).filter(|m| !m.is_empty()).cloned(),
                color: self.colors.get(index).and_then(|c| parse_color(c)),
                used: used.is_empty() || used.contains(&(index as u32)),
                grams: grams_for(index),
            })
            .collect();
        GcodeMetadata {
            printer_model: self.printer_model,
            process_preset: self.process_preset,
            estimated_duration_s: self.estimated_s,
            layer_height_mm: self.layer_height,
            first_layer_height_mm: self.first_layer_height.or(self.layer_height),
            layer_count: self.layers,
            total_grams: self.total_grams.or_else(|| (!self.grams.is_empty()).then(|| self.grams.iter().sum())),
            paints,
            objects: self.objects,
        }
    }
}

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim().trim_matches('"');
    (!value.is_empty()).then(|| value.to_owned())
}

/// Splits a per-filament list, keeping blanks so positions stay right.
fn list(value: &str, separators: &[char]) -> Vec<String> {
    if value.is_empty() {
        return Vec::new();
    }
    value.split(separators).map(|v| v.trim().trim_matches('"').to_owned()).collect()
}

/// `#rrggbb` or `#rrggbbaa`, in any case.
pub fn parse_color(value: &str) -> Option<ColorHex> {
    let hex = value.trim().strip_prefix('#')?;
    if !matches!(hex.len(), 6 | 8) || !hex.is_ascii() {
        return None;
    }
    ColorHex::parse(&format!("#{}", hex[..6].to_ascii_uppercase())).ok()
}

/// `1d 2h 3m 4s`, any part missing. Fractions of a second are dropped.
fn parse_duration(text: &str) -> Option<u64> {
    let mut seconds = None;
    for part in text.split_whitespace() {
        let Some(unit) = part.chars().last() else { continue };
        let scale = match unit {
            'd' => 86_400,
            'h' => 3_600,
            'm' => 60,
            's' => 1,
            _ => break,
        };
        let number = part[..part.len() - 1].split('.').next().unwrap_or_default();
        seconds = Some(seconds.unwrap_or(0) + number.parse::<u64>().ok()? * scale);
    }
    seconds
}

/// Copies `source` to `target` with the injection applied and returns the id
/// and size of what was written.
pub fn write_stored(source: &Path, scan: &Scan, target: &Path) -> io::Result<(FileId, u64)> {
    let mut input = File::open(source)?;
    let mut output = Hashing { inner: BufWriter::new(File::create(target)?), sha: Sha256::new(), size: 0 };
    if let Some(injection) = &scan.injection {
        let newline = injection.newline;
        io::copy(&mut (&mut input).take(injection.at), &mut output)?;
        write!(output, "{}{newline}", injection.line)?;
        input.seek(SeekFrom::Start(injection.at))?;
        io::copy(&mut input, &mut output)?;
        if !injection.ends_with_newline {
            output.write_all(newline.as_bytes())?;
        }
        write!(output, "; ams_info = begin{newline}{}{newline}; ams_info = end{newline}", injection.line)?;
    } else {
        io::copy(&mut input, &mut output)?;
    }
    output.flush()?;
    output.inner.get_ref().sync_all()?;
    Ok((FileId::from_sha256(output.sha.finalize().into()), output.size))
}

/// Copies `source` to `target` as is and returns the id and size.
pub fn copy_hashed(source: &Path, target: &Path) -> io::Result<(FileId, u64)> {
    let mut output = Hashing { inner: BufWriter::new(File::create(target)?), sha: Sha256::new(), size: 0 };
    io::copy(&mut File::open(source)?, &mut output)?;
    output.flush()?;
    output.inner.get_ref().sync_all()?;
    Ok((FileId::from_sha256(output.sha.finalize().into()), output.size))
}

struct Hashing<W> {
    inner: W,
    sha: Sha256,
    size: u64,
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.sha.update(&buf[..written]);
        self.size += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn stored(data: &[u8]) -> (Scan, Vec<u8>) {
        let dir = tempfile::tempdir().unwrap();
        let (source, target) = (dir.path().join("in"), dir.path().join("out"));
        std::fs::write(&source, data).unwrap();
        let scan = scan(&source).unwrap();
        let (id, size) = write_stored(&source, &scan, &target).unwrap();
        let out = std::fs::read(&target).unwrap();
        assert_eq!((size, id), (out.len() as u64, FileId::from_sha256(Sha256::digest(&out).into())));
        (scan, out)
    }

    struct Export<'a> {
        used: &'a str,
        model: &'a str,
        generator: &'a str,
        colors: &'a str,
        newline: &'a str,
    }

    impl Default for Export<'_> {
        fn default() -> Self {
            Self {
                used: "3",
                model: PRINTER_MODEL,
                generator: "OrcaSlicer 2.5.3",
                colors: "#212721;#F2A900;#EFF0F1;#927968",
                newline: "\n",
            }
        }
    }

    impl Export<'_> {
        fn bytes(&self) -> Vec<u8> {
            let lines = [
                "; HEADER_BLOCK_START".to_owned(),
                format!("; generated by {} on today", self.generator),
                format!("; filament: {}", self.used),
                "; HEADER_BLOCK_END".into(),
                "G1 X1 E1".into(),
                "; CONFIG_BLOCK_START".into(),
                format!("; filament_colour = {}", self.colors),
                "; filament_type = PLA;PLA;PETG;PLA".into(),
                format!("; printer_model = {}", self.model),
                "; CONFIG_BLOCK_END".into(),
                String::new(),
            ];
            lines.join(self.newline).into_bytes()
        }
    }

    const PETG: &str = r#"; paint_info = [{"material_type":"PETG","paint_color":[239,240,241],"paint_index":2}]"#;

    /// Scope item 25: the format the touchscreen reads, injected once.
    #[test]
    fn paint_info_goes_into_the_header_and_the_end_once() {
        let (_, out) = stored(&Export::default().bytes());
        let text = String::from_utf8(out.clone()).unwrap();
        assert!(text.contains(&format!("{PETG}\n; HEADER_BLOCK_END\nG1 X1 E1\n")));
        assert!(text.ends_with(&format!("; ams_info = begin\n{PETG}\n; ams_info = end\n")));
        assert_eq!(text.matches(PETG).count(), 2);
        assert_eq!(stored(&out).1, out, "a second run changes nothing");

        let (_, out) = stored(&Export { used: "1,3", newline: "\r\n", ..Export::default() }.bytes());
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains(r#""paint_index":0"#) && text.contains(r#""paint_index":2"#));
        assert!(!text.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn other_files_stay_untouched() {
        let export = Export::default;
        for data in [
            Export { model: "Anycubic Kobra S1", ..export() }.bytes(),
            Export { generator: "PrusaSlicer", ..export() }.bytes(),
            Export { used: "9", ..export() }.bytes(),
            Export { used: "x", ..export() }.bytes(),
            Export { used: "0", ..export() }.bytes(),
            Export { colors: "red", ..export() }.bytes(),
            b"GCDE\x00\x01binary".to_vec(),
            Vec::new(),
        ] {
            assert_eq!(stored(&data).1, data);
        }
    }

    /// Scope item 26, on real OrcaSlicer CLI output.
    #[test]
    fn metadata_comes_from_the_orca_cli_output() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/kx-slicer/orca-2.4.2-kx1-razor-stand.gcode");
        let scan = scan(&path).unwrap();
        assert!(scan.injection.is_some());
        let metadata = scan.metadata;
        assert_eq!(metadata.estimated_duration_s, Some(3 * 3600 + 43 * 60 + 46));
        assert_eq!((metadata.total_grams, metadata.layer_count), (Some(73.25), Some(880)));
        assert_eq!((metadata.layer_height_mm, metadata.first_layer_height_mm), (Some(0.2), Some(0.2)));
        assert_eq!(metadata.printer_model.as_deref(), Some(PRINTER_MODEL));
        assert_eq!(metadata.process_preset.as_deref(), Some("Balanced Fast 0.20 @Kobra X"));
        assert_eq!(metadata.objects, ["Körper1_id_0_copy_0"]);
        assert_eq!(
            metadata.paints,
            [Paint {
                paint_index: 0,
                material: Some("PLA".into()),
                color: ColorHex::parse("#75787B").ok(),
                used: true,
                grams: Some(73.25),
            }]
        );
    }

    /// Paints the file declares but never selects must not be mapped: an
    /// unused empty slot would block the print.
    #[test]
    fn tool_changes_decide_which_paints_are_used() {
        let mut data = Export { used: "1,2,3", ..Export::default() }.bytes();
        data.extend(b"T1\nG1 X2\n  T3 ; purge\nT1000\nTYPE\n; filament used [g] = 0.00, 5.5, 0.00, 1.25\n");
        let paints = scan_bytes(&data).metadata.paints;
        assert_eq!(paints.iter().map(|p| p.used).collect::<Vec<_>>(), [false, true, false, true]);
        assert_eq!(paints[3].grams, Some(1.25));
    }

    #[test]
    fn the_first_png_thumbnail_is_kept_and_garbage_is_not() {
        let png = STANDARD.encode(b"\x89PNG\r\n\x1a\nimage");
        let (first, rest) = png.split_at(10);
        let block = format!("; thumbnail begin 300x300 24\n; {first}\n; {rest}\n; thumbnail end\n");
        let text = format!("; thumbnail begin 1x1 4\n; !!!\n; thumbnail end\n{block}");
        assert_eq!(scan_bytes(text.as_bytes()).thumbnail.unwrap(), b"\x89PNG\r\n\x1a\nimage");
    }

    #[test]
    fn durations_of_both_slicers_parse() {
        for (text, seconds) in [("1h 9m 20s", Some(4160)), ("1d 2h", Some(93_600)), ("0.80s", Some(0)), ("soon", None)]
        {
            assert_eq!(parse_duration(text), seconds, "{text}");
        }
        let text = "; model printing time: 3h 42m 8s; total estimated time: 3h 47m 12s\n";
        assert_eq!(scan_bytes(text.as_bytes()).metadata.estimated_duration_s, Some(13_632));
    }

    fn scan_bytes(data: &[u8]) -> Scan {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), data).unwrap();
        scan(file.path()).unwrap()
    }
}
