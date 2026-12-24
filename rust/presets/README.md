# Slicing presets

The OrcaSlicer presets the bridge slices with (docs/jobs.md §5). `kx-slicer` reads this directory at startup and serves the catalogue at `GET /api/v2/presets`.

## Layout

| Path | Contents |
|---|---|
| `manifest.json` | Which presets the bridge exposes, the machine preset, the bed type, and the OrcaSlicer build they were made with |
| `user/process/` | The six process presets: Quality 0.12, Quality Fast 0.12, Optimal Fast 0.16, Balanced 0.20, Balanced Fast 0.20 (the default) and Fast 0.28, all `@Kobra X` |
| `user/machine/Kobra X.json` | The machine preset |
| `user/filament/Anycubic PLA KX.json` | The filament preset |
| `system/Anycubic/` | Only the vendor parents these presets inherit from |

The files keep OrcaSlicer's own JSON format, so they can be imported into the desktop slicer and diffed against it.

## Where they come from

- **Build:** OrcaSlicer-KX **2.4.2-kx1**, a fork of OrcaSlicer 2.4.2 with Kobra X patches. `nix/orca-slicer-kx.nix` packages the same build.
- **User presets** come from the `user/default/{process,machine,filament}` directory of its desktop app, unchanged except for one edit: `print_host` and `print_host_webui` are removed from `user/machine/Kobra X.json`. They held a LAN address and do not affect slicing. `kx-slicer` also drops them when it merges the presets.
- **Optimal Fast 0.16** was made here, not in the desktop app. It sits between Quality Fast 0.12 and Balanced Fast 0.20: speeds and accelerations near their average, shells by thickness, and everything else as in both.
- **System parents** come from the same app's `system/Anycubic` bundle, version 02.04.00.02. The process and filament parents are identical to those of OrcaSlicer v2.4.2, and the machine parent adds one key: `"bed_temperature_formula": "by_first_filament"`.
- **Start G-code:** the machine parent's own, a `G9111 bedTemp=… extruderTemp=…` macro followed by comments with the print area. See [Start G-code](#start-g-code).

## Start G-code

What is known here comes from decompiling the firmware binary `avata_main`. `G9111` does this, in order:

1. `G9112 ENDTEMP=0`: scans the bed with the camera for foreign objects.
2. Starts heating without waiting, then `LEVIQ_PREHEATING … MOVE_TO_SWEEP=1`.
3. `LEVIQ_WIPING`: wipes the nozzle on the silicone pad.
4. `LEVIQ_AUTO_ZOFFSET IS_SAVE=0`: measures the Z offset with the strain gauge, with the fan at full speed.
5. Lifts to Z15 and checks the bed mesh with `QUICK_SWEEP_VERIFY`.
6. Waits for the print temperatures.

When changing it:

- Keep the comments with the print area. The firmware reads them.
- Do not add filament handling. `G9111` has none, because the firmware loads the filament at the first `T[n]`.
- The firmware does not have `BED_MESH_CLEAR`, `BED_MESH_PROFILE`, `OPEN_STEALTHCHOP`, `G28 W`, `LEVIQ2_AUTO_ZOFFSET` or `LEVIQ3_AUTO_ZOFFSET`, which appear in start G-codes shared online.
- `LEVIQ_TEMP_OFFSET` exists, but it was not found in `G9111`.

## Why the bridge flattens them

The OrcaSlicer 2.4.2 CLI loads `--load-settings` and `--load-filaments` files as flat configs. It resolves `inherits` only for Bambu printers, so any key missing from a user preset silently falls back to an OrcaSlicer default. The Kobra X machine preset holds only a few keys and fails validation on its own (exit 205). `kx-slicer` therefore merges each chain, vendor base first and user preset last:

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
4. Run the golden test (`crates/kx-slicer/tests/golden.rs`), also before moving to another OrcaSlicer build. Its numbers are the gate for any preset or slicer upgrade.
