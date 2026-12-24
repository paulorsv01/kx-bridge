# How KX-Bridge is built

KX-Bridge runs on a home server and controls one Anycubic Kobra X on the same network. It is one Rust program with a web interface, and it speaks the printer's own protocol, so neither Anycubic's cloud nor its app is involved. An optional Cloudflare Worker, the MCP server, opens it to assistants and to browsers outside the home.

## 1. Parts

```
 at home:  browser, OrcaSlicer ─────────────▶ :7125 ─┐
                                                     ├─▶ kx-bridge ──MQTT, HTTP, camera──▶ Kobra X
 outside:  browser ───▶ MCP server ──tunnel─▶ :7125 ─┤       │
           assistant ─▶ (Cloudflare ─tunnel─▶ :7126 ─┘       ├─▶ OrcaSlicer CLI
                         Worker)                             ├─▶ ffmpeg
                                                             └─▶ SQLite and files
```

- **The bridge** is a Rust workspace (tokio, axum, rusqlite). [`rust/README.md`](../rust/README.md) has the crates, their boundaries and which one owns each fact.
- **The interface** is React and Tailwind in [`ui/`](../ui), built into one HTML file that the bridge serves at `/`. OrcaSlicer's Device tab shows the same page. State arrives by Server-Sent Events (`/api/v2/stream`).
- **The MCP server** is a Cloudflare Worker in [`mcp/`](../mcp/README.md). It gives assistants their tools, and serves the interface to a browser outside the home, both behind the owner's sign-in. It reaches the bridge through two Workers VPC services over a Cloudflare Tunnel, and the bridge has no public address. It is optional.
- **Data** is in one directory: the SQLite database `kx-core.db` (jobs, events, preferences, filament profiles), the stored `files/`, and `staging/` and `work/` for uploads and slices in progress.

| Document | What it defines |
|---|---|
| [`api/openapi.yaml`](../api/openapi.yaml) | The HTTP API, `/api/v2`. `x-surface` says which listener serves each operation. |
| [`api/events.md`](../api/events.md), [`api/schemas/`](../api/schemas) | The event log: cursors, what produces an event, and the JSON schemas |
| [`api/moonraker-compat.md`](../api/moonraker-compat.md) | What OrcaSlicer calls, and what it needs back |
| [`protocol.md`](protocol.md) | How the printer talks: MQTT, credentials, upload, camera |
| [`jobs.md`](jobs.md) | A job from file to finished print: states, confirmation, slots, slicing, recovery |
| [`deploy.md`](deploy.md) | How to put all of it on the air, step by step |
| [`update.md`](update.md) | Releases, the update check and how a version reaches a server |

## 2. Rules of the product

- **A person confirms every print.** "Send to printer" only uploads. Printing needs an explicit request and a confirmation that the bed is clear and the plate is in place ([jobs.md §3](jobs.md#3-send-vs-print-and-the-confirmation-rule)).
- **Filament is named by material and colour, not by slot.** The bridge finds the slot. When more than one fits, it says so and does not guess ([jobs.md §4](jobs.md#4-slot-mapping-by-material-and-colour)).
- **The default process preset is "Balanced Fast 0.20 @Kobra X".** The others are Quality 0.12, Quality Fast 0.12, Optimal Fast 0.16, Balanced 0.20 and Fast 0.28.
- **The bridge never updates itself.** It only says that a new version exists.
- **Out of scope:** more than one printer, Spoolman, Obico, OctoPrint, plugins, moving the axes, the dryer of an ACE unit, and builds for Windows or ARM. The interface is in English only.

## 3. How the state stays true

- **The printer's reports are the only source of the printer's state.** A control request publishes a command and answers 202. The state changes when the printer reports it, so a refusal is visible instead of hidden behind a hopeful interface. The light is the one value that also shows what was requested, apart from what was reported.
- **One job row owns each print**, including prints that started on the printer's screen. A restart or a lost connection settles that row against what the printer says ([jobs.md §6](jobs.md#6-reconciliation-restart-and-link-recovery)).
- **Events come from changes of a job or an error**, not from messages. The printer is asked every 3 s and repeats itself, so an event per message would be mostly duplicates. The job change and its event are written in one transaction.
- **A print start is confirmed by the printer's state**, never by the reply to the command, because nobody knows whether the replies carry the id of the request ([protocol.md §8.6](protocol.md#86-requests-and-replies)).
- **Stored files are addressed by their SHA-256**, so the same file is stored once and two files with one name do not collide.
- **An old camera picture is an error**, never shown as current.

## 4. Decisions

The code and the other documents cite these numbers.

| # | Decision | Why |
|---|---|---|
| C1 | The connection (`link`) is separate from the phase of the print (`PrinterPhase`) | A printer that is offline and a print that failed are different things |
| C5 | One function starts prints and one builder writes `print/start`. An upload from OrcaSlicer never starts a print; only `/printer/print/start` does. | OrcaSlicer sends the upload and the start apart, and starting on both would print twice |
| C9 | No credential, camera address or camera token in any API response, and no `Access-Control-Allow-Origin: *` | The camera address contains its token, and any page in the browser could read an open API |
| C10 | Preferences live in SQLite and change through the API, at once. The connection to the printer comes from the configuration file and is read-only. | Changing a preference must not restart the bridge or touch its connection |
| D1 | Two listeners with one token each. `:7125` serves the interface, OrcaSlicer and the whole API. `127.0.0.1:7126` serves only the MCP's operations and is the only port the MCP server's tools use. The token of one is refused by the other. | The assistant can do less than the owner, even if its token leaks |
| D2 | rustls, with the printer's self-signed certificate pinned on first use | No CA can vouch for the printer. It negotiates TLS 1.3, so OpenSSL's legacy settings are not needed. |
| D3 | Files on the printer are called `<name>-<first 8 of the SHA-256>.gcode`. The preference `printer_filename_style` can keep the original name. | Two files never overwrite each other, and the name stays readable on the printer's screen |
| D4 | Models with several materials are sliced on the server, with up to four. A job may carry a scene (objects, parts, paint, settings), which the bridge writes as an OrcaSlicer project. | The OrcaSlicer CLI refuses filament ids with a 3MF, and reads them from a project |
| D5 | Skipping objects during a print is not supported. `skip_objects` exists in the schema, and a list that is not empty gets 422. | The printer needs a second command after the print starts, and reports the skipped list unreliably ([protocol.md §8.3](protocol.md#83-commands)) |
| D6 | A click on Print in OrcaSlicer counts as the confirmation (`orca_click`). The interface and the MCP always ask. | A person is at the slicer, and OrcaSlicer has no way to show a question from the bridge |
| D7 | `.gcode.3mf` is refused with 415 and a readable message | OrcaSlicer sends plain `.gcode` to this kind of printer by default |
| D13 | Camera snapshots have the full resolution, from the same ffmpeg and connection as the stream | Looking at the bed needs detail, and the printer gets one connection |

**More about access:**
- Each token has 32 characters or more. Clients send it as `Authorization: Bearer` or `X-Api-Key`, which is what OrcaSlicer uses.
- Browsers cannot send headers for images and event streams. Those get a token in the address, which is valid for 5 minutes and for one purpose, and ends with the process.

**OrcaSlicer:**
- Filament sync only works with "Use printer agents" on in OrcaSlicer's preferences. Uploading and printing work without it.
- OrcaSlicer 2.5 drops the port of a saved Moonraker printer, so enter the address with the port, `<server>:7125`.

## 5. Facts to verify

Nobody has confirmed these on the printer or in the application. The bridge is written so that it works either way. Most of them need a capture of the printer's raw MQTT messages, which the bridge does not record.

| Fact | How to check | What depends on it |
|---|---|---|
| Does the printer accept a second MQTT session? | Connect a second client. **It may drop the bridge's session.** | Whether two clients can ever run ([protocol.md §4](protocol.md#4-mqtt-session)) |
| Do replies carry the `msgid` of the request? Do ACKs have a `state`? What does `failed` carry? | A capture during a print | Until then, a reply without a `msgid` is never a success ([protocol.md §8.6](protocol.md#86-requests-and-replies)) |
| Does `light/report` follow `light/control`? | A capture while the light is switched | Until then the interface shows the requested light apart from the reported one |
| Slot status values other than 5 | A capture with an empty slot, and while a tag is read | The bridge reads 4 as empty and the others as unknown |
| Does the camera send frames without `video/startCapture`? | Start and stop the capture. **This changes the printer's state.** | Whether a snapshot for the MCP must turn the camera on first |
| Does `busy` appear during a print without a `project.state`? | A capture during a print | The bridge ignores it during a print |
| Does the printer ever fetch the `url` of `print/start`? | Watch for a request from the printer | The bridge would have to serve the file ([protocol.md §8.4](protocol.md#84-printstart-payload)) |
| Does `file/listLocal` page beyond 200 records? | A printer with more than 200 files | The list of files on the printer |
| Which Chromium does OrcaSlicer's Device tab use? | Open a page there that shows `navigator.userAgent` | The interface needs Chromium 111, the oldest that Tailwind 4 supports |
