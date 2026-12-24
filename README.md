# KX-Bridge

Runs an Anycubic Kobra X from a home server: slice, print and watch from a browser, from OrcaSlicer or from an AI assistant. The printer stays on the local network and needs no Anycubic account or cloud.

![The plate editor](docs/images/slicer.png)

## What it does

- **Slices on the server.** Lay out `.stl` and `.3mf` models on the plate, paint supports, seam and color, change any slicing setting, print with up to four filaments, and check the result layer by layer. OrcaSlicer does the slicing, with presets for the Kobra X.
- **Shows and controls the print.** The part in 3D, as far as it is printed, and the camera. Start, pause, resume and cancel. Temperatures, fan, speed, light and filament slots.
- **Keeps every print as a job**, with its settings, status and history. That includes prints started on the printer's screen or in OrcaSlicer.
- **Stores your files**, with a picture of each one, also of a plain `.stl`. Delete one or several at once.
- **Works with OrcaSlicer** as a Klipper/Moonraker printer: upload, print, filament sync and the interface in the Device tab.
- **Works with assistants** such as Claude and ChatGPT, through its [MCP server](mcp/README.md). It runs on Cloudflare Workers and also serves the interface to you away from home. It is optional.

**A print starts only after a person confirms** that the bed is clear and the plate is in place. A click on Print in OrcaSlicer counts as that confirmation.

![A running print](docs/images/printing.png)

## Limits

- One printer, the Kobra X. Tested with firmware 1.2.0.6. The states of firmware 2.0.x are known, but not tested on a printer.
- Slicing needs x86-64 Linux, because that is what the pinned OrcaSlicer build supports.
- The server slices for PLA only, because that is the only filament preset so far. G-code sliced elsewhere can use any material.
- The editor paints whole triangles. It does not cut models, add text or open STEP files.
- The OrcaSlicer connection follows its source code and is tested with recorded requests, not yet with the app itself.
- `.gcode.3mf` files are refused. Send plain G-code, which is OrcaSlicer's default.

## Put it on the air

You need the printer in LAN mode, an x86-64 Linux server on the same network, and the client certificate that comes with Anycubic Slicer Next.

1. **Install the bridge**, with the flake on NixOS or with the release archive on another Linux.
2. **Open** `http://<server>:7125` and enter the interface's token.
3. **Connect OrcaSlicer**, if you use it.
4. **Deploy the MCP server**, if you want to reach the printer from outside or from an assistant.

**[docs/deploy.md](docs/deploy.md) has every step**, with backups and updates.

**Do not expose the bridge's ports to the internet.** Anyone with a token can move and heat the printer. The MCP server is the way in from outside, behind your own sign-in.

## Develop

Everything runs against a simulated printer. No test talks to a real one.

```sh
cd ui && npm ci && npm run build
cd ../rust && cargo run -p kx-server --example demo -- ../ui/dist/index.html
```

Open http://127.0.0.1:7125 with the token the demo prints. It answers every model with the same sliced file, unless `ORCA_BIN` points to an OrcaSlicer binary.

| Where | What |
| --- | --- |
| [`rust/`](rust/README.md) | The bridge: printer protocol, jobs, slicing and HTTP server |
| [`ui/`](ui) | The interface, in React and Tailwind, built into a single HTML file |
| [`mcp/`](mcp/README.md) | The MCP server, a Cloudflare Worker |
| [`api/`](api) | The contract: [HTTP](api/openapi.yaml), [events](api/events.md) and what [OrcaSlicer](api/moonraker-compat.md) uses |
| [`nix/`](nix) | The package, the module and the tests of the service |
| [`docs/`](docs) | [Putting it on the air](docs/deploy.md), [how it is built](docs/design.md), the [printer's protocol](docs/protocol.md), [jobs](docs/jobs.md) and [updates](docs/update.md) |

Before a push, run in `rust/` `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`, and in `ui/` and `mcp/` `npm run typecheck`, `npm test` and `npm run build`. CI runs the same, and also starts the service in a NixOS virtual machine.

## License

[GPLv3](LICENSE), except for the MCP server in `mcp/`, which is under the [MIT license](mcp/LICENSE). KX-Bridge began as a fork of [viewit/KX-Bridge](https://gitea.it-drui.de/viewit/KX-Bridge-Release), whose authors worked out the printer's protocol. A few parts come from OrcaSlicer under AGPLv3. See [NOTICE.md](NOTICE.md).

This project is not affiliated with Anycubic.
