# KX-Bridge in Rust

This directory holds the Rust rewrite of the bridge. The Python tree at the repository root stays as the reference until cutover. The first Rust release is 2.0.0.

The contract is the source of truth: `api/openapi.yaml`, `api/events.md`, `api/schemas/`, `api/moonraker-compat.md` and `docs/rewrite/` (scope, protocol, jobs, update, ui-inventory). The tests read it from there.

## Toolchain and commands

`rust-toolchain.toml` pins Rust **1.100.1** with `rustfmt` and `clippy`. Install it with mise, which uses rustup under `~/.rustup` and changes no shell or global configuration:

```sh
mise install rust@1.100.1
mise exec rust@1.100.1 -- rustup component add rustfmt clippy
```

Run every command from `rust/` through mise:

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
| `kx-types` | Serde types for every v2 DTO, enum and event; value formats (timestamp, colour, ids); problem code -> HTTP status | | serde, chrono |
| `kx-core` | The domain: printer state, jobs, event log, file store, preferences, slot mapping, update check. Defines the boundary traits (`ports`) and the API the server calls (`api`) | `CoreApi` | kx-types |
| `kx-proto` | The Kobra X LAN protocol: MQTT 3.1.1 over mutual TLS, credentials and uploads on HTTP 18910, the ffmpeg camera actor | `PrinterLink`, `Camera` | kx-core, kx-types |
| `kx-slicer` | The pinned OrcaSlicer CLI and the presets under `presets/` | `Slicer` | kx-core, kx-types |
| `kx-fake-printer` | A Kobra X on loopback for tests and the demo: MQTT over mutual TLS, `/info`, `/ctrl`, `/gcode_upload` | | |
| `kx-server` | HTTP: v2 API on two listeners, Moonraker subset, SSE, `/websocket`, the UI document, auth. The `kx-bridge` binary | | kx-core, kx-types; `main.rs` also wires kx-proto and kx-slicer |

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
| Which request a reply or rejection belongs to (msgid, §8.6 attribution) | kx-proto | `CommandOutcome`, `Report::Rejection` |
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
| Presets catalogue, slicer version | kx-slicer | `Slicer::presets/info` |
| Who is calling (UI, MCP, Orca) and therefore the job origin | kx-server (listener and route) | `Surface` argument |
| Tokens, stream tokens, listeners | kx-server | |
| Contract spellings, formats, problem code -> HTTP status | kx-types | the types |

## Boundaries

All boundary traits live in `kx-core`. They return `BoxFuture` instead of using `async fn` so they work as `Arc<dyn Trait>`.

`kx_core::ports` (implemented by other crates):

```rust
pub trait Clock: Send + Sync + 'static {
    fn now(&self) -> Timestamp;
}

pub trait PrinterLink: Send + Sync + 'static {
    fn link(&self) -> watch::Receiver<Link>;
    fn reports(&self) -> broadcast::Receiver<Inbound>;
    fn send(&self, command: Command) -> BoxFuture<'_, Result<CommandOutcome, LinkError>>;
    fn list_storage(&self) -> BoxFuture<'_, Result<Vec<StorageEntry>, LinkError>>;
    fn delete_from_storage(&self, printer_filename: String) -> BoxFuture<'_, Result<(), LinkError>>;
    fn upload(&self, request: UploadRequest) -> BoxFuture<'_, Result<(), UploadError>>;
    fn set_print_polling(&self, active: bool);
}

pub trait Camera: Send + Sync + 'static {
    fn set_source(&self, url: &str);
    fn set_capture_state(&self, state: CaptureState);
    fn status(&self) -> CameraStatus;
    fn snapshot(&self, max_age: Duration) -> BoxFuture<'_, Result<Snapshot, CameraUnavailable>>;
    fn stream(&self) -> BoxFuture<'_, Result<broadcast::Receiver<Bytes>, CameraUnavailable>>;
    fn reset(&self) -> CameraStatus;
    fn frames(&self) -> watch::Receiver<u64>;
}

pub trait Slicer: Send + Sync + 'static {
    fn info(&self) -> SlicerInfo;
    fn presets(&self) -> PresetCatalog;
    fn slice(&self, request: SliceRequest) -> BoxFuture<'_, Result<SliceOutput, SliceError>>;
}
```

`kx_core::api` (implemented by kx-core, called by kx-server): `CoreApi`, held as `CoreHandle = Arc<dyn CoreApi>`. It has one method per v2 operation (the doc comment names the `operationId`), plus `orca_upload` and `orca_print_start` for the Moonraker surface, `subscribe_state`, `subscribe_jobs` and `subscribe_log` for SSE and the WebSocket, and `staging_dir` for uploads. Errors are `CoreError { code: ProblemCode, message, printer_code, field_errors, camera }`. The caller passes a `Surface` (`Ui`, `Mcp`, `Orca`) wherever the origin or the confirmation rules depend on it.

`kx_core::start(CoreConfig, CoreDeps) -> Result<CoreHandle, StartError>` is how the binary builds the core.

## Decisions

- **One TLS crypto provider, aws-lc-rs**, the rustls default: rustls, tokio-rustls, rumqttc (`use-rustls`), reqwest (`rustls`) and rcgen (`aws_lc_rs`). No OpenSSL. ring was the first choice for its lighter build, but rustls 0.23.48 deprecated its ring provider (no post-quantum key exchange). With one provider compiled in, rustls picks it without an explicit install, so tests need no setup. `kx-bridge` installs it explicitly at startup. Do not enable the `ring` feature of rustls, tokio-rustls or reqwest anywhere. The `ring` crate still compiles because rumqttc pulls `rustls-webpki` 0.102, but it is not a rustls provider. The printer's TLS 1.3 `TLS13_AES_256_GCM_SHA384` suite is in the provider.
- **PEM parsing with `rustls-pki-types` (`PemObject`), not `rustls-pemfile`.** `rustls-pemfile` is no longer maintained and its parser moved into pki-types.
- **No `rumqttd`.** Version 0.20 pulls rustls 0.22, axum 0.7 and a metrics stack. The fake TLS broker for tests is a small loopback server on `tokio-rustls` with `rcgen` certificates, speaking MQTT through `rumqttc::mqttbytes::v4` (`Packet::read`/`write`).
- **`TCP_USER_TIMEOUT` needs its own socket.** `rumqttc` 0.25.1 offers no hook for socket options or a custom stream (its `NetworkOptions` has only buffer sizes, nodelay, connect timeout and bind device). The session needs `TCP_USER_TIMEOUT` 15 s and keepalive 5/3/3 before the TLS handshake, so kx-proto drives it over its own `socket2` + `tokio-rustls` stream with the `rumqttc::mqttbytes::v4` codec.
- **Test-only crates:** `pretty_assertions` for diffs, `jsonschema` (offline, no default features) to validate JSON against the contract schemas, and `serde-saphyr` to read `openapi.yaml`. Read it as YAML 1.2 (`strict_booleans = true`); OpenAPI 3.1 requires YAML 1.2.
- **Debug builds keep line tables only**, and dependencies carry no debug info, to save disk and memory.

## Contract tests

`kx-types/tests/support` builds an offline `jsonschema` registry over `api/`. The kx-types tests compare every enum and type with it, and the kx-server tests check every v2 answer against it.

## Running it

`kx-bridge --config <FILE>` needs a configuration file; `crates/kx-server/kx-bridge.example.toml` documents it. Secrets are always named by file.

To work on the UI without a printer, run the bridge against the fake one:

```sh
mise exec rust@1.100.1 -- cargo run -p kx-server --example demo
```

It prints its addresses and tokens. It never contacts a real printer.

## On NixOS

`flake.nix` offers the bridge with its UI and presets (`packages.default`), the slicer (`packages.orca-slicer-kx`) and `nixosModules.default`. `nix/module.nix` starts with an example.

After `ui/package-lock.json` changes, update `npmDepsHash` in `nix/package.nix` with `nix run nixpkgs#prefetch-npm-deps -- ui/package-lock.json`.

## Tests

- Fakes stand only at the boundaries: the printer (`kx-fake-printer`), the OrcaSlicer binary, ffmpeg, the clock and the network. No test talks to a real printer.
- `crates/kx-slicer/tests/golden.rs` slices with the real OrcaSlicer CLI. It is ignored by default; run it before changing a preset or the slicer build.
- Secrets never enter the tree. Test certificates are generated at runtime, and `.gitignore` blocks `*.pem`, `*.key` and `*.crt`.
