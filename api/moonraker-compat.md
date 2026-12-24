# Moonraker surface for OrcaSlicer

OrcaSlicer has no driver for this bridge, so the bridge answers as a Moonraker server. This is the minimum surface that lets stock OrcaSlicer 2.5.x **upload**, **print** and **sync filament** against the Kobra X, and load the Device tab. Anything not listed here answers 404 (section 4).

What OrcaSlicer does is taken from its `v2.5.4` source (`74449c7`). The same endpoints exist at v2.5.0 and v2.5.2. Paths prefixed `orca:` are relative to `src/slic3r/` in that source; a bare file name or line number continues the last one.

OrcaSlicer-KX is a fork of OrcaSlicer with Kobra X patches. Its source was not read, so what this document says it reads is unverified.

## 1. Two client paths

| | A. Legacy print host (default) | B. Printer agent (experimental) |
|---|---|---|
| Enabled by | default (`use_printer_agents = false`, `orca: libslic3r/AppConfig.cpp:724-728`) | Preferences → Developer → "Use printer agents", plus Printer Agent = Moonraker (`orca: GUI/Preferences.cpp:2371-2375`) |
| Calls | `/server/info`, `/server/files/upload` (`print=true/false`), `/printer/print/start` (fallback) | `/server/info`, `/printer/objects/list`, `/printer/objects/query`, `/server/files/directory`, `/websocket`, `/server/files/upload` (`print=false`), `/printer/print/start`, `/printer/gcode/script`, `/server/database/item?namespace=lane_data` |
| Filament sync | none | yes |

Both paths must work. Filament sync exists only on path B, so its surface is the larger one.

## 2. Required surface

Every route here returns JSON unless stated. "Exactly 200" matters because OrcaSlicer's agent treats any status other than 200 as a failure (`orca: Utils/MoonrakerPrinterAgent.cpp:1404-1410`).

### 2.1 `GET /server/info` (A, B)

```json
{"result": {"klippy_connected": true, "klippy_state": "ready", "moonraker_version": "v0.9.3-1", "hostname": "kx-bridge"}}
```

- Path A requires only that `result.klippy_state` exists (`orca: Utils/Moonraker.cpp:91-99`).
- Path B reads `machine_name`/`hostname`, `moonraker_version` and `klippy_state` (`MoonrakerPrinterAgent.cpp:1444-1447`).
- `klippy_state` stays `"ready"` even while the printer is offline. The printer's state is reported in `print_stats.state` (section 2.3).

### 2.2 `GET /printer/objects/list` (B)

```json
{"result": {"objects": ["print_stats", "virtual_sdcard", "extruder", "heater_bed", "fan", "toolhead", "mmu"]}}
```

The list must be a non-empty string array (`MoonrakerPrinterAgent.cpp:1564-1577`). Listing `bed_mesh` or `probe` would set `support_bed_leveling`, so neither is listed.

### 2.3 `GET /printer/objects/query?<obj>&<obj>…` (B)

Objects are passed as bare query keys with no values (`?print_stats&virtual_sdcard&extruder&heater_bed&fan`, `MoonrakerPrinterAgent.cpp:1452-1471`), plus the fallbacks `?mmu` and `?box`. Unknown objects are **omitted** from the response, so `?box` returns `"status": {}`.

```json
{"result": {"eventtime": 12345.678, "status": {
  "print_stats":    {"state": "printing", "filename": "x.gcode", "print_duration": 600, "total_duration": 1800},
  "virtual_sdcard": {"progress": 0.33, "is_active": true, "file_path": "x.gcode"},
  "extruder":       {"temperature": 215.3, "target": 220},
  "heater_bed":     {"temperature": 59.8, "target": 60},
  "fan":            {"speed": 0.5},
  "toolhead":       {"homed_axes": ""}
}}}
```

| Field | Rule |
|---|---|
| `print_stats.state` | Projection of `PrinterPhase` (table below). Orca maps `printing`→RUNNING, `paused`→PAUSE, `complete`→FINISH, `error`/`cancelled`→FAILED, anything else →IDLE (`MoonrakerPrinterAgent.cpp:136-152`). |
| `print_stats.total_duration` | **`print_duration + remaining_s`**. Orca computes remaining as `(total - print)/60` (`:2344-2353`). With `total = print` it would always show 0 minutes left. |
| `print_stats.filename`, `virtual_sdcard.file_path` | The file name on printer storage, or the job's name while that is unknown. Empty while no job is active. |
| `virtual_sdcard.progress` | 0..1 |
| `fan.speed` | 0..1 |
| `toolhead.homed_axes` | Always `""`: the printer reports no homing state. Orca looks for upper-case `X`/`Y`/`Z` (`:2249-2257`). |

`PrinterPhase` → `print_stats.state`:

| PrinterPhase | print_stats.state | Note |
|---|---|---|
| idle, busy, unknown | `standby` | |
| preparing, printing, resuming, stopping | `printing` | |
| pausing, paused | `paused` | |
| finished | `complete` | |
| cancelled | `standby` | Moonraker itself says `cancelled`, which Orca shows as FAILED. A cancelled print is not a failure. |
| failed | `error` | |
| any, while the link is `offline` | `error` | While the link is `connecting`, the phase is `unknown`, so `standby`. |

The `mmu` object is a fallback for path B and OrcaSlicer-KX. Stock Orca uses it only when `lane_data` has no filament (`orca: Utils/MoonrakerFilamentSources.hpp:11-42`). Minimum fields: `num_gates`, `gate_status` (int, ≤0 means empty), `gate_material`, `gate_color` (`RRGGBB`), `gate_temperature`. OrcaSlicer-KX additionally reads `gate_filament_name`, `gate_vendor` and `active_filament` (unverified).

### 2.4 `GET /server/files/directory?path=gcodes` (B)

```json
{"result": {"dirs": [], "files": [{"path": "x.gcode", "modified": 1797545204.057, "size": 47023682, "permissions": "rw"}],
            "disk_usage": {"total": 8589934592, "used": 0, "free": 8589934592},
            "root_info": {"name": "gcodes", "permissions": "rw"}}}
```

- `disk_usage.free` **must be a number > 0**, otherwise Orca's print dialog says "No SD card" (`MoonrakerPrinterAgent.cpp:1580-1600, 2163-2176`). The numbers come from the printer's `buried/report` when known, else from a nominal 8 GiB. The printer sends that report once per print start, so it is unknown until the first print after the bridge starts.
- `files` lists printer storage (`GET /api/v2/printer/storage`). It is empty while the printer is offline.

### 2.5 `POST /server/files/upload` (A, B)

Request: `multipart/form-data` with fields `file` (part filename = upload name), `root` (`gcodes`), `print` (`"true"`/`"false"`), and `plateindex` (path A, `.gcode.3mf` only). `X-Api-Key` is sent if configured.

Response, **201**, top-level (no `result` envelope; Orca parses `item.path`, `print_started`, `print_queued` at the top level, `orca: Utils/Moonraker.cpp:277-297`):

```json
{"item": {"path": "benchy.gcode", "root": "gcodes"}, "action": "create_file", "print_started": false, "print_queued": false}
```

Behaviour:
1. The file is stored like `POST /api/v2/files` (content-addressed, `paint_info` injected), uploaded to printer storage unless it is there already, and wrapped in a job with origin `orca` in status `sent`. While the printer is offline the answer is `409`.
2. With `print=true` the upload handler **does not start the print**. It answers `print_started: false`, and Orca then calls `/printer/print/start` itself (`Moonraker.cpp:326-334`). If the upload started the print as well, path A would start it twice, so `/printer/print/start` is the only start path.
3. Only `.gcode` is accepted. Other extensions get `415` and the Orca-readable error shape (section 2.10). `.gcode.3mf` is one of them (docs/design.md D7).

### 2.6 `POST /printer/print/start` (A fallback, B)

Request: `{"filename": "<name>"}` (+ `"plateindex"` on path A). Path B requires **exactly 200** (`MoonrakerPrinterAgent.cpp:2505-2511`).

Response: `200 {"result": "ok"}`.

Behaviour:
1. `filename` names the job, never "the last upload". The newest job in `ready` or `sent` that was not sliced here and has that name wins, under the uploaded name or the name on printer storage. Without one, a stored G-code file of that name gets a new job. A name the bridge does not know is `404`.
2. The start runs the same function as `POST /api/v2/jobs/{id}/print`. The checks that apply to an Orca start are listed per origin in docs/jobs.md §3: link online, printer phase `idle`/`finished`/`cancelled`/`failed`, no other active job, and the job's **positional** slot mapping (paint N → slot N, loaded and of the declared material family, jobs.md §4). Colour resolution never runs here: with filament sync the slot is already chosen in Orca, so two similar spools cannot block the start. There is no `slice_id` check (Orca jobs have no slice) and no request confirmation; the confirmation is recorded as `confirmed_via: orca_click`, and the job's origin becomes `orca` (jobs.md §3a). A click on Print counts as the confirmation (docs/design.md D6).
3. The answer is 200 once the start is published, or once the upload to the printer has begun when the printer no longer has the file. A precondition failure answers 409 with the Orca error shape. Orca shows it as `HTTP 409: <message>`.

### 2.7 `POST /printer/gcode/script` (B)

Request: `{"script": "<line>"}`. Response: `200 {"result": "ok"}`.

| Script | Action |
|---|---|
| `PAUSE`, `M25` | pause the active job |
| `RESUME`, `M24` | resume the active job |
| `CANCEL_PRINT`, `M524` | cancel the active job |
| `SET_HEATER_TEMPERATURE HEATER=extruder TARGET=n`, `M104 Sn` | nozzle target |
| `SET_HEATER_TEMPERATURE HEATER=heater_bed TARGET=n`, `M140 Sn` | bed target |
| anything else (including `G28`) | `400` with the Orca error shape, so nobody believes it ran |

Pause, resume and cancel answer `409` while nothing is printing.

### 2.8 `GET /server/database/item?namespace=lane_data` (B, filament sync)

```json
{"result": {"namespace": "lane_data", "key": "lanes", "value": {
  "lane0": {"lane": "0", "material": "PLA", "color": "75787B", "bed_temp": 60, "nozzle_temp": 210,
            "filament_id": "PKXPLA01", "name": "Anycubic PLA KX", "vendor_name": "Anycubic"},
  "lane1": {"lane": "1", "material": null, "color": null, "bed_temp": null, "nozzle_temp": null,
            "name": null, "vendor_name": null}
}}}
```

| Field | Rule (`MoonrakerPrinterAgent.cpp:1047-1097`) |
|---|---|
| `lane` | **String** holding a 0-based integer. A JSON number makes Orca drop the lane. |
| `material` | null or empty means no filament. Empty slots keep their `laneN` key so positions stay stable. |
| `color` | `RRGGBB`. `FFFFFF` when the printer reports no colour for a loaded slot. |
| `bed_temp`, `nozzle_temp` | integers. Typical values of the material family (PLA 60/210), because the printer reports none per slot. |
| `filament_id` | string only. Sent only when exactly one profile in the library has this id, and left out otherwise. Orca uses it as the preset id, so a shared one would pick a wrong preset. |
| `name`, `vendor_name` | Read only by OrcaSlicer-KX (unverified). |

The answer comes from the slots the bridge already knows. It sends nothing to the printer. Any other namespace is `404`.

### 2.9 `GET /websocket` (B), JSON-RPC 2.0

| Client sends | Server answers |
|---|---|
| `server.connection.identify` (id 0). Orca never reads the reply. | `{"jsonrpc":"2.0","id":0,"result":{"connection_id":1}}` |
| `printer.objects.subscribe` with `{"objects":{"print_stats":null,…}}` (id 1) | `{"jsonrpc":"2.0","id":1,"result":{"status":{…requested objects…},"eventtime":f}}` |
| WS ping | WS pong. Orca pings every 15 s and reconnects after 30 s idle (`MoonrakerPrinterAgent.hpp:101-109`). |
| any other method | `{"jsonrpc":"2.0","id":N,"error":{"code":-32601,"message":"Method not found"}}` |

Server pushes `{"jsonrpc":"2.0","method":"notify_status_update","params":[{<changed objects/fields>}, <eventtime>]}` on change. These are **only for subscribed objects** and are coalesced to at most 1 per second. Orca merges them field by field (`:2178-2202`), so partial diffs are fine. The bridge never sends `notify_klippy_disconnected`, which forces Orca to reconnect.

### 2.10 Errors on Orca-facing routes

```json
{"error": {"code": 409, "message": "Printer is busy", "traceback": "HTTP 409: Printer is busy"}}
```

Orca extracts a readable reason only from this shape (`orca: Utils/PrintHost.cpp:134-208`). Unknown paths return `404` with this shape. A catch-all that answers 200 would hide a missing route from Orca and from whoever looks for the fault.

### 2.11 `GET /` (Device tab)

The UI is served as **one self-contained HTML document**: JS and CSS inlined, no `<script src>` or `<link rel=stylesheet>`, and images as data URIs or same-origin API calls. The Device tab's webview is reported to load no external assets. The OrcaSlicer source does not confirm it, but honouring it costs nothing. The document itself needs no token. If an API key is configured, Orca injects `X-Api-Key` into the page's `fetch` (`orca: GUI/PrinterWebView.cpp:291-307`). It does not inject it into `<img>` or EventSource requests, so those use the stream token (see `openapi.yaml` securitySchemes).

## 3. Authentication on this surface

Every route in section 2 except `GET /` requires `X-Api-Key` (the `ui` token). Orca already sends it when the printer's API key field is filled (`Moonraker.cpp:53-59`, `MoonrakerPrinterAgent.cpp:1398-1400, 1878-1883`). The Moonraker surface is never served on the MCP listener.

## 4. Not served

OrcaSlicer 2.5.4 calls none of these, except where the table says so (checked by searching its source). Each one returns 404. Other Moonraker clients, such as Mobileraker, Mainsail or Obico, are not supported.

| Route | Who would use it |
|---|---|
| `/server/files/roots` | OrcaSlicer path A, which treats 404 as benign and falls back to `gcodes` (`Moonraker.cpp:131-144`) |
| `/printer/info`, `/machine/system_info` | Mainsail/Fluidd |
| `/printer/objects/subscribe` (HTTP), `/server/files/list`, `/server/files/metadata` | Mobileraker/Obico |
| `/printer/print/pause`, `/printer/print/resume`, `/printer/print/cancel` | Other Moonraker clients. The web UI uses `/api/v2/jobs/{id}/…`. |
| `/access/*`, `/machine/update/status`, `/server/history/list`, `/server/webcams/list` | Obico |
| `/server/database/list`, `POST /server/database/item`, other namespaces | Obico/Mainsail |
| `/api/version`, `/api/files/local`, `/api/files/{path}` | OctoPrint clients |
| WS methods other than identify/subscribe (`printer.print.start` and others) | Obico/Mobileraker. They get the JSON-RPC error of section 2.9, not a 404. |
| `/serve/{filename}` | Nobody, as far as is known. The `url` in `print/start` names this path (docs/protocol.md §8.4), but the printer starts from its own storage after the HTTP 18910 upload. That the printer never fetches it is unverified. |

## 5. Contract tests

They are in `rust/crates/kx-server/tests/moonraker.rs`, unless noted. Each names the fault it catches.

1. `GET /server/info` has `result.klippy_state`. Catches: path A "Test" and every upload failing with "doesn't look like Moonraker".
2. `GET /server/files/directory` returns numeric `disk_usage.free > 0` before any printer storage report. Catches: "No SD card".
3. Upload with `print=true` returns top-level `item.path`, `print_started: false`, `print_queued: false`, and publishes **zero** MQTT `print/start`. Then `/printer/print/start` publishes exactly one. Catches: the path A double start.
4. `/printer/print/start {"filename"}` returns exactly 200 and starts **that** file, not the last upload. Catches: wrong-file starts.
5. `lane_data`: `result.value` is an object, `lane` is a string, and an empty slot keeps its key with null fields. Catches: slot shifts in Orca's filament view.
6. WS subscribe answers `result.status` with exactly the requested keys that the server supports (section 2.2). Unsupported ones are omitted, as in section 2.3. The test asks for `display_status` too and asserts that the reply lacks it. Orca subscribes only to objects that `/printer/objects/list` lists, so this covers other clients. A temperature change yields a `notify_status_update` whose `params[0]` contains only subscribed objects. Pings are answered. Catches: Device-tab status freeze.
7. `GET /` contains no `<script src=` and no `<link rel="stylesheet"`. The build inlines both (`ui/vite.config.ts`); the server test checks only that the document is served whole and without a token. Catches: blank Device tab.
8. An unknown path returns 404 with `{"error":{"code","message"}}`. Catches: silent 200 catch-all.
9. `print_stats.total_duration - print_duration == remaining_s` while printing. Catches: Orca's 0-minute remaining display.
