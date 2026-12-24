# The bridge

The Cargo workspace of KX-Bridge: the printer protocol, jobs, slicing and the HTTP server, built into one binary, `kx-bridge`.

The contract is the source of truth: `api/openapi.yaml`, `api/events.md`, `api/schemas/` and `api/moonraker-compat.md` say what the bridge answers. `docs/protocol.md`, `docs/jobs.md` and `docs/update.md` say how it behaves, `docs/deploy.md` how to install it, and `docs/design.md` records the decisions. The tests read the contract from `api/`.

## Toolchain and commands

`rust-toolchain.toml` pins Rust **1.100.1** with `rustfmt` and `clippy`. With mise, which uses rustup under `~/.rustup`:

```sh
mise install rust@1.100.1
mise exec rust@1.100.1 -- rustup component add rustfmt clippy
```

Run every command from `rust/`:

```sh
mise exec rust@1.100.1 -- cargo fmt --all
mise exec rust@1.100.1 -- cargo clippy --workspace --all-targets -- -D warnings
mise exec rust@1.100.1 -- cargo test --workspace
mise exec rust@1.100.1 -- cargo test -p kx-types        # one crate
```

CI (`.github/workflows/check.yml`) runs `fmt --check`, `clippy -D warnings` and `test` with `--locked`, checks the UI in `ui/`, and builds and starts the NixOS service (`nix/`).

The code must also compile with the Rust of the nixpkgs release that `flake.lock` pins, which can be older than the toolchain above. `rust-version` in `Cargo.toml` says which.

## Crate map

| Crate | Owns | Implements | Depends on |
|---|---|---|---|
| `kx-types` | Serde types for every DTO, enum and event of the contract; value formats (timestamp, colour, ids); problem code -> HTTP status | | no other crate here |
| `kx-core` | The domain: printer state, jobs, event log, file store, preferences, slot mapping, update check. Defines the boundary traits (`ports`) and the API the server calls (`api`) | `CoreApi` | kx-types |
| `kx-proto` | The Kobra X LAN protocol: MQTT 3.1.1 over mutual TLS, credentials and uploads on HTTP 18910, the ffmpeg camera actor | `PrinterLink`, `Camera` | kx-core, kx-types |
| `kx-slicer` | The pinned OrcaSlicer CLI and the presets under `presets/` | `Slicer` | kx-core, kx-types |
| `kx-server` | HTTP: the v2 API on two listeners, the Moonraker subset, SSE, `/websocket`, the UI document, auth. The `kx-bridge` binary | | kx-core, kx-types; `main.rs` also wires kx-proto and kx-slicer |
| `kx-fake-printer` | A Kobra X on loopback for tests and the demo: MQTT over mutual TLS, `/info`, `/ctrl`, `/gcode_upload` | | no other crate here |

```
kx-types <── kx-core <──┬── kx-proto
                        ├── kx-slicer
                        └── kx-server (lib: CoreHandle only; main.rs: wires proto + slicer)
```

## Who owns which fact

Each fact has one owner. Others read it through the owner's API.

| Fact | Owner | Read by others through |
|---|---|---|
| Link status (`online`/`connecting`/`offline`, reason) | kx-proto supervisor | `PrinterLink::link()` |
| Raw printer messages, decoded | kx-proto | `PrinterLink::reports()` |
| Which request a reply or rejection belongs to (docs/protocol.md §8.6) | kx-proto | `CommandOutcome`, `Report::Rejection` |
| Wire forms: topics, envelopes, `print/start` JSON layout, upload multipart | kx-proto | `PrinterLink::send/upload` |
| `PrinterPhase`, progress, temperatures, slots: the `PrinterState` snapshot | kx-core state owner | `CoreApi::printer_state/subscribe_state` |
| Jobs, their status and origin | kx-core (SQLite job row) | `CoreApi` job methods, `subscribe_jobs` |
| Event log, cursors, epoch | kx-core (SQLite) | `CoreApi::events_page/subscribe_log` |
| `print/start` values (mapping, preferences) | kx-core | `Command::PrintStart(PrintStart)` |
| Stored files, `paint_info`, G-code metadata | kx-core | `CoreApi` file methods |
| Preferences | kx-core (SQLite) | `CoreApi::preferences` |
| Update status | kx-core (cached in SQLite) | `CoreApi::update_status` |
| Camera URL, frames, pipeline state | kx-proto camera actor | `Camera` (fed by kx-core) |
| Capture state (`requested`/`confirmed`/`stopped`) | kx-core | `Camera::set_capture_state` |
| Presets, the settings a job may change, slicer version | kx-slicer | `Slicer::presets/settings/info` |
| Who is calling (UI, MCP, Orca) and therefore the job origin | kx-server (listener and route) | `Surface` argument |
| Tokens, stream tokens, listeners | kx-server | |
| Contract spellings, formats, problem code -> HTTP status | kx-types | the types |

## Boundaries

All boundary traits live in `kx-core`, and their doc comments hold the rules. They return `BoxFuture` instead of using `async fn`, so they work as `Arc<dyn Trait>`.

| Trait | What it is |
|---|---|
| `ports::PrinterLink` | Everything the core needs from the printer: link state, reports, commands, storage, uploads |
| `ports::Camera` | The local camera pipeline: snapshots, stream, status |
| `ports::Slicer` | Slicing, presets and the settings catalogue |
| `ports::Clock` | Wall time: `SystemClock`, or `ManualClock` in tests. Timers use `tokio::time` |
| `api::CoreApi` | What the server may ask of the core, held as `CoreHandle = Arc<dyn CoreApi>` |

`CoreApi` has one method per operation of the contract (the doc comment names the `operationId`), plus `orca_upload` and `orca_print_start` for the Moonraker routes, `subscribe_state`, `subscribe_jobs` and `subscribe_log` for SSE and the WebSocket, and `staging_dir` for uploads. Errors are `CoreError`, whose `ProblemCode` decides the HTTP status. The caller passes a `Surface` (`Ui`, `Mcp`, `Orca`) wherever the origin or the confirmation rules depend on it.

`kx_core::start(CoreConfig, CoreDeps)` builds the core and returns its handle.

## Dependencies

- **One TLS crypto provider, aws-lc-rs**, the rustls default: rustls, tokio-rustls, rumqttc (`use-rustls`), reqwest (`rustls`) and rcgen (`aws_lc_rs`). No OpenSSL. With one provider compiled in, rustls picks it without an explicit install, so tests need no setup. `kx-bridge` installs it explicitly at startup. Do not enable the `ring` feature of rustls, tokio-rustls or reqwest anywhere: rustls 0.23.48 deprecated that provider, which has no post-quantum key exchange. The `ring` crate still compiles because rumqttc pulls `rustls-webpki` 0.102, but it is not a rustls provider. The printer's TLS 1.3 `TLS13_AES_256_GCM_SHA384` suite is in aws-lc-rs.
- **PEM parsing with `rustls-pki-types` (`PemObject`)**, because `rustls-pemfile` is no longer maintained.
- **The MQTT session owns its socket.** `rumqttc` 0.25.1 has no hook for socket options or a custom stream. The session needs `TCP_USER_TIMEOUT` 15 s and keepalive 5/3/3 before the TLS handshake, so kx-proto drives it over its own `socket2` + `tokio-rustls` stream with the `rumqttc::mqttbytes::v4` codec.
- **The fake broker is a small loopback server** on `tokio-rustls` with `rcgen` certificates and the same codec. `rumqttd` 0.20 would pull rustls 0.22, axum 0.7 and a metrics stack.
- **Test-only crates:** `pretty_assertions` for diffs, `jsonschema` (offline, no default features) to validate JSON against the contract schemas, and `serde-saphyr` to read `openapi.yaml`. Read it as YAML 1.2 (`strict_booleans = true`); OpenAPI 3.1 requires YAML 1.2.
- **Debug builds keep line tables only**, and dependencies carry no debug info, to save disk and memory.

## Running it

`kx-bridge --config <FILE>` needs a configuration file; `crates/kx-server/kx-bridge.example.toml` documents it. Secrets are always named by file.

To work on the UI without a printer, run the bridge against the fake one:

```sh
mise exec rust@1.100.1 -- cargo run -p kx-server --example demo -- ../ui/dist/index.html
```

It prints its addresses and tokens. It never contacts a real printer.

## On NixOS

`flake.nix` offers the bridge with its presets (`packages.default`), the UI (`packages.ui`), the slicer (`packages.orca-slicer-kx`) and `nixosModules.default`. `nix/module.nix` starts with an example.

After `ui/package-lock.json` changes, update `npmDepsHash` in `nix/ui.nix` with `nix run nixpkgs#prefetch-npm-deps -- ui/package-lock.json`.

## Tests

- Fakes stand only at the boundaries: the printer (`kx-fake-printer`), the OrcaSlicer binary, ffmpeg, the clock and the network. No test talks to a real printer.
- `kx-types/tests/support` loads the schemas in `api/` offline. The kx-types tests compare every enum and type with them, and the kx-server tests check every v2 answer against them.
- `crates/kx-slicer/tests/golden.rs` slices with the real OrcaSlicer CLI. It is ignored by default; run it before changing a preset or the slicer build.
- Secrets never enter the tree. Test certificates are generated at runtime, and `.gitignore` blocks `*.pem`, `*.key` and `*.crt`.
