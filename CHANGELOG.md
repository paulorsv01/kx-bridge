# Changelog

## [Unreleased]

The bridge is rewritten in Rust, with a new web interface, slicing on the server and an API for assistants (MCP). It supports one Anycubic Kobra X.

### New

- **Slicing on the server.** Upload a `.3mf` or `.stl`, choose material and quality, see the time and filament, and print. Uses the OrcaSlicer command line with the Kobra X presets in this repository.
- **A slicer in the browser.** Arrange several models on the plate, move, turn, scale and mirror them, paint supports, seam and color, print with up to four filaments, change any slicing setting for the plate, an object or a part, and check the result layer by layer.
- **A new web interface**, light and dark, for phone, desktop and OrcaSlicer's Device tab. It shows a running print in 3D, in the colors of its filaments, up to the current layer. Every stored model has a picture, also a plain `.stl`, and several files can be deleted at once.
- **Every print is a job** with its own status and history, including prints started at the printer or in OrcaSlicer.
- **A print starts only after a person confirms** that the bed is clear and the plate is in place.
- **An MCP server for assistants**, in `mcp/`: a Cloudflare Worker with the printer's tools, one card that confirms a print and then follows it with the part in 3D and the camera, and the web interface behind your sign-in, for use away from home.
- **Access tokens.** One for the interface and OrcaSlicer (its API key field), another for MCP, which has its own local port with fewer operations.
- **Event log** with print changes and printer errors, for MCP events and other clients.
- **Update check** against this repository's releases. The bridge tells and never replaces itself. A release can open a pull request on the repository with your server's configuration.
- **NixOS module and package**, an archive for other Linux servers, and [a guide](docs/deploy.md) to put it all on the air.

### Removed

- The Python bridge, its web interface and its Docker images.
- Several printers in one bridge, Spoolman, Obico, plugins, axis movement, the ACE dryer, the OctoPrint interface, the customizable dashboard, and the Windows and ARM builds.
- `.gcode.3mf` uploads. Send plain G-code, which is OrcaSlicer's default.

## Before 2.0.0

Versions up to 1.0.0-rc2 are described in the [original project](https://gitea.it-drui.de/viewit/KX-Bridge-Release).
