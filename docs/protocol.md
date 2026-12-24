# Kobra X LAN protocol

How the Anycubic Kobra X talks on the local network, and how the bridge uses it: MQTT over mutual TLS, the printer's HTTP API on port 18910 (credentials and file upload) and the camera stream. The code is in [`rust/crates/kx-proto`](../rust/crates/kx-proto). The meaning of the messages for the printer's state and for jobs is in [`rust/crates/kx-core`](../rust/crates/kx-core).

Anycubic publishes no documentation for this protocol. The marks say how sure each fact is:
- **[V]** verified: observed on a printer, or sent and read by a client that works with it. A date means that it was checked on this printer, which runs firmware 1.2.0.6.
- **[I]** inferred, not verified.
- **[?]** open, needs a check on the printer.

> **Safety rule.** Development and tests never contact a real printer. Tests run against `kx-fake-printer`, which plays the MQTT broker and the HTTP API on loopback. A check on the real printer is a separate, explicit task.

## 1. Endpoints

| What | Value | |
|---|---|---|
| MQTT broker | the printer itself, port 9883 | [V] |
| Address family | IPv4 only | [V] |
| HTTP API (credentials, upload) | port 18910 | [V] |
| Camera | `http://<printer>:18088/live/<token>` (HTTP-FLV), from `info/report data.urls.rtspUrl` | [V] |
| Mode id | `20030` = Kobra X | [V] |
| Prerequisite | "Enable LAN mode" in the printer's settings | [V] |

## 2. TLS

- **Mutual TLS.** The printer asks for the client certificate of Anycubic Slicer: CN=AnycubicSlicer, O=Anycubic, issuer "AC Root CA", valid from 2023-07-20 to 2123-07-21. Every installation of the slicer has the same one. [V]
- **The client certificate and its key are not in git.** They belong to Anycubic. The bridge loads them from the paths in its configuration.
- **The printer negotiates TLS 1.3** with `TLS13_AES_256_GCM_SHA384`, so the bridge uses rustls and needs no legacy OpenSSL settings. [V] 2026-12-23
- **The printer's certificate is self-signed** (`O=AnyCubic`), so no CA can vouch for it, and the bridge checks no host name. [V] It pins the SHA-256 of the certificate instead:
  - Without `printer.certificate_fingerprint` in the configuration, the bridge remembers the first certificate it sees, in `<data_dir>/printer-certificate.sha256`.
  - A different certificate is refused. So is a damaged pin file: the bridge does not pin again by itself.
  - The signature of the handshake is still checked, so the printer must hold the key of the pinned certificate.
- [?] `/ctrl` also returns `devicecrt` and `devicepk` (section 3). Whether they could replace the shared client certificate is unknown. The bridge does not use them.

## 3. Credentials (HTTP 18910)

[V]

1. `GET http://<printer>:18910/info` returns JSON with a `token`.
2. `nonce` is 6 random alphanumeric characters, `ts` is the time in epoch ms, and `sign = md5_hex( md5_hex(token[0:16]) + ts + nonce )`.
3. `POST http://<printer>:18910/ctrl?ts=..&nonce=..&sign=..&did=random` returns `{"data": {"info": <base64>, "token": <iv>}}`.
4. Decrypt `info` with AES-CBC and PKCS7 padding. The key is the text `token[16:32]` from `/info`, 16 bytes, so this is AES-128. The IV is the text of `data.token`.
5. The plaintext is JSON with `ip`, `username`, `password`, `deviceId` (32 hex characters), `modeId` (a number or a string), `modelName`, `broker`, `devicecrt` and `devicepk`. It may carry `error` instead.

Each request has a timeout of 10 s.

The bridge fetches the credentials before its first connection, unless the configuration has the user name, the password and the device id. If the printer refuses them (CONNACK 5 "not authorized", or 4 "bad user name or password"), the bridge fetches them again once. After that the link reports `credentials_rejected`.

Credentials stay in memory, and no API returns them.

[I] `/info` needs no authentication, so anyone on the network can read the MQTT credentials. This comes from the firmware, and the bridge cannot fix it.

## 4. MQTT session

| Parameter | Value |
|---|---|
| Protocol | MQTT 3.1.1 [V] |
| Flags | user name, password, clean session [V] |
| Client id | `kx_bridge_rs`, fixed |
| Keepalive | 60 s declared. PINGREQ after 5 s without a byte from the printer. |
| Dead session | 15 s without a single byte from the printer. The answers to the status poll arrive every 3 s, so this does not depend on PINGRESP. |
| QoS | 0 for subscribe and publish, no retain [V] |
| Payload | compact JSON [V] |
| Largest packet | 8 MiB |

[?] **One session at a time.** The printer may accept only one session, and a second one may displace the first. Nobody has checked this, so **never run two bridges against the printer**.

## 5. Connection supervisor

One task owns the connection:

```
Connecting ──CONNACK ok──▶ Online ──I/O error / 15 s of silence──▶ Backoff ──timer──▶ Connecting
    │                                                                 ▲
    └──refused, unreachable or TLS failure────────────────────────────┘
```

- **Timeouts:** TCP 5 s, TLS 5 s, CONNACK 3 s.
- **Backoff:** 2, 4, 8, then 10 s, forever, so a printer that was just switched on is back within seconds. It starts over only after a session of 30 s or more, so a printer that drops each session at once is not hammered. The first 5 failures are logged as warnings and the later ones at debug level.
- **Socket options:** `SO_KEEPALIVE` with idle 5 s, interval 3 s and 3 probes, and on Linux `TCP_USER_TIMEOUT` 15 s. Keepalive alone does not notice an unplugged printer: with data in flight, the kernel falls back to `tcp_retries2`, which takes 13 to 30 minutes or more. [V] by unplugging a printer
- **Subscription:** again after every connect.
- **Link state:** `connecting`, `online` or `offline`, with the reason `unreachable`, `tls_failed`, `credentials_rejected` or `session_dropped`. `connection_lost` is raised after 15 s outside `online` ([events.md §5](../api/events.md)).
- **Publishing while offline fails at once.** It never blocks the caller.

## 6. Topics and envelope

| Direction | Topic | Use |
|---|---|---|
| Request/reply ("slicer") | `anycubic/anycubicCloud/v1/slicer/printer/{mode_id}/{device_id}/{type}` | queries and most commands |
| Fire-and-forget ("web") | `anycubic/anycubicCloud/v1/web/printer/{mode_id}/{device_id}/{type}` | changes the printer accepts **only** here (section 8.3) |
| Subscribe | `anycubic/anycubicCloud/v1/printer/public/{mode_id}/{device_id}/#` | every message from the printer |

The last two segments of the topic say what an incoming message is, for example `print/report`. [V]

Outgoing envelope [V]:

```json
{"type":"print","action":"pause","msgid":"<uuid4>","timestamp":1734900000000,"data":{"taskid":"123"}}
```

Incoming fields: `type`, `action`, `msgid` (optional), `timestamp`, `code`, `state`, `msg` and `data` (object, list or null). `code` 200 is success and 0 is a plain ACK. Any other code, for example 10112, or `state: "failed"` is a failure.

Fields can be missing or change type: integers arrive as floats or strings, and `taskid` as a string or a number. A `taskid` of `""`, `"0"` or `"-1"` means that the task has no id. That is so when nothing prints, and also during a print the bridge started (seen on firmware 1.2.0.6, which of the three was not recorded). A payload that is not a JSON object is logged and dropped.

## 7. State mapping (`PrinterPhase`)

The raw state comes from the top-level `state` of `print/report`, or from `data.project.state` of `info/report`. The device state, `data.state` of `info/report` (`busy` or `free`), counts only when `project.state` is absent, because it would hide `paused`.

| Raw state | PrinterPhase | Moonraker `print_stats.state` |
|---|---|---|
| `free` | idle | standby |
| `busy` | busy | standby |
| `preheating`, `auto_leveling`, `checking`, `init` | preparing | printing |
| `updated` | keeps the phase during a print, otherwise preparing | that of the phase |
| Firmware 2.0.x: `nozzle_heating`, `nozzle_cooling`, `nozzle_wiping`, `nozzle_purging`, `hotbed_heating`, `z_offset_calibrating`, `frequency_sweeping`, `extfilbox_filament_feeding`, `hotbed_cooling_off` | preparing | printing |
| `printing` | printing | printing |
| `pausing` | pausing | paused |
| `paused`, `pause` | paused | paused |
| `resuming` | resuming | printing |
| `resumed` | printing | printing |
| `stopping` | stopping | printing |
| `finished` | finished | complete |
| `stoped` (sic), `canceled` | cancelled | standby, because OrcaSlicer shows `cancelled` as a failure |
| `failed` | failed | error |
| any other string | keeps the previous phase, with one warning per value | that of the phase |
| no report yet | unknown | standby |

While the link is `offline`, Moonraker clients get `error`.

Notes:
- `busy` is a flag of the device, not proof of a print, so it has its own phase and jobs ignore it. During a print, `busy` without a `project.state` is ignored. **[?]** Whether the printer ever sends that needs a capture.
- `updated` says that a setting changed, such as the target temperature after the first layer. Firmware 1.2.0.6 sends it for about 3 s between two `printing` reports. [V] 2026-12-23
- The firmware 2.0.x states were observed on another printer, with firmware 2.0.2.2. [V]
- Progress and layer do not move while the phase is `preparing`, because the printer sends the progress of each step, which would make them jump.
- `print_time` and `remain_time` are in **minutes**, and `progress` is in **percent**.
- The printer reports no Z position. The bridge estimates it from the layer: first layer height + (layer - 1) × layer height.

## 8. Message catalogue

### 8.1 Queries (slicer topic)

| type/action | data | Reply | When |
|---|---|---|---|
| `info/query` | null | `info/report` | every 3 s |
| `multiColorBox/getInfo` | null | `multiColorBox/report` | every 3 s |
| `print/query` | null | `print/report` | every 3 s while a job is on the printer. That includes a paused job, so that the reason of the pause is not missed. |

The interval is fixed. Nothing waits for these replies: they update the state like any other report.

`skip/query_obj` (data null, reply `skip/report`) also exists. The bridge does not use it.

`info/report` [V]:

```json
{"data": {"printerName": "...", "version": "1.2.0.6", "state": "free|busy",
  "project": {"state": "printing", "filename": "x.gcode", "progress": 42, "print_time": 10, "remain_time": 5,
              "curr_layer": 20, "total_layers": 100},
  "temp": {"curr_nozzle_temp": 215.3, "target_nozzle_temp": 220, "curr_hotbed_temp": 59.8, "target_hotbed_temp": 60},
  "urls": {"fileUploadurl": "http://<ip>:18910/gcode_upload?s=<token>", "rtspUrl": "http://<ip>:18088/live/<token>"},
  "fan_speed_pct": 0, "print_speed_mode": 2}}
```

`print_speed_mode` is 1 quiet, 2 normal or 3 sport. The report has no field for the light.

### 8.2 Reports

| Topic | Shape | Used for |
|---|---|---|
| `info/report` | section 8.1 | name, firmware, phase, temperatures, URLs, fan, speed |
| `print/report` | top-level `state`, `code`, `msg`; `data.{filename, progress, print_time, remain_time, curr_layer, total_layers, taskid, supplies_usage, settings.print_speed_mode}` | phase, progress, task, reason of a pause |
| `tempature/report` (sic) | `data.{curr,target}_{nozzle,hotbed}_temp` | temperatures |
| `multiColorBox/report` | `data.multi_color_box[] {id, loaded_slot, auto_feed, feed_status{current_status, slot_index, type}, drying_status, slots[]}` | slots, active slot, feeding |
| `light/report` | `data.{status, brightness}` | light |
| `file/report` | `action`, `code` or `state`, `data` | answers to file actions (section 8.6) |
| `buried/report` | `action:"PrintStart"`, `data.{task_name, gcode_size, estimate_duration (s), total_layers, storage_total (MB), storage_used (MB)}`, once per print start | storage, evidence that a print started |
| `skip/report` | `data.objects_skip_parts` (or `skipped`, `skipped_parts`) | not used, see section 8.3 |

Other topics are only logged, at debug level.

**A failed `multiColorBox/report`** has `state: "failed"` and a **list** in `data`. It is the printer refusing a `multiColorBox/setInfo` (code 10501), not a broken unit. [V]

**Slots** have `index`, `type`, `color [r,g,b]`, `color_group`, `status`, `sku`, `edit_status`, `icon_type`, `consumables_percent` and `weight`. [V]
- `status` 5 means loaded. [V] The bridge reads 4 as empty and any other value as unknown. **[?]** These other values need a raw capture.
- `multi_color_box` with `id` -1 is the unit at the toolhead. This printer reports its four slots there. [V]
- An `id` of 0 or more is an ACE unit, which this printer does not have. `filament.mode` is `toolhead` for the toolhead unit alone, `ace_direct` for ACE units alone and `ace_hub` for both.
- `feed_status.type` is 1 load, 2 unload or 3 form the tip. `current_status` is 10 when a load ended, 11 when an unload ended and -1 when nothing is feeding. [V]
- When the printer swaps filaments, it reports the target slot at once, while the previous one is still being pulled back. [V]

**Storage records** from `listLocal` have `filename`, `size`, `timestamp` (ms) and `is_dir`.

### 8.3 Commands

| type/action | Topic | data | Wait |
|---|---|---|---|
| `print/start` | slicer | section 8.4 | none: the printer's state confirms it (section 8.6) |
| `print/pause`, `print/resume`, `print/stop` | slicer | `{"taskid": "<from print/report>"}` | 5 s, only to learn of a refusal |
| `print/update` | **web** | `{"taskid":…,"settings":{"print_speed_mode":N}}`, `{"taskid":…,"settings":{"target_nozzle_temp":N}}` or `{"taskid":…,"settings":{"target_hotbed_temp":N}}`. **One setting per message.** | none |
| `tempature/set`, when not printing | **web** | `{"type":0\|1\|2,"target_nozzle_temp":N,"target_hotbed_temp":B}`: type 0 nozzle, 1 bed, 2 both. Both targets are always present, and the unused one is 0, as Anycubic Slicer Next sends it. | none |
| `multiColorBox/setInfo` | **web** | `{"multi_color_box":[{"id":box,"slots":[{"index":i,"type":"PLA","color":[r,g,b]}]}]}`. The printer must be idle and the slot loaded. | none; a refusal arrives as a failed `multiColorBox/report` |
| `multiColorBox/feedFilament` | slicer | `{"multi_color_box":[{"id":box,"feed_status":{"slot_index":i,"type":1\|2\|3}}]}` | 5 s |
| `light/control` | slicer | `{"type":3,"status":0\|1,"brightness":0..100}` | none |
| `fan/setSpeed` | slicer | `{"fan_speed_pct":N}` | none |
| `video/startCapture`, `video/stopCapture` | slicer | null | 8 s, none |
| `file/listLocal` | slicer | `{"page_num":p,"page_size":200,"path":"/"}` | ACK, then `file/report`, 8 s |
| `file/deleteBatch` | slicer | `{"root":"local","files":[{"path":"/","filename":"a.gcode"}]}` | ACK, then `file/report`, 8 s |

**The wrong topic has consequences** [V]:
- `tempature/set` without `type`, or on the slicer topic, raises a **system error on the printer**.
- `multiColorBox/setInfo` on the slicer topic is ignored, and the printer reverts the change.

**[?]** Whether `light/report` follows `light/control` is unverified. The API therefore shows the requested light apart from the reported one.

Commands that exist and that the bridge does not send, all on the slicer topic [V]:

| type/action | data | What is known |
|---|---|---|
| `file/fileDetails` | `{"root":"local","filename":"…"}` | ACK, then `file/report` with `file_details` |
| `skip/start` | `{"objects_skip_parts":[…]}` | Lost if it is sent before the printer is printing. The printer always reports the skipped list, but it can be empty or partial during a print, so a client must only add to what it knows. |
| `axis/move` | `{"axis":…,"move_type":…,"distance":…}` | Axis: 1 = Y, 2 = X, 3 = Z, 4 = all. Move type: 0 = negative, 1 = positive, 2 = home (distance 0). Distance in mm. Homing all axes takes 4-15 s. |
| `axis/turnOff` | null | releases the axes |
| `multiColorBox/setAutoFeed`, `multiColorBox/setDry` | `{"multi_color_box":[{"id":<box>,"auto_feed":0\|1}]}`, `{"multi_color_box":[{"id":<box>,"drying_status":{…}}]}` | They reply `code: 0` even on success. Drying times are in minutes, but some firmware reports seconds: a value above 1440 can only be seconds. |

### 8.4 `print/start` payload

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

Rules [V]:

1. **One builder for every start**, whether it comes from the API or from OrcaSlicer.
2. **The file must already be on the printer's storage** (section 8.5). The printer starts from there and reports "unknown error" when the file is missing.
3. **`ams_box_mapping` is positional**: entry N is tool TN, and it needs an entry for every index up to the highest used one. An unused tool in between gets the slot of the highest used tool, in white. It must point at a **loaded** slot, because the printer refuses a mapping to an empty one even for a tool the file never uses.
4. **Map only the tools the G-code uses.** Mapping every slot blocks the print when an unused slot is empty.
5. `ams_index` is the slot index, 0 to 3 on this printer. With an ACE unit behind the toolhead unit (`ace_hub`) it is `4 + box_id*4 + slot`. The bridge does not implement that.
6. `ams_color` and `material_type` come from the **current** slot, not from the request.
7. `url` points at a path that does not exist, and `md5` is empty. The printer cannot reach `localhost` on another machine, and it prints with exactly this combination. Do not send another one, such as an empty `url`, without a capture that shows it working. [?] Whether some firmware ever fetches `url` is unknown. If it does, the bridge would need to serve the file.
8. `auto_leveling` comes from the request, or from the preference, which is on by default. `vibration_compensation` comes from its preference, off by default.
9. `model_objects_skip_parts` is always empty. [?] The field alone may not be enough to skip an object: a working client also sends `skip/start` once the print runs.

### 8.5 File upload (HTTP)

[V] unless marked:
- The token comes from `info/report data.urls.fileUploadurl`, `http://<ip>:18910/gcode_upload?s=<token>`. A URL without `?s=` is an error. The bridge sends to the configured address, not to the one in the URL.
- `POST` multipart, with the fields `filename` and `gcode` (`application/octet-stream`). File names are raw UTF-8.
- The headers are those of Anycubic Slicer Next: `User-Agent: AnycubicSlicerNext/1.3.9.4`, the `X-BBL-*` set (client name, type and version, a random device id, language, OS type and version), `X-File-Length` and `Connection: close`.
- **`Content-Type` and `Content-Length` must be capitalized.** In lowercase, firmware 1.2.0.6 answers `{"code":19005,"message":"Parsing form fail"}` and closes the connection before it reads the file. The case of `X-File-Length` does not matter. [V] compared on the printer, 2026-12-23
- A wrong token gets status 401 and code 19000, also before the file is read, so the sender may only see a connection reset. [V] same test
- The upload fails after 180 s without progress. There is no limit on the total time. The connect timeout is 10 s.
- The body is streamed from disk. The largest file seen on the printer has 47 023 682 bytes.
- It succeeded when the status is 2xx and the JSON has no `code`, or `code` 0 or 200. Anything else raises `upload_failed`.
- The bridge sends one file at a time.

`file/listLocal` is paged, with 200 records per page. The bridge stops at a page that is short or has nothing new, and after 50 pages. [?] Paging beyond 200 records is untested.

### 8.6 Requests and replies

Each request has a `uuid4` as `msgid`. **[?] Whether the printer echoes it is unverified.** Many replies and pushes carry none, and no capture shows an echo for `print/*`, `video/*` or `multiColorBox/*`. If any report without a msgid could answer a request, a spontaneous push would confirm it. So the two uses of a reply have different rules:

- **Success needs a matching msgid.** A report without one updates the state and confirms nothing. Every confirmation that matters also has a way that needs no echo: the printer's state confirms a print start ([events.md §6](../api/events.md)), the first decoded frame confirms a capture start, and the next report shows a slot, light or temperature change.
- **A refusal may come without a msgid** when only one request fits: a failure of the same `type` and `action`, within that request's window, while no other of that kind is in flight. The window is the wait in section 8.3, and 15 s for `print/start`. Commands without a wait are left out: only a failure with their msgid, within 10 s, belongs to them. A failed `multiColorBox/report` belongs to the last `setInfo` sent within 10 s. With more than one candidate, the reply is logged as a warning and belongs to nobody. With none, it is read as an ordinary report, except a failed `multiColorBox/report`, which is logged and dropped. Attributed refusals become `printer.error command_rejected` ([events.md §5](../api/events.md)).

Other rules:
- **File actions** answer with an empty ACK (`code: 0`) and send the real answer later as `file/report`, matched by `action`. They run one at a time, so that two answers cannot be confused. They are known to fail with code 10112.
- **`pause`, `resume` and `stop`** change a job only when the printer reports the new state. Their replies only tell of a refusal.
- **The task that reads messages never waits for a reply.** It would wait for itself.

### 8.7 Commands the bridge sends by itself

Each one has a preference:

| Command | When | Preference |
|---|---|---|
| `feedFilament` type 3 (form the tip) | 2 s after a load or unload ends (`current_status` 10 or 11), when no job is active | `tip_forming_after_feed`, on by default |
| `video/startCapture` | a print starts | `camera_on_print`, off by default |
| `file/deleteBatch` | a job completes and its G-code is stored in the bridge | `delete_printer_file_after_print`, off by default |

## 9. Camera

The source is `info/report data.urls.rtspUrl`. Despite the name it is HTTP-FLV. Its token changes when the printer restarts. [V] An empty value keeps the known URL. A different one restarts the pipeline.

- **One task owns the camera**: the URL, the ffmpeg process and the viewers.
- **One connection to the printer.** One ffmpeg has two outputs: JPEG at full resolution and 2 fps for snapshots, and MJPEG at 640 px and 15 fps for the stream.
- **Input flags:** `-fflags nobuffer -flags low_delay -timeout 10000000`.
  - The timeout is 10 s, in microseconds. Without it ffmpeg waits forever, because a printer that restarted leaves the connection open and silent.
  - HTTP-FLV adds `-use_wallclock_as_timestamps 1 -probesize 500000 -analyzeduration 500000`. Jumps in the stream's timestamps stall the output after 15 to 30 minutes without the wall clock. [V]
  - An `rtsp://` URL gets `-probesize 32 -analyzeduration 0 -rtsp_transport tcp`.
- **ffmpeg's errors** are read all the time and logged without the URL, which holds the token.
- **Backoff:** 3 s after a failure to start ffmpeg, 2 s after a clean exit, and 4, 8, 16, 32, then 60 s after failed exits. New frames, a reset or a new URL clear it, and a reset does not wait for it to end.
- **Slow viewers lose frames** and never delay the others. The stream buffers 8 frames.
- **ffmpeg stops** 60 s after the last viewer and the last snapshot.
- **A stale picture is an error.** The first frame may take 5 s, and a snapshot older than `max_age_ms` answers 503. A reset or a new URL drops the stored frame.

[?] Whether the printer sends frames without an earlier `video/startCapture`, and whether `rtspUrl` disappears while capture is off. Checking this changes the printer's state, so it needs the owner's approval.
