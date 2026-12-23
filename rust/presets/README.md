# Slicing presets

The OrcaSlicer presets the bridge slices with (docs/rewrite/jobs.md §5, scope items 30-32). `kx-slicer` reads this directory at startup and serves the catalogue at `GET /api/v2/presets`.

## Layout

| Path | Contents |
|---|---|
| `manifest.json` | Which presets the bridge exposes, the machine preset, the bed type, and the OrcaSlicer build they were made with |
| `user/process/` | The five process presets: Quality 0.12, Quality Fast 0.12, Balanced 0.20, Balanced Fast 0.20 (the default) and Fast 0.28, all `@Kobra X` |
| `user/machine/Kobra X.json` | The machine preset |
| `user/filament/Anycubic PLA KX.json` | The filament preset |
| `system/Anycubic/` | Only the vendor parents these presets inherit from |

The files keep OrcaSlicer's own JSON format, so they can be imported into the desktop slicer and diffed against it.

## Provenance

- **Build:** OrcaSlicer-KX **2.4.2-kx1** (viewit's fork of OrcaSlicer 2.4.2 with Kobra X patches). The macOS desktop app reports this version in `OrcaSlicer.conf`, and every user preset carries `"version": "2.4.2"`.
- **User presets** come from that app's `user/default/{process,machine,filament}` directory. Five process presets and one filament preset are copied unchanged. The process preset "Anycubic Default 0.20 @Kobra X" and the other filament presets (PLA+, Matte, Silk, Default) are not exposed.
- **One edit:** `print_host` and `print_host_webui` are removed from `user/machine/Kobra X.json`. They held a LAN address and do not affect slicing. `kx-slicer` also drops them when it flattens.
- **System parents** come from the same app's `system/Anycubic` bundle, version 02.04.00.02, byte-identical to the files used by the slicing spike. Against upstream OrcaSlicer v2.4.2, the process and filament parents are identical and the machine parent adds one key: `"bed_temperature_formula": "by_first_filament"`.
- **Start G-code:** the machine parent's stock `G9111 bedTemp=… extruderTemp=…` macro with the firmware print-area comments. `docs/kobra_x_custom_start_gcode.md` describes what `G9111` does step by step; its explicit variants are drafts and are not used here.

## Why the bridge flattens them

The OrcaSlicer 2.4.2 CLI loads `--load-settings` and `--load-filaments` files as flat configs. It resolves `inherits` only for Bambu printers, so any key missing from a user preset silently falls back to an OrcaSlicer default. The raw Kobra X machine preset has 15 keys and fails validation (exit 205). `kx-slicer` therefore merges each chain, vendor base first and user preset last:

- machine `Kobra X` → `Anycubic Kobra X 0.4 nozzle` → `fdm_machine_common`
- process `<name> @Kobra X` → `0.20mm Standard @Anycubic Kobra X` → `fdm_process_common`
- filament `Anycubic PLA KX` → `Anycubic PLA @Anycubic Kobra X 0.4 nozzle` → `fdm_filament_pla` → `fdm_filament_common`

Parents are found by their `name` field, not by file name (`0.20mm Standard @Anycubic Kobra X 0.4 nozzle.json` is named `0.20mm Standard @Anycubic Kobra X`).

## Bed type

`curr_bed_type` is app state, not part of any preset. Without it the CLI assumes Cool Plate and heats the bed to 35 °C instead of 60 °C for PLA. `manifest.json` names the plate the Kobra X ships with, and the slicer writes it into every job.

## Changing presets

1. Export or copy the changed preset from the desktop slicer into `user/<type>/`. Remove `print_host` and `print_host_webui`.
2. If it inherits from a vendor preset that is not here, copy that parent chain into `system/Anycubic/<type>/`.
3. List a new preset in `manifest.json`. The layer height and material family come from the preset itself.
4. Re-run the golden test (`crates/kx-slicer/tests/golden.rs`) before moving to another OrcaSlicer build. Its numbers are the gate for any preset or slicer upgrade.
