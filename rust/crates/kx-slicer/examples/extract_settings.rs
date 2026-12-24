//! Writes `data/settings.json`: what OrcaSlicer knows about its own settings.
//!
//! The names, texts, limits and choices come from the slicer's source, laid out
//! like the tabs of its desktop app. The defaults come from the settings listed
//! at the end of any G-code it sliced; a preset's own value wins over them. Run
//! it again when the pinned version changes:
//!
//! ```sh
//! git clone --depth 1 --branch v2.4.2 https://github.com/OrcaSlicer/OrcaSlicer
//! cargo run -p kx-slicer --example extract_settings -- OrcaSlicer plate_1.gcode > crates/kx-slicer/data/settings.json
//! ```

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use kx_types::{SettingChoice, SettingKind, SettingLevel};
use regex::Regex;
use serde::Serialize;
use serde_json::Number;
use serde_json::ser::{PrettyFormatter, Serializer};

/// These need hardware the Kobra X lacks, or change how the bridge reads the G-code.
const LEFT_OUT: [&str; 15] = [
    "timelapse_type",
    "enable_wrapping_detection",
    "enable_arc_fitting",
    "exclude_object",
    "gcode_add_line_number",
    "gcode_comments",
    "gcode_label_objects",
    "activate_air_filtration",
    "activate_air_filtration_during_print",
    "activate_air_filtration_on_completion",
    "during_print_exhaust_fan_speed",
    "complete_print_exhaust_fan_speed",
    "activate_chamber_temp_control",
    "chamber_temperature",
    "chamber_minimal_temperature",
];
/// What the printer reaches, which the slicer's own limits ignore, by a part of the key.
const HOTTEST: [(&str, u32); 2] = [("nozzle_temperature", 300), ("_plate_temp", 120)];

/// A `kx_types::SettingDefinition` in the field order of `settings.json`.
#[derive(Clone, Serialize)]
struct Setting {
    key: String,
    label: String,
    kind: SettingKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    full_label: Option<String>,
    help: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max: Option<Number>,
    level: SettingLevel,
    #[serde(skip_serializing_if = "Option::is_none")]
    choices: Option<Vec<SettingChoice>>,
    /// The printer's limit, where the slicer has none.
    #[serde(rename = "max", skip_serializing_if = "Option::is_none")]
    printer_max: Option<Number>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    per_object: bool,
}

#[derive(Serialize)]
struct Page {
    title: String,
    groups: Vec<Group>,
}

#[derive(Serialize)]
struct Group {
    title: String,
    settings: Vec<Setting>,
}

#[derive(Serialize)]
struct Layout<'a> {
    process: &'a [Page],
    filament: &'a [Page],
    defaults: BTreeMap<&'a str, &'a str>,
}

/// A definition's start, `def = this->add("wall_loops", coInt);`.
static DEFINITION: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"def\s*=\s*this->add(?:_nullable)?\(\s*"(\w+)"\s*,\s*(\w+)\s*\)\s*;"#));
/// `def_top_fill_pattern = def = this->add("top_surface_pattern"`: a name that later definitions copy from.
static ALIAS: LazyLock<Regex> = LazyLock::new(|| regex(r#"def_(\w+)\s*=\s*def\s*=\s*this->add\("(\w+)""#));
static ASSIGNED: LazyLock<Regex> = LazyLock::new(|| regex(r"def->(\w+)\s*=\s*"));
/// The rest of an assignment, up to the semicolon that ends its line.
static VALUE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?s)\A(.*?);\s*(?://[^\n]*)?\n"));
static PUSHED: LazyLock<Regex> = LazyLock::new(|| regex(r"def->(\w+)\.(?:push_back|emplace_back)\((.*?)\);"));
static LISTED: LazyLock<Regex> = LazyLock::new(|| regex(r"(?s)def->(\w+)\s*=\s*\{(.*?)\};"));
static COPIED: LazyLock<Regex> = LazyLock::new(|| regex(r"def->enum_values\s*=\s*def_(\w+)->enum_values"));
static LITERAL: LazyLock<Regex> = LazyLock::new(|| regex(r#""((?:[^"\\]|\\.)*)""#));
static LIMIT: LazyLock<Regex> = LazyLock::new(|| regex(r"\A(-?[\d.]+)f?\z"));
static COMMENT: LazyLock<Regex> = LazyLock::new(|| regex(r"//[^\n]*"));
static TAB_CALL: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r#"add_options_page\(L\("(?<page>[^"]*)"\)"#,
        r#"|new_optgroup\(L\("(?<group>[^"]*)"\)"#,
        r#"|(?:append_single_option_line|get_option|create_line_with_near_label_widget[^;]*?)\(\s*"(?<key>\w+)""#,
    ))
});
/// `((ConfigOptionFloat, layer_height))` in a config class.
static MEMBER: LazyLock<Regex> = LazyLock::new(|| regex(r"\(\(\s*Config\w+(?:<\w+>)?\s*,\s*(\w+)\s*\)\)"));

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

fn main() -> Result<()> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [source, gcode] = args.as_slice() else {
        bail!("usage: extract_settings <OrcaSlicer source> <plate_1.gcode>");
    };
    let mut settings = definitions(&read(&source.join("src/libslic3r/PrintConfig.cpp"))?)?;
    let header = read(&source.join("src/libslic3r/PrintConfig.hpp"))?;
    for config in ["    PrintObjectConfig,", "    PrintRegionConfig,"] {
        for member in MEMBER.captures_iter(between(&header, config, "\n)\n")?) {
            if let Some(setting) = settings.get_mut(&member[1]) {
                setting.per_object = true;
            }
        }
    }
    let tabs = read(&source.join("src/slic3r/GUI/Tab.cpp"))?;
    let process = pages(&tabs, "TabPrint", &settings)?;
    let filament = pages(&tabs, "TabFilament", &settings)?;
    let gcode = read(gcode)?;
    let (_, config) = gcode.split_once("; CONFIG_BLOCK_START").context("the G-code has no CONFIG_BLOCK_START")?;
    let used: HashMap<_, _> = config.lines().filter_map(|line| line.strip_prefix("; ")?.split_once(" = ")).collect();
    let laid_out = process.iter().chain(&filament).flat_map(|page| &page.groups).flat_map(|group| &group.settings);
    let defaults = laid_out
        .map(|Setting { key, .. }| {
            let value = used.get(key.as_str()).with_context(|| format!("the G-code does not list {key}"))?;
            Ok((key.as_str(), value.split(',').next().unwrap_or_default()))
        })
        .collect::<Result<_>>()?;
    let mut json = Serializer::with_formatter(Vec::new(), PrettyFormatter::with_indent(b" "));
    Layout { process: &process, filament: &filament, defaults }.serialize(&mut json)?;
    let mut json = json.into_inner();
    json.push(b'\n');
    io::stdout().write_all(&json).context("cannot write the settings")
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))
}

/// The part of `source` from `start` up to `end`.
fn between<'a>(source: &'a str, start: &str, end: &str) -> Result<&'a str> {
    let from = source.find(start).with_context(|| format!("the source has no `{}`", start.trim()))?;
    let part = &source[from..];
    let length = part.find(end).with_context(|| format!("`{}` has no end", start.trim()))?;
    Ok(&part[..length])
}

/// Every setting that `PrintConfig.cpp` defines and the bridge can show, by its key.
fn definitions(source: &str) -> Result<BTreeMap<String, Setting>> {
    let mut found = BTreeMap::new();
    let mut starts = DEFINITION.captures_iter(source).peekable();
    while let Some(start) = starts.next() {
        let end = starts.peek().map_or(source.len(), |next| next.get_match().start());
        let body = &source[start.get_match().end()..end];
        let (_, [key, kind]) = start.extract();
        let Some(kind) = setting_kind(kind) else { continue };
        if !found.contains_key(key) {
            let setting = definition(key, kind, body, source, &found)
                .with_context(|| format!("cannot read the definition of {key}"))?;
            found.insert(key.to_owned(), setting);
        }
    }
    Ok(found)
}

fn setting_kind(option_type: &str) -> Option<SettingKind> {
    Some(match option_type {
        "coBool" | "coBools" => SettingKind::Toggle,
        "coInt" | "coInts" => SettingKind::Integer,
        "coFloat" | "coFloats" => SettingKind::Number,
        "coPercent" | "coPercents" => SettingKind::Percent,
        "coFloatOrPercent" | "coFloatsOrPercents" => SettingKind::NumberOrPercent,
        "coEnum" | "coEnums" => SettingKind::Choice,
        _ => return None,
    })
}

fn definition(
    key: &str,
    kind: SettingKind,
    body: &str,
    source: &str,
    earlier: &BTreeMap<String, Setting>,
) -> Result<Setting> {
    let field_text = |name| field(body, name).map(text).transpose();
    let unit = field_text("sidetext")?.filter(|unit| !unit.is_empty());
    let mut max = limit(body, "max").and_then(Number::from_f64);
    let mut printer_max = None;
    if let Some((_, hottest)) = HOTTEST.iter().find(|(part, _)| key.contains(part)) {
        *(if max.is_some() { &mut max } else { &mut printer_max }) = Some((*hottest).into());
    }
    Ok(Setting {
        key: key.to_owned(),
        label: field_text("label")?.unwrap_or_default(),
        kind,
        full_label: field_text("full_label")?,
        help: field_text("tooltip")?.unwrap_or_default(),
        unit: unit.map(|unit| unit.replace("mm or %", "mm").replace("mm/s or %", "mm/s")),
        min: limit(body, "min"),
        max,
        level: match field(body, "mode") {
            Some("comAdvanced") => SettingLevel::Advanced,
            Some("comExpert" | "comDevelop") => SettingLevel::Expert,
            _ => SettingLevel::Simple,
        },
        choices: if kind == SettingKind::Choice { Some(choices(body, source, earlier)?) } else { None },
        printer_max,
        per_object: false,
    })
}

/// What `body` assigns to `def-><name>`.
fn field<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    ASSIGNED
        .captures_iter(body)
        .filter(|assigned| &assigned[1] == name)
        .find_map(|assigned| VALUE.captures(&body[assigned.get_match().end()..])?.get(1))
        .map(|value| value.as_str().trim())
}

/// A limit written as a number; the source also names constants, which are left out.
fn limit(body: &str, name: &str) -> Option<f64> {
    LIMIT.captures(field(body, name)?)?[1].parse().ok()
}

fn choices(body: &str, source: &str, earlier: &BTreeMap<String, Setting>) -> Result<Vec<SettingChoice>> {
    if let Some(copied) = COPIED.captures(body) {
        let alias = ALIAS.captures_iter(source).find(|alias| alias[1] == copied[1]);
        let original = alias.and_then(|alias| earlier.get(&alias[2])?.choices.clone());
        return original.with_context(|| format!("def_{} has no choices to copy", &copied[1]));
    }
    let values = texts(body, "enum_values")?;
    let labels = texts(body, "enum_labels")?;
    let labels = if labels.is_empty() { values.clone() } else { labels };
    Ok(values.into_iter().zip(labels).map(|(value, label)| SettingChoice { value, label }).collect())
}

/// The strings of the list `def-><name>`, which is filled one by one or at once.
fn texts(body: &str, name: &str) -> Result<Vec<String>> {
    let pushed: Vec<_> = PUSHED.captures_iter(body).filter(|pushed| &pushed[1] == name).collect();
    if !pushed.is_empty() {
        return pushed.iter().map(|pushed| text(&pushed[2])).collect();
    }
    let Some(listed) = LISTED.captures_iter(body).find(|listed| &listed[1] == name) else { return Ok(Vec::new()) };
    LITERAL.find_iter(listed.get(2).map_or("", |list| list.as_str())).map(|literal| text(literal.as_str())).collect()
}

/// The value of adjacent C++ string literals.
fn text(source: &str) -> Result<String> {
    let joined: String = LITERAL.captures_iter(source).map(|literal| literal.extract::<1>().1[0]).collect();
    // C++ and JSON share their escapes, except for the apostrophe.
    let json = format!("\"{}\"", joined.replace(r"\'", "'"));
    serde_json::from_str(&json).with_context(|| format!("cannot read the text {json}"))
}

/// The pages of a tab of the desktop app, without the settings the bridge leaves out.
fn pages(source: &str, tab: &str, settings: &BTreeMap<String, Setting>) -> Result<Vec<Page>> {
    let body = between(source, &format!("void {tab}::build()"), "\n}\n")?;
    let mut pages: Vec<Page> = Vec::new();
    for call in TAB_CALL.captures_iter(&COMMENT.replace_all(body, "")) {
        if let Some(title) = call.name("page") {
            pages.push(Page { title: title.as_str().to_owned(), groups: Vec::new() });
            continue;
        }
        let page = pages.last_mut().with_context(|| format!("{tab} does not start with a page"))?;
        if let Some(title) = call.name("group") {
            page.groups.push(Group { title: title.as_str().to_owned(), settings: Vec::new() });
        } else if let (Some(key), Some(group)) = (call.name("key"), page.groups.last_mut())
            && let Some(setting) = settings.get(key.as_str())
            && !LEFT_OUT.contains(&key.as_str())
            && !group.settings.iter().any(|known| known.key == setting.key)
        {
            group.settings.push(setting.clone());
        }
    }
    for page in &mut pages {
        page.groups.retain(|group| !group.settings.is_empty());
    }
    pages.retain(|page| !page.groups.is_empty());
    Ok(pages)
}
