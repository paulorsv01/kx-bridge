# Notice

KX-Bridge is free software under the **GNU General Public License v3.0** ([LICENSE](LICENSE)), except for the parts below.

## The MCP server, MIT

Everything in `mcp/` is under the MIT license ([mcp/LICENSE](mcp/LICENSE)). It is a separate program that talks to the bridge over HTTP. `mcp/src/bridge-api.d.ts` is generated from `api/`.

When it is built, it takes in the drawing of the part from `ui/`, which stays under the GPL. That bundle is not in this repository.

## Origin

The bridge is a derivative of [KX-Bridge](https://gitea.it-drui.de/viewit/KX-Bridge-Release) by viewit and contributors, GPLv3. The printer's protocol, its quirks and the first version of the OrcaSlicer interface come from their work. The Git history keeps their code and authorship.

## From OrcaSlicer, AGPLv3

[OrcaSlicer](https://github.com/OrcaSlicer/OrcaSlicer) is licensed under the GNU Affero General Public License v3.0. These derive from it and stay under that license:

- `rust/crates/kx-slicer/data/settings.json`: names, descriptions, limits and layout of the slicing settings, extracted by `rust/crates/kx-slicer/examples/extract_settings.rs`
- `rust/crates/kx-slicer/src/purge.rs`: the formula for how much filament to purge between two colors
- `rust/presets/`: the presets, based on OrcaSlicer's profiles for Anycubic printers

Section 13 of both licenses allows combining them. Whoever offers the combined program over a network must offer its source to those who use it.

The bridge runs OrcaSlicer itself as a separate program. The Nix package downloads the build it needs.

## From Anycubic

The printer asks for the TLS client certificate that comes with Anycubic Slicer Next. It belongs to Anycubic and is not distributed here.

The protocol was reverse-engineered for interoperability. KX-Bridge is independent of Anycubic Technology Co., Ltd., and is neither endorsed nor supported by them. All trademarks belong to their owners.
