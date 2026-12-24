# KX-Bridge Rust rewrite: contract (v2)

This directory and `api/` hold the contract that every rewrite front builds against:
- the Rust bridge;
- the React UI;
- the printer-mcp Worker;
- the server-config deployment.

It is written from the upstream 1.0.0-rc2 source in this repository (commit `229460e`) and from read-only captures of the live 0.9.29 bridge on home-server. Every claim cites `file:line` or a fixture. Inferences are marked as such.

## 1. Index

| File | Purpose |
|---|---|
| [`../../api/openapi.yaml`](../../api/openapi.yaml) | OpenAPI 3.1 for `/api/v2`, used by the UI and printer-mcp (`x-surface` says which listener serves each operation) |
| [`../../api/events.md`](../../api/events.md) | Event log, cursor semantics aligned with SEP-3415, emission and dedup rules |
| [`../../api/schemas/`](../../api/schemas/) | JSON Schemas: event envelope, `print.job`, `printer.error`, events page, shared enums |
| [`../../api/moonraker-compat.md`](../../api/moonraker-compat.md) | The Moonraker/OrcaSlicer surface to keep, its shapes and its contract tests |
| [`../../api/fixtures/live-0.9.29/`](../../api/fixtures/live-0.9.29/) | Redacted live captures from the 0.9.29 bridge (GET and read-only WS RPC only) |
| [`../../api/fixtures/v2/`](../../api/fixtures/v2/) | v2 examples that validate against the schemas |
| [`scope.md`](scope.md) | In/out of scope and the parity checklist, each item with its test |
| [`protocol.md`](protocol.md) | Kobra X MQTT/TLS, HTTP 18910 and camera protocol for the Rust client, with quirks |
| [`jobs.md`](jobs.md) | Job state machine, confirmation rule, send vs print, slot mapping, slicing, reconciliation |
| [`update.md`](update.md) | Our own update: fork releases, the update check, hand-off to the server-config pipeline |
| [`ui-inventory.md`](ui-inventory.md) | Keep/drop/improve list for the React UI |

## 2. Settled decisions

These are not reopened here:
- A single Anycubic Kobra X (4-slot unit, firmware 1.2.0.6 live).
- Rust (tokio, axum, rumqttc, rusqlite).
- React + TypeScript + Vite + Tailwind v4 UI that also works in OrcaSlicer's Device tab.
- printer-mcp is a stateless Cloudflare Worker that reaches the bridge only through a Workers VPC service over the existing Cloudflare Tunnel (`server-config/modules/cloudflared.nix`).
- MCP events (SEP-3415): the bridge owns an append-only log and the Worker's `check()` proxies it. Event types are `print.job` (arg `origin`, default `mcp`) and `printer.error` (all errors).
- The default process preset is "Balanced Fast 0.20 @Kobra X". The others are Quality 0.12, Quality Fast 0.12, Balanced 0.20 and Fast 0.28.
- "Send to printer" means upload only. Printing needs an explicit request **and** a human confirmation that the bed is clear and the plate is in place.
- Material is named by type, not slot. Slots are resolved by loaded material and colour.
- One branch `main`. No nightly or testing channels.
- Our own update, from the fork's GitHub releases. On NixOS it goes through the server-config pipeline and never replaces itself.

## 3. Decisions this contract makes

| # | Decision | Deciding factor |
|---|---|---|
| C1 | Connectivity (`link`) is modelled apart from the print phase (`PrinterPhase`) | Upstream encodes offline as `print_state=error`, which is indistinguishable from a failed print (`kobrax_moonraker_bridge.py:974,1014`) |
| C2 | Events are edge-triggered on derived job status and error identity, never on MQTT receipt | Every polled reply is processed twice upstream (state report §1.3). Without this, MCP consumers get duplicates. |
| C3 | One job row owns every print, including prints the bridge did not start (origin `printer`) | Upstream history misses those and never closes `failed` (files report §6). The live history has a phantom `printing` row. |
| C4 | Starts are confirmed by a printer state transition, not by the MQTT reply | Reply matching falls back to any report without a msgid (`kobrax_client.py:542-564`) |
| C5 | One `print/start` builder. The Orca upload never self-starts; `/printer/print/start` is the only start path. | Upstream has four divergent start paths and a probable double start in Orca path A (moonraker report §4.1) |
| C6 | Content-addressed file store (SHA-256), `paint_info` injected before hashing | Same-name and same-content collisions upstream (`gcode_store.py:98-112`) |
| C7 | No optimistic state writes. Control endpoints answer 202 and state follows printer reports. | Optimistic writes hide printer rejections (`last_ams_set_error` is computed and never exposed) |
| C8 | Camera: one actor, one printer connection, explicit staleness (503), idle stop, `/h264` dropped | Three printer connections and a 300 s backoff lockout upstream (camera report) |
| C9 | No credentials or camera tokens in any API response; no `ACAO: *` | `GET /api/settings` leaks the MQTT password today (`bridge_endpoints.py:2104`) |
| C10 | Preferences live in SQLite and are PATCHed live; connection settings come from Nix and are read-only | Upstream restarts the process on every save and its partial save wipes the printer name |
| C11 | UI gets server push (`/api/v2/stream`, SSE). No polling. | 2 s polling plus SSE ring-buffer replay upstream (ui-config report §4-5) |
| C12 | Moonraker `print_stats.total_duration = print + remaining` | Orca otherwise always shows 0 min remaining |
| C13 | Unknown Orca-facing paths return 404, not 200 `{}` | The catch-all hid a missing route on 0.9.29 |
| C14 | Slot colour matching uses CIEDE2000 with tunable thresholds (≤20, margin 10). Ambiguity is surfaced and never guessed. | Checked against the four live slot colours (jobs.md §4) |

## 4. Product decisions

| # | Subject | Decision | Why |
|---|---|---|---|
| D1 | Auth model | Two scoped static tokens (`ui`, `mcp`) as Nix secrets. A separate MCP listener on localhost serves only `mcp` operations and is the only VPC service target. `X-Api-Key` on the Moonraker routes. Short-lived query tokens for `<img>`/EventSource. | The tunnel can reach anything the host can. OrcaSlicer already sends `X-Api-Key` everywhere, so this costs nothing for Orca. |
| D2 | TLS library | rustls, with the printer's self-signed certificate pinned on first use | The printer negotiates TLS 1.3 with an AEAD cipher, so nothing needs OpenSSL's legacy settings |
| D3 | File name on printer storage | `<stem>-<sha256[0:8]>.gcode` (preference `printer_filename_style`, default `hash_suffix`) | It removes collisions while staying readable on the touchscreen |
| D4 | Multi-material models | Sliced on the server with up to four materials. A job may carry a scene (objects, parts, paint, settings), which the bridge writes as an OrcaSlicer project. | The CLI rejects filament ids with 3MF input, but it reads them from a project |
| D5 | Object skip | Not in v1. `PrintRequest.skip_objects` stays in the schema; a non-empty list gets 422. | It needs `fileDetails`, a 12 s ignore window and monotonic merge logic (`bridge_mqtt.py:235-278, 382-407`) |
| D6 | A Print click in OrcaSlicer | Counts as the bed-clear confirmation (`confirmed_via: orca_click`). The MCP and UI flows always ask. | A person is at the slicer. Parking the start would answer Orca 200 for a print that never begins. |
| D7 | `.gcode.3mf` uploads | Refused in v1 (415 with a readable error) | Orca's default Moonraker path sends plain `.gcode` |
| D8 | How Nix reads the private fork | A fine-grained read-only token (Contents: read on kx-bridge only) in `nix.conf` `access-tokens`, and the same token as an server-config Actions secret | It keeps the fork private and keeps NixOS generation rollback. Alternatives in update.md §3. |
| D9 | First Rust release | 2.0.0 | It sorts above upstream 1.0.0-rcN and 1.0.0, so version comparisons stay unambiguous |
| D11 | UI language | English only | One owner. Upstream's six languages are incomplete (fr/it miss 14 keys) |
| D12 | Dashboard | A fixed responsive layout, without GridStack | About 470 lines of upstream complexity. Layouts were per-browser anyway. |
| D13 | Snapshot resolution | Full resolution, from one ffmpeg with two outputs | "Show me the bed" needs detail, and it still uses one printer connection |

Facts still to confirm on the real setup:

| # | Fact | How |
|---|---|---|
| D10 | Chromium version of OrcaSlicer's Device tab. The UI is built for Chromium 111, the oldest that Tailwind v4 supports. | Load a page that prints `navigator.userAgent` in the Device tab |
| D14 | Whether "Use printer agents" is on. Both paths are supported; filament sync only exists with printer agents (moonraker report §1). | OrcaSlicer's preferences |
| D15 | Whether the printer ever fetches `/serve`, which the Rust bridge does not have | The 0.9.29 log line "Printer downloading file" during an Orca print |

## 5. Facts to verify live (read-only unless stated)

| Fact | How | Side effect |
|---|---|---|
| Negotiated TLS version and cipher | `journalctl`/container log of the 0.9.29 bridge, line `TLS connected cipher=` | none |
| Does the printer ever fetch `print/start.url`? | Same log, "Printer downloading file" | none |
| Does the printer accept a second MQTT session? | Connect a read-only subscriber while 0.9.29 runs | **May drop the live bridge's session.** The owner's call. |
| Do replies echo `msgid` (`print/*`, `video/startCapture`, `multiColorBox/setInfo`, `file/*`)? Do ACKs carry a top-level `state`? What does `failed` carry? | Raw MQTT capture (`MQTT_RAW_LOG=1`) during a real print | **Requires a config change on the live bridge.** The owner's call. Until then v2 never takes success from a msgid-less reply (protocol.md §8.6). |
| Does the printer send `light/report` after `light/control`? | Same raw capture while toggling the light | The owner's call. Until then the UI shows `light.requested` apart from the reported value (openapi `PrinterState.light`). |
| Slot status values other than 5 | Same raw capture while a slot is empty or reading RFID | The owner's call |
| Does the FLV camera serve frames without `video/startCapture`? | Needs `startCapture`/`stopCapture` | **Printer side effect.** The owner's call. It decides whether MCP snapshots need capture on demand (openapi `getCameraSnapshot`). |
| Does `busy` appear during a print without `project.state`? | Raw capture | The owner's call |

## 6. Upstream 1.0.0 stable: what is missing and what we inherit

Source: gitea report. Checked 2026-12-23.
- Upstream has no milestone or checklist for 1.0.0.
- rc1 and rc2 are published as non-prereleases, and the Docker image `:latest` is the rc2 image.
- Release CI has been disabled since 2026-11-25.
- No activity since 2026-12-12.

Unwritten gaps upstream:
- Confirm #108 on hardware.
- Do a physical multicolour print with `paint_info` (#109).
- Fix manual ACE slot assignment, rejected with `10501` (#100).
- Close the stale issues #106 and #107.
- Re-enable CI.

What the rewrite takes from that:

| Item | Where it lands |
|---|---|
| FW 2.0.x preparation states must map to an active phase (#106) | protocol.md §7, scope item 12 |
| `paint_info` on every Kobra X G-code, including our own slices (#109) | jobs.md §5, scope item 25 |
| Re-upload before print when the printer deleted the file (rc2) | jobs.md §3 (`sending` before `starting`), openapi `printJob`, scope items 36 and 36a |
| Combined RFID material strings (#101) | jobs.md §4 step 2 |
| Printer rejections (`10501`) become typed errors and `printer.error command_rejected` (#100) | api/events.md §5 |
| Lane data shape for OrcaSlicer 2.5 (#107) | moonraker-compat §2.8 |
| Version ordering with rc ranking (#104) | update.md §1, scope item 71 |
| OrcaSlicer 2.5 drops the port of a saved Moonraker printer | Ops note: configure the host as `home-server:7125` |
| If the Python bridge is upgraded before the rewrite lands | Pin `mbp.printerImage` by digest, not `:latest` (which is an rc) |

## 7. Fixture notes

- `api/fixtures/live-0.9.29/` was captured by `GET` and read-only WS RPC only, and nothing on the bridge or printer changed. The capture script is not part of the repository.
- Redacted: MQTT username, password and device id (also where the id appeared as `printer_id`), and the camera stream token. The LAN IP is kept.
- Trimmed: `kx_files.sample.json` keeps 3 of 34 records. Thumbnails and SVGs are truncated in it and in `kx_history_limit_5.json`.
- **Not copied:** the camera snapshot, because it shows the room. Tests use a synthetic 1280×720 JPEG. The unredacted `raw/` captures were also not copied (they contain the device id).
- The live `lane_data` fixture is the **0.9.29** shape (Bambu-style `ams[].tray[]`), not the rc2 shape stock Orca 2.5 reads (moonraker-compat §2.8).
