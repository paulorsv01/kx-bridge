# kx-slicer fixtures

`orca-2.4.2-kx1-razor-stand.gcode` is real OrcaSlicer CLI output, trimmed. The slicing spike produced it on 2026-12-23: OrcaSlicer-KX 2.4.2-kx1 Linux AppImage (sha256 `2ae23f2f…f6f81d`) in a linux/amd64 container, slicing a razor-stand project 3MF prepared exactly as `kx-slicer` prepares one (flattened `Balanced Fast 0.20 @Kobra X`, `Kobra X`, `Anycubic PLA KX`, `Textured PEI Plate`, colour `#75787B`), with `--orient 0 --arrange 0 --slice 0`, G-code only.

Kept as produced: the header block, the start of the executable block, the end of the executable block, the summary lines and the whole config block. Trimmed: the toolpaths between them (marked `; (body trimmed for the fixture)`) and the polygon of `EXCLUDE_OBJECT_DEFINE`. The untrimmed file has 705,986 lines and 17 MB.

Its numbers: 3h 43m 46s, 73.25 g, 880 layers, one filament `#75787B`, first-layer bed 60 °C. The same model sliced by the macOS build of 2.4.2-kx1 gives 3h 42m 8s and 72.96 g.
