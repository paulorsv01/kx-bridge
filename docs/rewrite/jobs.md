# Jobs: lifecycle, confirmation, slot mapping

A **job** is the single unit of work behind every print. It ties together:
- a stored file;
- an optional slice;
- a slot mapping;
- the human confirmation;
- the printer's task.

The MCP tools, the UI and OrcaSlicer all create and drive jobs through the same functions. The job row is the only owner of "what is printing and why", and `print.job` events are written from its transitions (api/events.md §4).

Why this is new: upstream has no job concept before the printer starts. History rows open only when `print/report` says `printing` and the file is in the store, and `failed` never closes a row (state report §4.4, files report §6). The live history even shows a phantom `printing` row (`api/fixtures/live-0.9.29/server_history_list_limit_5.json`, job `dc9f41e6…`, `end_time: null` while the printer is in standby).

## 1. Statuses

| Status | Meaning | Terminal |
|---|---|---|
| `slicing` | Server-side slicer running on a model file | |
| `slice_failed` | Slicer exited non-zero or produced no G-code | yes |
| `ready` | G-code available with time, grams, preview and mapping; waiting for a decision | |
| `sending` | Uploading the G-code to printer storage, for a send, or before a print when the job has a `confirmation` | |
| `sent` | On printer storage, not printing | |
| `starting` | Confirmed by a human; `print/start` published; waiting for evidence that the printer took it (api/events.md §6) | |
| `preparing` | Printer in a preparation phase (heating, levelling, purging, …) | |
| `printing` | Printing | |
| `paused` | Paused, by the user or by the printer (with a reason) | |
| `completed` | Printer reported `finished` | yes |
| `cancelled` | Printer reported `stoped`/`canceled` | yes |
| `failed` | Printer reported `failed`, or the start was rejected or unconfirmed | yes |
| `lost` | The bridge lost track (restart, or a different task appeared); outcome unknown | yes |
| `discarded` | Abandoned before printing | yes |

## 2. Transitions

```
                 ┌──────────── discard ─────────────┐
  create(model)  │                                   ▼
 ────────────▶ slicing ──ok──▶ ready ──send──▶ sending ──ok──▶ sent ──discard──▶ discarded
                 │              │   ▲              │ │            │
               error            │   └──upload fail─┘ │            │
                 ▼              │                    │            │
            slice_failed        └──print(confirmed)──┤◀───────────┤ print(confirmed), file missing on printer
  create(gcode) ──────────▶ ready                    │            │
                         print(confirmed), on printer│            │ print(confirmed), on printer
                                                     ▼            ▼
                                                  starting ──timeout/rejected──▶ failed
                                                     │
                     ┌───────────────────────────────┼──────────────────────────────┐
                     ▼                               ▼                              ▼
                 preparing ──────────────────────▶ printing ◀──resume──▶ paused     completed | cancelled | failed
                     │                               │                     │        (first evidence already terminal)
                     └───────────────┬───────────────┴─────────────────────┘
                                     ▼
                       completed | cancelled | failed
  any of starting/preparing/printing/paused ──reconcile──▶ lost
  observed print (no owner) ──────────▶ preparing | printing | paused   (origin printer)
```

The diagram is a sketch. This table is the **only** list of transitions. `api/events.md` §4 writes one `print.job` event per row taken and does not repeat it. Anything else is rejected with `409 invalid_transition`:

| From | To | Trigger |
|---|---|---|
| ∅ | `slicing` | `POST /jobs` with a model file |
| ∅ | `ready` | `POST /jobs` with a G-code file |
| ∅ | `sent` | OrcaSlicer upload through `/server/files/upload` (origin `orca`, moonraker-compat §2.5) |
| ∅ | `preparing`, `printing`, `paused` | The printer runs a print that no job owns (origin `printer`, api/events.md §6 rule 4) |
| `slicing` | `ready` | Slicer exits 0 with output |
| `slicing` | `slice_failed` | Slicer exits non-zero, times out or writes no G-code |
| `slicing` | `discarded` | `POST /jobs/{id}/discard` (kills the slicer) |
| `ready` | `sending` | `POST /jobs/{id}/send`, or `POST /jobs/{id}/print` when the file is not on printer storage (§3) |
| `ready` | `starting` | `POST /jobs/{id}/print` accepted and the file is already on printer storage; `print/start` published |
| `ready` | `discarded` | `POST /jobs/{id}/discard` |
| `sending` | `sent` | Upload to printer port 18910 succeeds and no print was requested |
| `sending` | `starting` | Upload succeeds for a print request (the job has a `confirmation`), the start preconditions still hold, and `print/start` is published |
| `sending` | `ready` | Upload fails (`last_error.code = upload_failed`, `printer.error upload_failed`), a print request's preconditions no longer hold after the upload (`last_error` = that problem code), or the bridge restarted during the upload (`upload_interrupted`). A pending print request is dropped with its `confirmation`. |
| `sent` | `sending` | `POST /jobs/{id}/print` when the printer no longer has the file (upstream rc2 re-upload rule, `bridge_endpoints.py:861-879`) |
| `sent` | `starting` | `POST /jobs/{id}/print` accepted and the file is on printer storage; `print/start` published |
| `sent` | `discarded` | `POST /jobs/{id}/discard` |
| `starting` | `preparing`, `printing`, `paused`, `completed`, `cancelled`, `failed` | The first report that is evidence for this start (api/events.md §6 rules 2-3), mapped by the phase table below |
| `starting` | `failed` | No evidence within 90 s of publishing `print/start` (`print_start_unconfirmed`), or the printer rejected it (`printer_rejected`) |
| `starting` | `lost` | Reconciliation (§6) |
| `preparing` | `printing`, `paused`, `completed`, `cancelled`, `failed`, `lost` | Phase table below / reconciliation |
| `printing` | `paused`, `completed`, `cancelled`, `failed`, `lost` | Phase table below / reconciliation |
| `paused` | `printing`, `completed`, `cancelled`, `failed`, `lost` | Phase table below / reconciliation |

**Printer phase → job status** for the job that owns the report (after api/events.md §6 has matched it):

| PrinterPhase | Job status | Note |
|---|---|---|
| `preparing` | `preparing` | Sub-step changes inside `preparing` are not transitions. After `printing`, stays `printing` (rule 3). |
| `printing`, `resuming` | `printing` | Raw `resumed` maps to phase `printing` (protocol.md §7) |
| `pausing`, `paused` | `paused` | Whichever comes first |
| `stopping` | no change | Wait for `cancelled`. From `starting` it still confirms the start and stores the `taskid`. |
| `finished` | `completed` | |
| `cancelled` | `cancelled` | Raw `stoped` or `canceled` |
| `failed` | `failed` | `error.code = printer_failed` |
| `idle`, `busy`, `unknown` | no change | Never evidence for a start. For an active job, handled by reconciliation (§6). |

Rules:
1. **Printer-driven statuses follow the printer.** `pause`, `resume` and `cancel` calls publish a command and return the job unchanged (202). The status moves only when the printer reports the new state. Upstream writes optimistically, which hides rejections (state report §8.7).
2. **At most one active job**: `starting`, `preparing`, `printing`, `paused`, or `sending` with a `confirmation` (an upload on its way to a print). The bridge enforces this in the same SQLite transaction that accepts the print request.
3. **No regression after printing.** Once a job has been `printing`, a later `preparing` phase keeps it `printing`, because firmware 2.x re-enters preparation steps after a resume [?].
4. **The link going offline changes no job status.** The job keeps its status until the link returns and the state is reconciled (§6).
5. Durations: `started_at` is the confirmed start and `ended_at` the terminal transition. Printer-reported `elapsed_s` is kept separately. Upstream's wall-clock duration includes pauses (`gcode_store.py:199-208`).

## 3. Send vs print, and the confirmation rule

The owner's rules:

1. **"Send to printer" means upload only.** `POST /jobs/{id}/send` puts the G-code on printer storage and stops at `sent`. It never publishes `print/start`.
2. **Printing needs an explicit request AND a human confirmation that the bed is clear and the plate is in place.**

How the contract enforces rule 2. There is **one start function**. `POST /jobs/{id}/print` (UI and MCP) and the Moonraker `/printer/print/start` (OrcaSlicer, moonraker-compat §2.6) both call it. The calling surface decides which checks apply:

| Check | UI / MCP (`POST /jobs/{id}/print`) | OrcaSlicer (`/printer/print/start`) | Failure |
|---|---|---|---|
| Confirmation: `bed_clear` and `plate_in_place` both `true`. A missing `confirmation` or a missing or `false` flag gets this code, not `validation_failed`. | yes | no; recorded as `confirmed_via: orca_click` (README D6) | `422 confirmation_required` |
| `confirmed_via` belongs to the calling listener: `ui_dialog` on the UI listener; `mcp_elicitation` or `mcp_review` on the MCP listener. `orca_click` is never accepted in a request body. | yes | n/a | `422 validation_failed` |
| `slice_id`: when `job.slice` is non-null, it is required and must equal `job.slice.slice_id`, so the confirmation refers to the result the user reviewed. When `job.slice` is null (a G-code job or an Orca upload), it must be absent: the G-code is content-addressed by `file_id` and cannot change under the confirmation. | yes | no (Orca jobs have no slice) | `409 slice_mismatch` (wrong id), `422 validation_failed` (missing or unexpected) |
| Link online; printer phase `idle`, `finished`, `cancelled` or `failed` (a terminal phase lingers in `info/report`; api/events.md §6 keeps it from closing the new job) | yes | yes | `409 printer_offline` / `printer_busy` |
| No other active job (§2 rule 2) | yes | yes | `409 job_conflict` |
| The job's slot mapping, re-validated against live slots. Jobs created through `POST /jobs` resolve by material and colour; OrcaSlicer uploads map positionally (§4). An explicit `slot_mapping` in the request overrides either. | yes | yes | `409 slots_changed` / `422 mapping_unresolved` (Orca: 409 with the Orca error shape, naming the slot) |

Then:
1. If the file is on printer storage, the bridge publishes `print/start` (protocol.md §8.4) and moves the job to `starting` in one step. The 90 s start window starts at the publish.
2. If it is not (a `ready` job, or a `sent` job whose file the printer deleted), the job moves to `sending` with its `confirmation` stored. The request returns `202` with the job in `sending` at once, and never waits for the upload: a 47 MB upload to the printer can take minutes (read timeout 180 s, protocol.md §8.5), and an MCP request would hold the tunnel and the Worker for all of it. When the upload succeeds, the bridge re-checks the printer phase and the active-job rule, publishes `print/start` and moves to `starting`. The 90 s window starts only then. If the upload fails or a re-check fails, the job returns to `ready` with `last_error` and the `confirmation` is cleared, so a new attempt needs a new confirmation. Progress is visible through `print.job` events and `GET /jobs/{id}`.

The confirmation is stored on the job (`confirmation.{bed_clear, plate_in_place, confirmed_via, confirmed_at}`) for audit.

The bridge cannot prove that a human answered. The MCP Worker is responsible for that, and never takes the answer from the model:
- If the MCP client supports elicitation, the client shows a form with the two required checkboxes. The Worker passes `confirmed_via: mcp_elicitation`.
- Otherwise the owner ticks both boxes on the Worker's card in the chat, or on its review page after signing in. The Worker passes `confirmed_via: mcp_review`.
- No tool takes the two flags as arguments from the model, not even when the user says in the chat that the bed is clear.

The UI shows a dialog with both checkboxes unchecked by default, the slice summary (time, grams, preview, slot mapping) and a disabled Print button until both are checked.

OrcaSlicer: a click on Print in the slicer reaches `/printer/print/start`. The click counts as the confirmation (`confirmed_via: orca_click`, README D6): a person is at the slicer.

## 3a. Origin

`origin` answers "who ordered this print". The bridge derives it from the surface that made the call and never reads it from a request body:

| Surface | Origin |
|---|---|
| MCP listener (`mcp` token; the Workers VPC service) | `mcp` |
| UI listener with the `ui` token (the React UI, also inside the Device tab) | `ui` |
| Moonraker routes (`/server/files/upload`, `/printer/print/start`) | `orca` |
| A print the bridge observed but did not start | `printer` |

Rules:
1. Creating a job sets `origin` from the creating surface.
2. The print request (`POST /jobs/{id}/print` or `/printer/print/start`) **replaces** `origin` with the caller's origin, in the transaction that accepts it. From then on it never changes. A job created by the UI or uploaded by OrcaSlicer and then printed through the MCP therefore has `origin: mcp`, and the Worker's default `print.job` subscription (`origin=mcp`) reports it from that transition on (api/events.md §4). This follows the owner's rule that MCP events cover what the MCP ordered printed.
3. Events carry the origin the job had when the transition happened. Earlier events of that job keep their earlier origin.

## 4. Slot mapping by material and colour

The owner names a material ("PLA preto"), not a slot. Resolution by material and colour applies to jobs created through `POST /jobs` (UI and MCP). OrcaSlicer uploads are mapped by position (end of this section). Resolution is deterministic and explainable:

**Inputs:**
- the job's used paints (from the 3MF or G-code, or one paint for an STL);
- each paint's `MaterialRequest {material, color?, slot_index?}`;
- the last observed slots.

**Steps per used paint:**

1. `slot_index` given: use it if that slot is loaded and its material family matches. Otherwise the mapping is `unsatisfiable`. Resolution is `explicit`.
2. Candidates are the loaded slots (`status: loaded`) whose `material_family` equals the requested family. Families come from the upstream normalizer (`bridge_ams.py:554-587`): PLA, PLA+, PLA Silk and PLA Matte → PLA; PETG/PETG+ → PETG; and so on. Combined RFID strings such as "GEEETECH PLA Bas" are parsed into vendor + family (`bridge_ams.py:589-611`, upstream issue 101).
3. If the request names a variant ("PLA Matte"), prefer candidates whose normalized material equals it. Other candidates of the same family stay as fallbacks.
4. No colour requested:
   - exactly one candidate → `only_match`;
   - more than one → **`ambiguous`**. The candidates are listed and nothing is picked.
5. Colour requested: compute CIEDE2000 between the requested colour and each candidate's colour.
   - Best ΔE ≤ 20 and the second best ≥ best + 10 → `best_color`.
   - Best ΔE ≤ 20 but another candidate within 10 → `ambiguous`.
   - Best ΔE > 20 → `unsatisfiable` ("that colour is not loaded"). The response still lists the closest slot, so the user can choose it explicitly.

   The thresholds are tunable constants. They were checked against the four live slots (`#75787B`, `#FF7F32`, `#9EA6B4`, `#212721`):

   | Request | ΔE to each slot | Result |
   |---|---|---|
   | black `#000000` | 36.8, 60.9, 55.5, **10.9** | slot 3, `best_color` |
   | orange `#FFA500` | 37.3, **16.4**, 36.2, 64.3 | slot 1, `best_color` |
   | grey `#808080` | **3.9**, 30.4, 14.2, 32.1 | slot 0, `best_color` |
   | white `#FFFFFF` | 36.3, 35.6, 22.4, 77.9 | `unsatisfiable` (closest: slot 2, light grey) |

6. Two used paints may map to the same slot only if their requests resolve there independently. A multi-colour print in one colour is allowed, and the response shows it.

**Outputs:**
- `job.slot_mapping {status, entries[], resolved_against}`.
- Creating a job never fails because of mapping. An `ambiguous` or `unsatisfiable` mapping is shown in `ready`. `/print` then needs an explicit `slot_mapping`, or it returns `422 mapping_unresolved`.

**At print time** the mapping is re-validated against the **current** slots. If a mapped slot is no longer loaded, or its family changed → `409 slots_changed`. The printer itself rejects mappings that point at empty trays (protocol §8.4).

**Slicing uses the mapping.** The filament preset for each paint is the resolved slot's profile (user override → RFID match → `Generic <family>`, `bridge_ams.py:734-767`). On the live printer that is "Anycubic PLA KX" (`api/fixtures/live-0.9.29/kx_filament_slots.json`). If the mapping is unresolved at creation, the job slices with the family's generic profile and records a warning. Grams and time are close but not exact.

From mapping to `print/start`: `ams_box_mapping` is built positionally from the job mapping by the single builder (protocol §8.4). The placeholder rule applies to tools the G-code does not use.

**OrcaSlicer uploads (positional).** A job created by `/server/files/upload` maps used paint N to slot N (`resolution: positional`), like upstream (`bridge_endpoints.py:1159-1170`, "GCode-Paint-Index N entspricht AMS-Slot N"; `bridge_ams.py:260-300`). With filament sync, the user already picked the slot for each filament in Orca, so the bridge must not second-guess it. The mapping is `resolved` when slot N is loaded and its material family equals the family the G-code declares for paint N; otherwise it is `unsatisfiable` and `/printer/print/start` answers 409. Colour is not compared, so two loaded spools of the same material and similar colour never make an Orca print `ambiguous`.

## 5. Slicing

- **Input:** a stored `model_3mf` or `model_stl`, a process preset (default "Balanced Fast 0.20 @Kobra X"), and filament presets from §4.
- **Slicer:** the pinned OrcaSlicer CLI, run as a child process with a timeout (10 min), a working directory under the data dir, and no network.
- **Presets:** versioned under `presets/`, flattened, since the CLI does not resolve `inherits` for non-BBL vendors. They use the firmware-verified start G-code (`docs/kobra_x_custom_start_gcode.md`).
- **Output:** a G-code with `paint_info` injected (upstream #109, `gcode_meta.py:186-240`), stored as a normal `gcode` file. `slice.gcode_file_id` points at it.
- **Result fields** parsed from the G-code header:

  | Field | Header line |
  |---|---|
  | `estimated_duration_s` | `; estimated printing time (normal mode) =` |
  | `total_grams` | `; total filament used [g] =` |
  | `paints[].grams` | `; filament used [g] =` (per channel) |
  | `layer_count` | `; total layer number:` |
  | `layer_height_mm` | `; layer_height =` |
  | `process_preset` | `; print_settings_id =` |

  These are the lines a test slice by the OrcaSlicer CLI writes (spike output, not in the repo).
- **Preview:** the plate thumbnail from the G-code thumbnail block, else from the 3MF.
- Multi-plate 3MF: one job slices one plate (`plate`, default 1).
- **Scene (README D4):** a job with `scene` slices the plate laid out in the web interface, with up to four materials. The bridge writes an OrcaSlicer project with the meshes, places, paint and settings, because the CLI refuses `--load-filament-ids` with 3MF input.
- **Settings:** `process_settings`, `filament_settings` and the settings of an object or part change the preset for this job. Only the keys and limits of `getSettings` pass.

Slicing failure → `slice_failed` with `error.code`:
- `slicer_failed`, with the last 2 KB of slicer stderr in the job log, not in the event;
- `slicer_timeout`;
- `model_invalid`.

## 6. Reconciliation (restart and link recovery)

This runs on bridge startup and whenever the link returns to `online`, after the first `info/report` and `print/report`:

| Active job status | Printer now | Result |
|---|---|---|
| `sending` | any | → `ready` (`last_error.code = upload_interrupted`); a pending print request is dropped with its `confirmation` |
| `starting` | a report that is evidence for this start (api/events.md §6 rule 2: the job's file, after the start, different from the stored baseline) | follow the phase table in §2 (`preparing`, `printing`, `paused`, `completed`, `cancelled` or `failed`) |
| `starting` | no evidence, start older than 90 s | → `failed` (`print_start_unconfirmed`) |
| `starting` | no evidence, start younger than 90 s | stays `starting` |
| `preparing`/`printing`/`paused` | same `taskid` (or same file if the taskid is unknown) in an active phase | follow the phase |
| `preparing`/`printing`/`paused` | `finished` with the same file | → `completed` |
| `preparing`/`printing`/`paused` | `stoped`/`canceled`/`failed` with the same file | → `cancelled`/`failed` |
| `preparing`/`printing`/`paused` | `free`/`idle`, or a different file/taskid | → `lost` (`error.code = lost_track`); a different active print also creates an observed job with `related_job_id` |

The last row also applies without a reconnect when the printer has reported `free`/`idle` for 30 s while the job is `preparing`, `printing` or `paused`: the terminal report was missed, and a job that stayed active would block every later print.

`lost` is the honest outcome when the bridge cannot know. Upstream leaves such rows in `printing` forever (`kobrax_moonraker_bridge.py:232`, the live phantom row above).

## 7. Failure states and their errors

| Situation | Job | printer.error |
|---|---|---|
| Slicer fails | `slice_failed` (`slicer_failed`/`slicer_timeout`/`model_invalid`) | — |
| Upload to printer fails (send or print) | `sending` → `ready` with `last_error`; a print request's `confirmation` is cleared and `print/start` is never published | `upload_failed` |
| `print/start` rejected (reply with a failure code attributed to the request, protocol.md §8.6) | `failed` (`printer_rejected`, `printer_code`) | `command_rejected` |
| No evidence for the start within 90 s of publishing `print/start` | `failed` (`print_start_unconfirmed`) | `print_start_unconfirmed` |
| Printer pauses with msg/code (e.g. runout) | `paused` with `error` set | `print_paused_by_printer` (cleared on leaving paused) |
| Printer reports `failed` | `failed` (`printer_failed`, with `printer_code` if the report had one) | `print_failed` |
| Link lost mid-print | unchanged | `connection_lost` (cleared on reconnect) |
| Restart or reconnect cannot match | `lost` (`lost_track`) | — |

## 8. MCP tool surface (for the printer-mcp front)

This is a non-normative sketch of how the Worker should use this contract:

| Tool | Calls | Notes |
|---|---|---|
| `printer_status` | `GET /printer`, `GET /camera`, then `GET /jobs/{active_job_id}` when `active_job_id` is set | The job gives what is printing (`name`, `printer_filename`, `origin`). Observed prints have a job too (origin `printer`). |
| `camera_snapshot` | `GET /camera/snapshot` | Returns an image. A 503 becomes "camera unavailable", not a stale image. Whether frames need `video/startCapture` is unverified (README §5); see `getCameraSnapshot` for what the MCP can expect until then. |
| `list_files` / `upload_model` | `GET/POST /files` | Upload accepts .3mf/.stl/.gcode |
| `list_presets` | `GET /presets` | |
| `prepare_print` | `POST /jobs`, then poll `GET /jobs/{id}` until `ready` | Shows time, grams, preview and mapping. Never prints. |
| `send_to_printer` | `POST /jobs/{id}/send` | Upload only |
| `print_job` | `POST /jobs/{id}/print` | Elicitation or explicit user confirmation (§3). The answer may be `sending` (upload first) or `starting`; follow `print.job` events. |
| `pause_print` / `resume_print` / `cancel_print` | `POST /jobs/{id}/…` | Cancel needs `confirm: true`. The Worker asks first. |
| `print_history` | `GET /jobs?state=ended` | |
| events `print.job`, `printer.error` | `GET /events` | api/events.md |

The Worker never calls the UI-only operations (no `mcp` in `x-surface`). The MCP listener does not serve them anyway.
