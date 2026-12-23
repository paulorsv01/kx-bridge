# Rust v1 scope and parity checklist

Settled decisions (see README §2): a single Kobra X; Rust (tokio, axum, rumqttc + TLS, rusqlite); a React + TS + Vite + Tailwind v4 UI; printer-mcp on Cloudflare Workers through a VPC service.

## 1. In scope

1. Printer state with one owner: link, phase, temperatures, fan, light, speed mode, progress, storage, pause reason.
2. Camera: snapshot and MJPEG stream, capture start/stop, camera status.
3. Filament slots (state, set material/colour, load/unload) and filament profiles (system library and user import, slot → profile override).
4. Stored files (models and G-code) and the print history (jobs), including the history imported from the upstream store at cutover (item 43a).
5. Print start, pause, resume, cancel. Light, fan, speed mode, temperatures.
6. The Moonraker subset OrcaSlicer 2.5.x uses (api/moonraker-compat.md).
7. **New:** server-side slicing with a pinned OrcaSlicer CLI and presets under `presets/`.
8. **New:** the job lifecycle (docs/rewrite/jobs.md).
9. **New:** the cursor-based event log (api/events.md).
10. **New:** our own update check and pipeline hand-off (docs/rewrite/update.md).
11. The React UI (docs/rewrite/ui-inventory.md).

## 2. Out of scope

Multi-printer; Spoolman; Obico (and `/api/camera/h264`); the plugin system; the OctoPrint shim (`/api/version`, `/api/files/*`); upstream Gitea self-update; nightly/testing channels; Windows and ARM binaries; axis/jog/motors-off; the smart-plug power switch; ACE dryer and auto-refill (no ACE unit is reported); the `extract_credentials.py` RAM scraper; the multi-printer `[printer_N]` config.

## 3. Parity checklist

Each item is an observable behaviour with the test that proves it. "Fake printer" is the test harness: a fake MQTT broker and a fake HTTP 18910 server fed with recorded payloads. **No test talks to the real printer.** Items marked **(new)** have no upstream equivalent. Items marked **(fix)** deliberately differ from upstream.

### Connection and protocol

1. Connects with MQTT 3.1.1 over mutual TLS using the configured client certificate, without verifying the server certificate. *Test:* the fake broker requires the client cert and presents a self-signed server cert, and the connection reaches `online`.
2. Subscribes to `anycubic/anycubicCloud/v1/printer/public/{mode}/{device}/#` after every successful connect. *Test:* the fake broker records SUBSCRIBE after a forced reconnect.
3. Publishes requests on the `slicer/printer` topic and `tempature/set`, `multiColorBox/setInfo` and `print/update` on the `web/printer` topic. *Test:* topic recorded per command.
4. The outbound envelope has `type`, `action`, a uuid4 `msgid`, a ms `timestamp` and `data` (null when empty). *Test:* JSON assertion.
5. A success reply resolves a waiter only by msgid; a report without a msgid never resolves a waiter as success. A msgid-less non-success reply is attributed only when exactly one request of that `type`/`action` is in flight (protocol.md §8.6). [?] whether the printer echoes msgids at all (README §5). **(fix)** *Test:* a spontaneous `print/report` during a pending `print/pause` leaves the waiter pending; a msgid-less failure while two requests of the same action are in flight is attributed to neither.
6. File actions resolve from the later `file/report` matched by `action`, and concurrent callers of the same action each get their answer. **(fix)** *Test:* two concurrent `listLocal` calls both resolve.
7. Reconnect backoff is 2, 4, 8, 15, 30, 60 s, capped at 60 s, retrying forever. *Test:* fake clock plus a broker that refuses connections.
8. An unplugged printer (no RST, no data) is detected as `offline` within 20 s, including while a publish is in flight. Requires `TCP_USER_TIMEOUT` 15 s plus keepalive. *Test:* the bridge reaches the fake broker through a proxy (a toxiproxy-style `timeout`/blackhole toxic, or a network namespace with an `iptables -j DROP` rule) that silently drops every packet in both directions after the connection is up; assert `offline` within 20 s, once idle and once with a publish in flight. A fake broker that only stops reading on loopback is not enough: its kernel still ACKs the data, so `TCP_USER_TIMEOUT` never fires and detection falls back to the missing PINGRESP (PINGREQ every 30 s, protocol.md §4), above the 20 s target.
9. CONNACK return code 5 sets `link.reason = credentials_rejected`, re-fetches credentials from HTTP 18910 once, and raises `printer.error credentials_rejected` if that does not help. *Test:* fake broker plus fake `/info` + `/ctrl`.
10. Credentials are derived from `/info` + `/ctrl` (md5 signature, AES-256-CBC with key `token[16:32]` and IV `data.token`). *Test:* known-answer vector built from the algorithm in `credentials.py:32-75`.
11. A publish while offline fails immediately with `printer_offline` and never blocks for the backoff. *Test:* timing assertion under 100 ms.

### State

12. Raw states map to `PrinterPhase` exactly as in protocol.md §7, including all 9 firmware 2.0.x preparation states. *Test:* table test (port of `tests/test_fw2_print_states.py`).
13. An unknown raw state keeps the previous phase and does not emit events. **(fix)** *Test:* `printing` → `"weird"` → the phase stays `printing`.
14. `print/report` without a top-level `state` changes no phase. **(fix)** *Test:* ACK-shaped report.
15. `print_time` and `remain_time` minutes become seconds; progress percent becomes a 0..1 fraction; progress is frozen while preparing. *Test:* port of `tests/test_api_state.py:57-75` and `test_metadata_and_print_state_reset.py:127-151`.
16. `info/report` uses `data.project.state` over `data.state`. *Test:* `state: busy` with `project.state: paused` → `paused`.
17. A terminal `info/report` after a finished job does not bring back the old filename or progress. **(fix)** *Test:* `print/report finished` then `info/report` with project filename and progress 100 → `progress` null.
18. Slots: raw status 5 → `loaded`; box id -1 → `toolhead` mode; global index = local index; colour `#RRGGBB`. *Test:* replay `api/fixtures/live-0.9.29/api_state.json` slot data.
19. A `multiColorBox/report` with `state: failed` and a list `data` is the printer refusing the last `multiColorBox/setInfo`: it raises `printer.error command_rejected` (`detail.command = multiColorBox/setInfo`, the slot index, `printer_code` 10501 when sent) and does not crash or drop later reports. With no `setInfo` in flight, it is logged and raises nothing. *Test:* port of `tests/test_multicolor_box_failed_state.py`, plus the no-request case.
20. A control command never changes state optimistically; the state changes only on the printer's report. **(fix)** [?] whether `light/report` follows `light/control` (README §5); until confirmed, the light keeps its last reported value (null before any report) and shows the command in `light.requested`. *Test:* `POST /printer/light` → `202`, `light.on` is unchanged and `light.requested` is set until `light/report`, which clears `requested`.
21. `GET /api/v2/printer` and every other response contain no MQTT credentials and no camera token. **(fix)** *Test:* grep the responses for the configured secrets.

### Files and printer storage

22. Upload accepts `.gcode`, `.3mf` and `.stl` (case-insensitive) and rejects others with 415. *Test:* table.
23. Identical bytes uploaded twice yield one file with the same `id` (`200` the second time). **(fix)** *Test:* upload twice.
24. Two different files with the same name coexist and deleting one leaves the other intact. **(fix)** *Test:* upload A and B named `x.gcode`, delete A, download B.
25. OrcaSlicer G-code for the Kobra X gets `paint_info` injected before hashing, and the operation is idempotent. *Test:* port of `tests/test_paint_info.py`.
26. G-code metadata (estimated time, layer heights, first thumbnail, paints with `used` from `T<n>` lines, grams, `printer_model`, `print_settings_id`) is parsed from the header and the body. *Test:* golden files, including the OrcaSlicer CLI output.
27. Pushing to the printer uses `POST /gcode_upload?s=<token>` on port 18910 with multipart fields `filename` + `gcode`, streamed from disk. *Test:* the fake 18910 server records the request; a 47 MB file does not raise RSS by more than 10 MB.
28. Printer storage listing pages through `file/listLocal` until a short page. **(fix)** *Test:* the fake returns 200 + 15 records and the listing has 215.
29. Thumbnails and SVGs are never inlined in list responses. **(fix)** *Test:* response size for 34 files is under 50 KB.

### Jobs, slicing and print

30. Creating a job from a model runs the slicer and ends in `ready` with `slice.estimated_duration_s`, `total_grams`, per-paint grams, `layer_count` and a preview. **(new)** *Test:* a fake slicer binary emits a golden G-code. A real-slicer test runs in CI only (pinned CLI).
31. The default process preset is "Balanced Fast 0.20 @Kobra X". **(new)** *Test:* create without `process_preset`.
32. A slicer failure or timeout gives `slice_failed` with `slicer_failed`/`slicer_timeout`. **(new)**
33. Slot resolution follows jobs.md §4: unique family match, variant preference, CIEDE2000 thresholds, `ambiguous`/`unsatisfiable` without failing creation. **(new)** *Test:* the table in jobs.md §4 against the live slot colours.
34. `send` uploads and stops at `sent`; no `print/start` is ever published. **(new)** *Test:* the fake broker records zero `print/start`.
35. `print` without a confirmation, or with a flag missing or `false` → `422 confirmation_required` (not `validation_failed`); `confirmed_via: ui_dialog` on the MCP listener → `422 validation_failed`; with a stale `slice_id` → `409 slice_mismatch`; a G-code or Orca job (no slice) prints without `slice_id`; with another active job → `409 job_conflict`; offline → `409 printer_offline`. **(new)** *Test:* one case each.
36. `print` re-uploads when the file is not on printer storage, then publishes exactly one `print/start` built by the single builder. *Test:* port of `tests/test_store_print_reupload.py`, plus a payload golden.
36a. `print` on a job whose file is not on the printer answers `202` with the job in `sending` without waiting for the upload, moves to `starting` only when `print/start` is published, and starts the 90 s window then. An upload failure returns the job to `ready` with `last_error` and no `confirmation`, and publishes no `print/start`. **(new)** *Test:* a fake 18910 server that takes 120 s to answer; the job is not `failed` at 90 s and reaches `starting` after the upload; a second case where the upload fails.
37. `ams_box_mapping` is positional; gaps point at a loaded tray; only used tools are mapped; `ams_color`/`material_type` come from the live slot. *Test:* port of `tests/test_auto_ams_box_mapping_empty_slot.py`, plus an assigned-mapping case (untested upstream).
37a. An OrcaSlicer upload maps paint N to slot N (jobs.md §4), so `/printer/print/start` starts with two loaded spools of the same material and similar colour, where a material request would be `ambiguous`. A used paint whose slot is empty or of another family answers 409. *Test:* two grey PLA slots, Orca G-code using T1 → `print/start` maps paint 1 to slot 1.
38. A start is confirmed by the first report for that file within 90 s that differs from the start baseline (api/events.md §6); otherwise `failed` with `print_start_unconfirmed`. **(fix)** *Test:* fake clock.
38a. A reprint of the same file is not closed by the previous print's leftover terminal state. **(fix)** *Test:* `finished` for X, then `info/report` keeps repeating `project.state=finished, filename=X`; print X again; the job stays `starting` until `preparing` arrives, and never becomes `completed` or `failed` before it.
38b. A start whose first report is `paused` (or `cancelled`/`failed`) for the job's file moves `starting` → `paused` (or the terminal status) and keeps the job's origin; no observed job is created. *Test:* start, then `print/report paused` with a msg for the same file.
39. Pause, resume and cancel publish with the job's `taskid` and leave the status unchanged until the printer reports. *Test:* fake broker.
40. A print the bridge did not start creates an observed job with origin `printer`. **(fix)** *Test:* `print/report printing` for an unknown file.
41. `failed` closes the job as `failed` and the next print gets its own job. A lingering `failed` phase does not block the next print. **(fix)** *Test:* failed → new print while the printer still reports `failed` → accepted, and the new job is not closed by that report.
42. A restart mid-print reconciles per jobs.md §6, and no job stays `printing` forever. **(fix)** *Test:* persist `printing`, restart with the printer `free` → `lost`.
43. Delete-after-print (when enabled) deletes only after `finished`, never after `stoped`/`canceled`. *Test:* port of `tests/test_delete_printer_file_after_print.py`.
43a. At cutover, the upstream history in `/var/lib/3d-printer/data` (`print_jobs` joined with `gcode_files`, `gcode_store.py:38-63`) is imported once as terminal jobs: `completed` and `cancelled` rows only, origin `printer` (the starter is unknown), `name` from the file name, `started_at`/`ended_at` kept, `file_id` null (upstream ids are not SHA-256). Rows still `printing` (the phantom row) are skipped. The import writes no events. **(new)** *Test:* import `api/fixtures/live-0.9.29/kx_history_limit_5.json`-shaped rows; `GET /jobs?state=ended` lists them and `GET /events?start=oldest` is empty. If the owner prefers to start with an empty history, replace this item with an explicit note in update.md.

### Events

44. `GET /events` without `after` returns no events and the head cursor. **(new)**
44a. A job created by the UI and printed through the MCP gets `origin: mcp` at the print request, and its following `print.job` events reach `GET /events?origin=mcp`. **(new)** *Test:* create on the UI listener, print on the MCP listener, read with `origin=mcp`.
45. A cursor replays the same entries with the same `event_id`s. **(new)**
46. A filtered subscription's cursor advances past non-matching entries. **(new)**
47. A cursor from a pruned range or another epoch returns `truncated: true` and never an error; a cursor exactly at the oldest retained entry minus one returns `truncated: false`; a malformed cursor returns 400 `invalid_cursor`. **(new)**
48. Repeated identical MQTT reports (including the double processing of polled replies) produce no duplicate events. **(new)** *Test:* feed each report twice and count events.
48a. Two rejections of the same command with the same code, for two different requests, produce two `command_rejected` events. **(new)** *Test:* two `setInfo` requests, each answered by `multiColorBox/report state=failed`.
49. A pause with msg/code raises one `printer.error` and one `print.job paused`; resume clears the error. **(new)**
50. A link loss under 15 s produces no event; a longer one produces one `connection_lost` raised and one cleared. **(new)**
51. Every event validates against `api/schemas/event.json`. **(new)** *Test:* schema validation in the event writer's test suite.

### Moonraker / OrcaSlicer

52-60. The nine contract tests in api/moonraker-compat.md §5.

### Camera

61. The source URL comes from `info/report data.urls.rtspUrl`; an empty value keeps the old URL; a change between two non-empty URLs restarts the pipeline with the new URL. *Test:* port and upgrade of `tests/test_camera_cache_url_rotation.py` (assert the respawn URL).
62. Concurrent first requests spawn exactly one ffmpeg (R1). *Test:* N parallel snapshot requests with a fake ffmpeg.
63. Reset during backoff respawns immediately (R2).
64. Killed or exited children are reaped; there are no zombies (R3/R7).
65. A stream with no frame within 5 s returns 503 before headers are committed (R5).
66. A slow MJPEG client never blocks the producer (drop-oldest). *Test:* a subscriber that never reads.
67. The JPEG framer handles split frames, garbage before SOI and several frames per read. *Test:* unit table.
68. A snapshot older than `max_age_ms` returns 503, never a stale 200. **(fix)**
69. ffmpeg stops 60 s after the last consumer. **(fix)**
70. Only one printer camera connection exists while snapshots and a stream run together. **(fix)** *Test:* the fake ffmpeg counts `-i` invocations.

### Update

71. Version ordering `0.9.29 < 1.0.0-rc1 < 1.0.0-rc2 < 1.0.0 < 2.0.0`. *Test:* port of `tests/test_update_version_parse.py`.
72. Drafts and prereleases are never offered.
73. `install_mode=nix` reports `apply.mode=pipeline`, and no code path writes the binary.
74. With no token, `check_error.code=no_token` and no network call is made.

### UI

75. `GET /` is one HTML document with no external script or stylesheet references.
76. A filename containing HTML renders as text.
77. Print is disabled until both confirmation checkboxes are checked.
78. Feed and slot edit are disabled unless the printer is idle; speed mode is enabled only while printing.

### Security

79. No `Access-Control-Allow-Origin: *` on any response.
80. (If D1 is accepted) every non-`health` route rejects requests without a token, and the MCP listener answers 404 for operations not tagged `mcp`.
