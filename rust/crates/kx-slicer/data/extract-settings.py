#!/usr/bin/env python3
"""Writes settings.json: what OrcaSlicer knows about its own settings.

The names, texts, limits and choices come from the slicer's source, laid out
like the tabs of its desktop app. The defaults come from the settings listed at
the end of any G-code it sliced; a preset's own value wins over them. Run it
again when the pinned version changes:

    git clone --depth 1 --branch v2.4.2 https://github.com/OrcaSlicer/OrcaSlicer
    ./extract-settings.py OrcaSlicer plate_1.gcode > settings.json
"""

import json
import re
import sys
from pathlib import Path

STRING = r'"((?:[^"\\]|\\.)*)"'
KINDS = {
    "coBool": "toggle", "coBools": "toggle",
    "coInt": "integer", "coInts": "integer",
    "coFloat": "number", "coFloats": "number",
    "coPercent": "percent", "coPercents": "percent",
    "coFloatOrPercent": "number_or_percent", "coFloatsOrPercents": "number_or_percent",
    "coEnum": "choice", "coEnums": "choice",
}  # fmt: skip
MODES = {"comSimple": "simple", "comAdvanced": "advanced", "comExpert": "expert", "comDevelop": "expert"}
# These need hardware the Kobra X lacks, or change how the bridge reads the G-code.
LEFT_OUT = {
    "timelapse_type", "enable_wrapping_detection", "enable_arc_fitting", "exclude_object",
    "gcode_add_line_number", "gcode_comments", "gcode_label_objects",
    "activate_air_filtration", "activate_air_filtration_during_print", "activate_air_filtration_on_completion",
    "during_print_exhaust_fan_speed", "complete_print_exhaust_fan_speed",
    "activate_chamber_temp_control", "chamber_temperature", "chamber_minimal_temperature",
}  # fmt: skip
# What the printer reaches, which the slicer's own limits ignore.
HOTTEST = {"nozzle_temperature": 300, "_plate_temp": 120}


def text(source: str) -> str:
    """The value of adjacent C++ string literals."""
    joined = "".join(re.findall(STRING, source))
    return json.loads(f'"{joined}"'.replace("\\'", "'"))


def definitions(source: str) -> dict:
    found = {}
    parts = re.split(r'def\s*=\s*this->add(?:_nullable)?\(\s*"(\w+)"\s*,\s*(\w+)\s*\)\s*;', source)
    for key, kind, body in zip(parts[1::3], parts[2::3], parts[3::3]):
        if kind not in KINDS or key in found:
            continue

        def field(name: str):
            match = re.search(rf"def->{name}\s*=\s*(.*?);\s*(?://[^\n]*)?\n", body, re.S)
            return match and match[1]

        setting = {"key": key, "label": text(field("label") or '""'), "kind": KINDS[kind]}
        if full := field("full_label"):
            setting["full_label"] = text(full)
        setting["help"] = text(field("tooltip") or '""')
        if (unit := field("sidetext")) and text(unit):
            setting["unit"] = text(unit).replace("mm or %", "mm").replace("mm/s or %", "mm/s")
        for limit in ("min", "max"):
            if (value := field(limit)) and re.fullmatch(r"-?[\d.]+f?", value.strip()):
                setting[limit] = float(value.strip().rstrip("f"))
        setting["level"] = MODES.get((field("mode") or "comSimple").strip(), "simple")
        if setting["kind"] == "choice":
            values = re.findall(rf"def->enum_values\.(?:push_back|emplace_back)\(\s*{STRING}", body)
            labels = [text(l) for l in re.findall(r"def->enum_labels\.(?:push_back|emplace_back)\((.*?)\);", body)]
            if not values and (listed := re.search(r"def->enum_values\s*=\s*\{(.*?)\};", body, re.S)):
                values = re.findall(STRING, listed[1])
            if not labels and (listed := re.search(r"def->enum_labels\s*=\s*\{(.*?)\};", body, re.S)):
                labels = re.findall(STRING, listed[1])
            setting["choices"] = [
                {"value": v, "label": l} for v, l in zip(values, labels or values)
            ]
            if same := re.search(r"def->enum_values\s*=\s*def_(\w+)->enum_values", body):
                original = re.search(rf'def_{same[1]}\s*=\s*def\s*=\s*this->add\("(\w+)"', source)[1]
                setting["choices"] = found[original]["choices"]
        for part, limit in HOTTEST.items():
            if part in key:
                setting["max"] = limit
        found[key] = setting
    return found


def pages(source: str, function: str, settings: dict) -> list:
    body = source[source.index(f"void {function}::build()") :]
    body = body[: body.index("\n}\n")]
    result, group = [], None
    calls = re.compile(
        r'(?P<page>add_options_page)\(L\("(?P<title>[^"]*)"\)'
        r'|(?P<group>new_optgroup)\(L\("(?P<name>[^"]*)"\)'
        r'|(?:append_single_option_line|get_option|create_line_with_near_label_widget[^;]*?)\(\s*"(?P<key>\w+)"'
    )
    for call in calls.finditer(re.sub(r"//[^\n]*", "", body)):
        if call["page"]:
            result.append({"title": call["title"], "groups": []})
        elif call["group"]:
            group = {"title": call["name"], "settings": []}
            result[-1]["groups"].append(group)
        elif (key := call["key"]) in settings and key not in LEFT_OUT and group is not None:
            if key not in (s["key"] for s in group["settings"]):
                group["settings"].append(settings[key])
    for page in result:
        page["groups"] = [g for g in page["groups"] if g["settings"]]
    return [p for p in result if p["groups"]]


def members(header: str, name: str) -> set:
    body = header[header.index(name) :]
    return set(re.findall(r"\(\(\s*Config\w+(?:<\w+>)?\s*,\s*(\w+)\s*\)\)", body[: body.index("\n)\n")]))


def main() -> None:
    root = Path(sys.argv[1])
    settings = definitions((root / "src/libslic3r/PrintConfig.cpp").read_text())
    header = (root / "src/libslic3r/PrintConfig.hpp").read_text()
    per_object = members(header, "    PrintObjectConfig,") | members(header, "    PrintRegionConfig,")
    for key in per_object & settings.keys():
        settings[key]["per_object"] = True
    tabs = (root / "src/slic3r/GUI/Tab.cpp").read_text()
    layout = {"process": pages(tabs, "TabPrint", settings), "filament": pages(tabs, "TabFilament", settings)}
    used = dict(re.findall(r"^; (\w+) = (.*)$", Path(sys.argv[2]).read_text().split("; CONFIG_BLOCK_START")[1], re.M))
    keys = [s["key"] for tab in layout.values() for page in tab for group in page["groups"] for s in group["settings"]]
    layout["defaults"] = {key: used[key].split(",")[0] for key in sorted(set(keys))}
    json.dump(layout, sys.stdout, ensure_ascii=False, indent=1)
    print()


main()
