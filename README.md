# KX-Bridge

Runs an Anycubic Kobra X from a home server: slice, print and watch from a browser, from OrcaSlicer or from an AI assistant. The printer stays on the local network and needs no Anycubic account or cloud.

![The plate editor with two objects, four filaments and the color brush](docs/images/slicer.png)

## What it does

- **Slices on the server.** Lay out `.stl` and `.3mf` models on the plate, paint supports, seam and color, change any slicing setting, print with up to four filaments, and check the result layer by layer. OrcaSlicer does the slicing, with presets for the Kobra X.
- **Controls the print.** Start, pause, resume and cancel. Temperatures, fan, speed, light, camera and filament slots.
- **Keeps every print as a job**, with its settings, status and history. That includes prints started on the printer's screen or in OrcaSlicer.
- **Works with OrcaSlicer** as a Klipper/Moonraker printer: upload, print, filament sync and the interface in the Device tab.
- **Works with assistants** through [printer-mcp](https://github.com/paulorsv01/printer-mcp), which uses a separate local port with fewer operations.

**A print starts only after a person confirms** that the bed is clear and the plate is in place. A click on Print in OrcaSlicer counts as that confirmation.

![A print at layer 8 of 100, with the part drawn up to the current layer](docs/images/printing.png)

## Limits

- One printer, the Kobra X. Tested with firmware 1.2.0.6. The states of firmware 2.0.x are known, but not tested on a printer.
- Slicing needs x86-64 Linux, because that is what the pinned OrcaSlicer build supports.
- The editor paints whole triangles. It does not cut models, add text or open STEP files.
- The OrcaSlicer connection follows its source code and is tested with recorded requests, not yet with the app itself.
- `.gcode.3mf` files are refused. Send plain G-code, which is OrcaSlicer's default.

## Run it on NixOS

The flake has a package and a module with a sandboxed systemd service.

```nix
{
  imports = [ kx-bridge.nixosModules.default ];

  services.kx-bridge = {
    enable = true;
    settings.printer.host = "192.168.1.50";
    credentials = {
      ui-token = "/etc/kx-bridge/ui-token";
      mcp-token = "/etc/kx-bridge/mcp-token";
      client-cert = "/etc/kx-bridge/client.crt";
      client-key = "/etc/kx-bridge/client.key";
    };
  };
}
```

1. **Turn on LAN mode** in the printer's settings.
2. **Create two tokens**, one for the interface and OrcaSlicer and one for MCP: `openssl rand -hex 32`.
3. **Get the client certificate.** The printer only accepts connections with the certificate and key that every Anycubic Slicer Next installation contains (`CN=AnycubicSlicer`). They belong to Anycubic, so they are not in this repository.
4. **Open** `http://<server>:7125` and enter the interface's token.

The other settings are in [`kx-bridge.example.toml`](rust/crates/kx-server/kx-bridge.example.toml). [docs/update.md](docs/update.md) explains how a new version reaches the server.

**Do not expose either port to the internet.** Anyone with a token can move and heat the printer.

### Connect OrcaSlicer

Use the **Anycubic Kobra X** printer profile. In the printer's connection settings, choose **Klipper** as the host type, enter `<server>:7125` as the address and the interface's token as the API key.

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
| [`api/`](api) | The contract: [HTTP](api/openapi.yaml), [events](api/events.md) and what [OrcaSlicer](api/moonraker-compat.md) uses |
| [`nix/`](nix) | The package, the module and the tests of the service |
| [`docs/`](docs/design.md) | How it is built, the [printer's protocol](docs/protocol.md), [jobs](docs/jobs.md) and [updates](docs/update.md) |

Before a push, run in `rust/` `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`, and in `ui/` `npm run typecheck`, `npm test` and `npm run build`. CI runs the same, and also starts the service in a NixOS virtual machine.

## License

[GPLv3](LICENSE). KX-Bridge began as a fork of [viewit/KX-Bridge](https://gitea.it-drui.de/viewit/KX-Bridge-Release), whose authors worked out the printer's protocol. A few parts come from OrcaSlicer under AGPLv3. See [NOTICE.md](NOTICE.md).

This project is not affiliated with Anycubic.
