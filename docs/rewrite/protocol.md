# Kobra X LAN protocol: what the Rust client must implement

This document specifies the printer side of the bridge. It describes MQTT over mutual TLS to the printer, the printer's HTTP API on port 18910 (credentials and file upload), and the HTTP-FLV camera stream.

Evidence is the upstream Python bridge at 1.0.0-rc2 (`229460e`). `file:line` cites code in this repository. Labels:
- **[V]**: stated by code, a test, or a code comment that records a live observation.
- **[I]**: inference, not verified.
- **[?]**: open, needs a live check.

> **Safety rule.** Development and tests never publish to the real printer. MQTT and HTTP 18910 sit behind traits. Contract tests run against a fake broker and fake HTTP server fed with recorded payloads. Read-only captures from the live printer are a separate, explicit task.

## 1. Endpoints

| What | Value | Evidence |
|---|---|---|
| MQTT broker | the printer itself, `printer_ip:9883` | [V] `kobrax_client.py:151`, `config_loader.py:504` |
| Address family | IPv4 only | [V] `kobrax_client.py:238`, `CHANGELOG.md:265-267` |
| HTTP API (credentials, upload) | `printer_ip:18910` | [V] `credentials.py:43`, `kobrax_client.py:745,811` |
| Camera | `http://printer_ip:18088/live/<token>` (HTTP-FLV), from `info/report data.urls.rtspUrl` | [V] live, `api/fixtures/live-0.9.29/api_camera.json` (token redacted) |
| Mode id | `20030` = Kobra X | [V] `credentials.py:73` |
| Prerequisite | printer setting "Enable LAN mode" | [V] `MANUAL.md:24` |

## 2. TLS

- **Mutual TLS** with the Anycubic Slicer client certificate (`anycubic_slicer.crt`/`.key`; CN=AnycubicSlicer, O=Anycubic, issuer "AC Root CA", valid 2023-07-20 to 2123-07-21). Every Anycubic Slicer install ships the same certificate. [V] `kobrax_client.py:43-45, 229-241`
- **No server verification.** No CA check and no hostname check. [V] `kobrax_client.py:230-231`
- **Cipher list** `DEFAULT:@SECLEVEL=0`. [V] `kobrax_client.py:232`
- **[?] Library choice.** rustls supports only TLS 1.2+ with AEAD suites and refuses SHA-1 signatures. `@SECLEVEL=0` suggests the printer may need something weaker. **Before choosing rustls, read the line `TLS connected cipher=` from the live bridge's log** (`kobrax_client.py:242`). This is read-only. If the printer negotiates TLS 1.2 with an ECDHE-AES-GCM suite, use rustls with a custom "accept any server cert" verifier. Otherwise use `tokio-native-tls`/`openssl` with `SECLEVEL=0`.
- **Certificate material is not in git.** It is third-party material outside GPLv3 (`README.md:292-297`). Deliver it as a Nix secret and load it from a configured path. The fork currently tracks `anycubic_slicer.crt`/`.key` from upstream: removing them from the Rust tree is part of the rewrite.
- [?] `/ctrl` also returns `devicecrt`/`devicepk` (section 3). Whether these per-device credentials could replace the shared client certificate is unknown. Do not depend on it.

## 3. Credentials (HTTP 18910)

[V] `credentials.py:32-75`:

1. `GET http://ip:18910/info` → JSON with `token`.
2. `nonce` = 6 random alphanumeric characters, `ts` = epoch ms, `sign = md5_hex( md5_hex(token[0:16]) + str(ts) + nonce )`.
3. `POST http://ip:18910/ctrl?ts=..&nonce=..&sign=..&did=random` → `{"data": {"info": <base64>, "token": <iv>}}`.
4. AES-256-CBC decrypt with PKCS7 unpadding. The key is `token[16:32]` from `/info` and the IV is `data.token`. The plaintext JSON has `ip`, `username`, `password`, `deviceId` (32 hex characters), `modeId`, `modelName`, `broker`, `devicecrt` and `devicepk`.
5. Timeout: 10 s per request.

Use: fetch at startup when no credentials are configured, and again after a CONNACK "not authorized" (return code 5, upstream detects `20020005`, `kobrax_moonraker_bridge.py:1029-1034`). Credentials stay in memory and are never returned by any API. [I] `/info` is unauthenticated, so anyone on the LAN can read the MQTT credentials. This is a firmware property, and nothing in the bridge can fix it.

The old process-memory scraper (`extract_credentials.py`) is obsolete and is not ported.

## 4. MQTT session

| Parameter | Value | Evidence |
|---|---|---|
| Protocol | MQTT 3.1.1 | [V] `kobrax_client.py:71` |
| Flags | username + password + clean session | [V] `:73` |
| Client id | `kobrax_bridge_<n>` upstream. Use a fixed `kx_bridge_rs`. | [V] `kobrax_moonraker_bridge.py:1245` |
| Keepalive | 60 s declared, PINGREQ every 30 s | [V] `:72, :390-404` |
| QoS | 0 for subscribe and publish, no retain | [V] `:80, :84-86` |
| Payload | compact JSON | [V] `:587-593` |

Upstream hand-rolls the protocol and ignores PINGRESP and SUBACK. `rumqttc` covers all of this. Unlike upstream, it also detects a missing PINGRESP.

[?] **One session at a time.** Upstream assumes the printer accepts a single mTLS session ("likely", comment only, `kobrax_client.py:169-175`). Until this is checked, **never run the Rust bridge and the live 0.9.29 bridge against the printer at the same time**. A second session may displace the first.

## 5. Connection supervisor (one owner)

Upstream has two owners that fight over the connection: the reader thread retries forever, while the poll loop goes offline, disconnects and probes TCP (mqtt report §11). The Rust bridge has **one** supervisor task:

```
Connecting ──CONNACK ok──▶ Online ──I/O error / PINGRESP timeout / TCP_USER_TIMEOUT──▶ Backoff ──timer──▶ Connecting
     │                                                                                     ▲
     └──CONNACK rc=5──▶ Backoff (reason credentials_rejected; re-fetch credentials once) ──┘
```

- Backoff: 2, 4, 8, 15, 30, 60 s, capped at 60 s, retrying forever. This is upstream parity (`kobrax_client.py:344-366`). The first 5 failures log at WARN and later ones at DEBUG.
- Socket options: `SO_KEEPALIVE` with idle 5 s, interval 3 s, count 3, and `TCP_USER_TIMEOUT` 15 000 ms. Upstream verified live that keepalive alone does not detect an unplugged printer: in-flight sends fall back to `tcp_retries2`, 13-30+ minutes (`kobrax_client.py:104-141`). Set these with `socket2` before the TLS handshake.
- Connect timeouts: TCP 5 s, CONNACK 3 s.
- Re-subscribe after every successful connect.
- The supervisor publishes `Link {status, reason, since}` on a `watch` channel. The state owner and the event log subscribe to it. `connection_lost` is raised after 15 s outside `Online` (api/events.md §5).
- A failed publish never blocks the caller. It returns `PrinterOffline` at once. Upstream needed a special non-blocking reconnect for this (`kobrax_client.py:317-325`).

## 6. Topics and envelope

| Direction | Topic | Use |
|---|---|---|
| Request/reply | `anycubic/anycubicCloud/v1/slicer/printer/{mode_id}/{device_id}/{type}` | queries and most commands |
| Fire-and-forget | `anycubic/anycubicCloud/v1/web/printer/{mode_id}/{device_id}/{type}` | state changes the printer accepts **only** here (section 8.3) |
| Subscribe | `anycubic/anycubicCloud/v1/printer/public/{mode_id}/{device_id}/#` | every inbound message |

Inbound routing key = the last two topic segments (`{type}/report`, `kobrax_client.py:515`).

Outbound envelope [V] `kobrax_client.py:586-593`:

```json
{"type":"print","action":"pause","msgid":"<uuid4>","timestamp":1734900000000,"data":{"taskid":"123"}}
```

Inbound top-level fields: `type`, `action`, `msgid` (optional), `timestamp`, `code` (200 success, 0 generic ACK, others failure, for example 10112), `state`, `msg`, `data` (object, list or null). A payload that is not JSON is logged and dropped. Upstream wraps it as `{"_raw": …}`. Valid JSON that is not an object is dropped (`tests/test_client_robustness.py:48-84`).

## 7. State mapping (`PrinterPhase`)

The printer's raw state comes from `print/report` top-level `state` or from `info/report data.project.state`. `info/report data.state` (`busy`/`free`) is used only when `project.state` is absent, because it would hide `paused` (`bridge_mqtt.py:168-173`).

| Raw state | PrinterPhase | Moonraker `print_stats.state` | Upstream `print_state` (`bridge_constants.py:14-46`) |
|---|---|---|---|
| `free` | idle | standby | standby |
| `busy` | busy | standby | printing |
| `preheating`, `auto_leveling`, `checking`, `init` | preparing | printing | printing |
| `updated` | keep the phase during a print, otherwise preparing | printing | printing |
| FW 2.0.x: `nozzle_heating`, `nozzle_cooling`, `nozzle_wiping`, `nozzle_purging`, `hotbed_heating`, `z_offset_calibrating`, `frequency_sweeping`, `extfilbox_filament_feeding`, `hotbed_cooling_off` | preparing | printing | printing |
| `printing` | printing | printing | printing |
| `pausing` | pausing | paused | paused |
| `paused`, `pause` | paused | paused | paused (`pause` unmapped → printing) |
| `resuming` | resuming | printing | printing |
| `resumed` | printing | printing | printing |
| `stopping` | stopping | printing | printing |
| `finished` | finished | complete | complete |
| `stoped` (sic), `canceled` | cancelled | standby | standby |
| `failed` | failed | error | error |
| any other string | keep previous phase; WARN once per value | unchanged | `printing` via print/report, `standby` via info/report |
| link not online | unknown | error | error (`kobra_state=offline`) |

Notes:
- `busy` is mapped to its own phase, not to `printing`. It is the device-level flag, and the job state machine ignores it. **[?]** Whether `busy` ever appears without a `project.state` during a real print needs a capture.
- `updated` says that a setting changed, such as the target temperature after the first layer. Firmware 1.2.0.6 sends it for about 3 s between two `printing` reports. [V] live, 2026-12-23
- FW 2.0.x states were observed live on firmware 2.0.2.2 (`tests/test_fw2_print_states.py:1-25`). The owner's printer runs 1.2.0.6 (`api/fixtures/live-0.9.29/api_state.json`).
- Progress is ignored while in `preparing`, because the printer sends per-step progress that would make it jump (`bridge_constants.py:48-58`, upstream issue 102).
- Units on the wire: `print_time` and `remain_time` are **minutes** (×60 → seconds, `bridge_mqtt.py:145-148`), and `progress` is **percent** (÷100). Dryer durations are minutes, but values above 1440 are treated as seconds (`bridge_ams.py:469-478`).
- The printer reports no Z position. It is estimated from layers (`kobrax_moonraker_bridge.py:346-387`).

## 8. Message catalogue

### 8.1 Queries (slicer topic, request/reply)

| type/action | data | Reply | Timeout | Use in v2 |
|---|---|---|---|---|
| `info/query` | null | `info/report` | 5 s | poll tick |
| `print/query` | null | `print/report` | 3 s | poll tick while a job is active, **including paused**. Upstream skips paused (`kobrax_moonraker_bridge.py:986`), so it can miss the pause reason. |
| `multiColorBox/getInfo` | null | `multiColorBox/report` | 5 s | poll tick |
| `skip/query_obj` | null | `skip/report` | 5 s | only if object skip stays in v1 |

Poll interval: 3 s (upstream default, clamped 1-60, `kobrax_moonraker_bridge.py:983`). It is not user-editable in v1.

`info/report` shape [V] `bridge_mqtt.py:162-233`:

```json
{"data": {"printerName": "...", "version": "1.2.0.6", "state": "free|busy",
  "project": {"state": "printing", "filename": "x.gcode", "progress": 42, "print_time": 10, "remain_time": 5,
              "curr_layer": 20, "total_layers": 100},
  "temp": {"curr_nozzle_temp": 215.3, "target_nozzle_temp": 220, "curr_hotbed_temp": 59.8, "target_hotbed_temp": 60},
  "urls": {"fileUploadurl": "http://<ip>:18910/gcode_upload?s=<token>", "rtspUrl": "http://<ip>:18088/live/<token>"},
  "fan_speed_pct": 0, "print_speed_mode": 2}}
```

### 8.2 Inbound reports

| Suffix | Shape | Handled into |
|---|---|---|
| `tempature/report` (sic) | `data.{curr,target}_{nozzle,hotbed}_temp` | temperatures |
| `print/report` | top-level `state`, `code`, `msg`; `data.{filename, progress, print_time, remain_time, curr_layer, total_layers, taskid, supplies_usage, settings.print_speed_mode}` | phase, progress, taskid, pause reason |
| `info/report` | 8.1 | name, firmware, phase, temps, URLs, fan, speed |
| `multiColorBox/report` | `data.multi_color_box[] {id, loaded_slot, auto_feed, feed_status{current_status, slot_index, type}, drying_status, slots[]}`. **On failure `state:"failed"` and `data` is a list.** This is the printer refusing a `multiColorBox/setInfo` (upstream #100, code 10501, `bridge_ams.py:391-398`), not a unit fault. | slots, active slot, activity; a failure becomes `command_rejected` for the last `setInfo` (8.6) |
| `light/report` | `data.{status, brightness}` | light |
| `file/report` | `action` + `code`/`state` + `data` (`listLocal` records, `fileDetails.file_details`, `deleteBatch`) | file action replies (8.5) |
| `buried/report` | `action:"PrintStart"`, `data.{task_name, gcode_size, estimate_duration (s), total_layers, storage_total (MB), storage_used (MB)}`, once per print start | storage, start confirmation |
| `skip/report` | `data.objects_skip_parts` (or `skipped`/`skipped_parts`) | skip state, merged monotonically (`bridge_mqtt.py:235-278`) |

Slot fields as sent (live, `api/fixtures/live-0.9.29/api_state.json`): `index`, `type`, `color [r,g,b]`, `color_group`, `status`, `sku`, `edit_status`, `icon_type`, `consumables_percent`, `weight`.
- `status == 5` means loaded. It is the only value the code understands. **[?]** Other values need a raw capture (`MQTT_RAW_LOG=1`).
- Box `id -1` is the toolhead unit. The owner's Kobra X reports its 4 slots there (`filament_mode: toolhead`). This contradicts the `ace_direct` docstring, `bridge_ams.py:98-101`.
- `feed_status.type`: 1 = load, 2 = unload, 3 = tip-form. `current_status`: 10 = load done, 11 = unload done.

### 8.3 Commands

| type/action | Topic | data | Wait |
|---|---|---|---|
| `print/start` | slicer | 8.4 | Confirm by state transition, not by reply (8.6) |
| `print/pause`, `print/resume`, `print/stop` | slicer | `{"taskid": "<from print/report>"}` | 5 s, reply informative only |
| `print/update` | **web** | `{"taskid":…,"settings":{"print_speed_mode":N}}`, or `{"settings":{"target_nozzle_temp":N}}`, or `{"settings":{"target_hotbed_temp":N}}`. **One setting per message.** | none |
| `tempature/set` (idle) | **web** | `{"type":0\|1\|2,"target_nozzle_temp":N,"target_hotbed_temp":B}` (0 nozzle, 1 bed, 2 both) | none |
| `multiColorBox/setInfo` | **web** | `{"multi_color_box":[{"id":box,"slots":[{"index":i,"type":"PLA","color":[r,g,b]}]}]}`. Printer must be idle and slot loaded. | none; failure arrives as `multiColorBox/report state=failed`, attributed to this request (8.6) |
| `multiColorBox/feedFilament` | slicer | `{"multi_color_box":[{"id":box,"feed_status":{"slot_index":i,"type":1\|2\|3}}]}` | 5 s |
| `light/control` | slicer | `{"type":3,"status":0\|1,"brightness":0..100}` | none |
| `fan/setSpeed` | slicer | `{"fan_speed_pct":N}` | none |
| `video/startCapture` / `stopCapture` | slicer | null | 8 s / none |
| `file/listLocal` | slicer | `{"page_num":p,"page_size":200,"path":"/"}` | ACK, then `file/report` by action, 8 s |
| `file/deleteBatch` | slicer | `{"root":"local","files":[{"path":"/","filename":"a.gcode"}]}` | ACK, then `file/report`, 8 s |
| `file/fileDetails` | slicer | `{"root":"local","filename":"…"}` | ACK, then `file/report`, 8 s |
| `skip/start` | slicer | `{"objects_skip_parts":[…]}` | 5 s |

Wrong-topic consequences [V]:
- `tempature/set` without `type`, or on the slicer topic, raises a **printer system error** (`bridge_endpoints.py:1715-1720`, `CHANGELOG.md:476-481`).
- `multiColorBox/setInfo` on the slicer topic is ignored and reverted (`bridge_endpoints.py:1505-1508`).

Do not copy the unused helpers in `kobrax_client.py`: `set_temperature` (slicer topic, no `type`), `set_fan` (`fan/set`) and `set_light` (`type: 2`). They contradict the live paths (`kobrax_client.py:701-710`).

Axis moves (`axis/move`, `axis/turnOff`) are **not** in the v1 API (docs/rewrite/scope.md).

### 8.4 `print/start` payload (single builder)

```json
{"taskid":"-1","url":"http://localhost:7125/serve/<printer_filename>","filename":"<printer_filename>","md5":"",
 "filepath":null,"filetype":1,"project_type":1,"filesize":12345,
 "ams_settings":{"use_ams":true,"ams_box_mapping":[
   {"paint_index":0,"ams_index":2,"paint_color":[239,240,241,255],"ams_color":[158,166,180,255],"material_type":"PLA"}]},
 "task_settings":{"auto_leveling":1,"vibration_compensation":0,"flow_calibration":0,"dry_mode":0,
   "ai_settings":{"status":0,"count":0,"type":1},"timelapse":{"status":0,"count":0,"type":64},
   "drying_settings":{"status":0,"target_temp":0,"duration":0,"remain_time":0},
   "model_objects_skip_parts":[]}}
```

Rules [V] `bridge_endpoints.py:1112-1141`, `bridge_ams.py:260-344`:

1. **One builder for every start path.** These are the v2 job print, the Moonraker `/printer/print/start` and nothing else. Upstream has four divergent paths. The WS `printer.print.start` sends only `{filename, use_ams:false}` (`kobrax_moonraker_bridge.py:823-830`).
2. The file must already be on printer storage. Upload it first over HTTP 18910 (8.5). The printer starts from its own storage and reports "unknown error" when the file is missing (`bridge_endpoints.py:861-879`).
3. `ams_box_mapping` is **positional**: entry N is tool TN. Entries are needed for indices `0..max_used_paint`. A gap (an unused tool below the highest used one) gets a placeholder pointing at a **loaded** tray, because the printer rejects entries that point at an empty tray, even for tools it never uses (`bridge_ams.py:273-279`, `tests/test_auto_ams_box_mapping_empty_slot.py`).
4. Map only the tools the G-code uses. Mapping every loaded slot blocks the printer when an unused slot is empty (`bridge_endpoints.py:1159-1175`).
5. `ams_index` = global slot index in `toolhead` and `ace_direct` modes, and `4 + box_id*4 + local` in `ace_hub` (`bridge_ams.py:194-206`). On the owner's printer it is 0..3.
6. `ams_color` and `material_type` come from the **live** slot, not the request (`bridge_ams.py:335-342`).
7. `url` and `md5`: copy the upstream store-print path, which prints today. It sends `url = http://localhost:<port>/serve/<printer_filename>`, which the printer cannot reach, and `md5 = ""` (`bridge_endpoints.py:882-885`). Do not invent a third combination (for example an empty `url`) without a capture. [?] Whether firmware ever fetches `url` can be settled by searching the live log for "Printer downloading file". If it does, a `/serve` route behind auth is needed.
8. `task_settings.auto_leveling` comes from the request or the preference (live value 1). `task_settings.vibration_compensation` comes from the preference `vibration_compensation` (default off, live value 0; upstream `bridge_endpoints.py:1133`). The payload above shows the default.
9. `model_objects_skip_parts`: upstream also sends `skip/start` after printing begins, which suggests the payload field alone is not enough (`bridge_mqtt.py:382-407`). [?]

### 8.5 File upload to the printer (HTTP, not MQTT)

[V] `kobrax_client.py:743-842`:
- The upload URL comes from `info/report data.urls.fileUploadurl` (`http://ip:18910/gcode_upload?s=<token>`). A URL without `?s=` is an error.
- `POST` multipart with fields `filename` and `gcode`. Headers: spoofed Anycubic Slicer Next (`User-Agent: AnycubicSlicerNext/1.3.9.4`, `X-BBL-*`) and `X-File-Length`.
- `Content-Type` and `Content-Length` must be capitalized. In lowercase, firmware 1.2.0.6 answers `{"code":19005,"message":"Parsing form fail"}` and closes the connection before it reads the file. The case of `X-File-Length` does not matter. [V] compared on the printer, 2026-12-23
- A wrong token gets status 401 and code 19000, also before the file is read, so the sender may only see a connection reset. [V] same test
- Timeouts: connect 10 s, no limit on send, read 180 s. Stream the body from disk and never buffer 47 MB in memory (the largest live file is 47 023 682 bytes, `api/fixtures/live-0.9.29/kx_printer-files.json`).
- The response is JSON. A non-success response raises `upload_failed`.

`file/listLocal` is paged. Request pages until a short page arrives. [?] Paging beyond 200 records is untested (files report, open question 4).

### 8.6 Request/reply correlation

[V] `kobrax_client.py:542-564, 582-659`:
- Each request gets a `uuid4` msgid. Upstream also resolves the oldest waiter on `{type}/report` when the reply has no msgid. **Any spontaneous push without a msgid "confirms" a waiting request.**
- **[?] Whether the printer echoes the msgid at all is unverified.** Upstream notes that many replies and pushes carry none (mqtt report §1, §9), and no capture shows an echo for `print/*`, `video/*` or `multiColorBox/*` (README §5). v2 therefore splits the two uses of a reply:
  - **Success never comes from a msgid-less report.** A waiter resolves as success only on a msgid match. Reports without a msgid update state and never resolve a waiter as success. Every user-visible confirmation that matters also has a path that does not need the echo: a print start is confirmed by printer state (api/events.md §6), a capture start by the first decoded frame (openapi `setCameraCapture`), and a slot edit, light or temperature change by the next report that shows it.
  - **A rejection may come from a msgid-less reply** when it can be attributed to exactly one request: a non-success reply or report of the same `type`/`action` that arrives within that request's timeout while it is the only one of that `type`/`action` in flight. A `multiColorBox/report` with `state: "failed"` is attributed to the last `multiColorBox/setInfo` sent within 10 s. With no candidate or several, the reply is logged at WARN and nothing is attributed. Attributed rejections become `printer.error command_rejected` (api/events.md §5).
- File actions (`listLocal`, `deleteBatch`, `fileDetails`) answer with an empty ACK (`code: 0`) and send the real answer later as `file/report`, matched by `action`. v2 uses one waiter **queue** per action. Upstream keeps a single waiter per action, so a second caller overwrites the first.
- `setAutoFeed` and `setDry` reply `code: 0` even on success. They are fire-and-forget.
- **Never wait for a reply inside the inbound dispatch task.** It deadlocks, which is why upstream's post-print delete is fire-and-forget (`bridge_mqtt.py:280-288`). Upstream's camera auto-start does block the reader for 5 s (camera report §7). In tokio, spawn the work.
- Because of the [?] above, the job state machine confirms starts through state transitions (api/events.md §6), and `pause`, `resume` and `stop` replies are informative only (8.3).

### 8.7 Bridge-initiated side effects

Each of these is behind a preference, and each is off in dev and tests:

| Side effect | Trigger | Upstream |
|---|---|---|
| `feedFilament type=3` (tip forming) | 2 s after `current_status` 10/11 | `bridge_ams.py:424-441` |
| `video/startCapture` | print starts and `camera_on_print` is set | `bridge_mqtt.py:54-69,186-200` (duplicated in UI) |
| `file/deleteBatch` | clean `finished` of a job with a stored file and `delete_printer_file_after_print` set | `bridge_mqtt.py:100-107` |

## 9. Camera

The source URL is `info/report data.urls.rtspUrl`. Despite the name it is HTTP-FLV, and its token rotates on printer reboot. An empty value never clears the stored URL. The pipeline is reset only when both the old and new URLs are non-empty and different (`camera.py:88-98`, `tests/test_camera_cache_url_rotation.py`).

v2 design. It removes the races upstream fixed by hand (R1-R8, camera report §6):
- **One camera actor** owns the URL, the ffmpeg child and the subscribers. URL changes reach it over a channel from the state owner.
- **One printer connection**, with one ffmpeg and two outputs: full-resolution JPEG at 2 fps (snapshot) and MJPEG at 640 px and 15 fps (stream). Upstream opens 3 connections. `/h264` is dropped (Obico is out of scope).
- Input flags: `-fflags nobuffer -flags low_delay -timeout 10000000`. For HTTP-FLV add `-use_wallclock_as_timestamps 1 -probesize 500000 -analyzeduration 500000` (issue 90: PTS jumps stall output after 15-30 min). For `rtsp://` use `-probesize 32 -analyzeduration 0 -rtsp_transport tcp`. Pin ffmpeg in Nix and confirm `-timeout` semantics for that version.
- The child is held only by the actor, spawned with `kill_on_drop(true)`, and always reaped. stderr is drained continuously into the log, rate-limited.
- Backoff: 3 s after a spawn failure, 2 s after a clean exit, `min(2·2^n, 60)` s after a failed exit. Upstream caps at 300 s, which is why it has a reset button. `reset` cancels a sleeping backoff immediately.
- Fanout: `watch` for the latest JPEG, `broadcast` for MJPEG frames (lagging subscribers drop frames and never block the producer).
- Idle stop: stop ffmpeg 60 s after the last subscriber and the last snapshot request.
- Staleness is explicit. A snapshot older than `max_age_ms` returns 503. The cached frame is cleared on reset or URL rotation.
- [?] Whether the FLV endpoint serves frames without a prior `video/startCapture`, and whether `rtspUrl` disappears when capture is off. `startCapture` is a printer side effect, so checking this needs the owner's approval.
