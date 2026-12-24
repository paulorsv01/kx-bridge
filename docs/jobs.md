# Jobs: lifecycle, confirmation, slot mapping

A **job** is the unit of work behind every print. It ties together:
- a stored file;
- a slice, when the file is a model;
- a slot mapping;
- the human confirmation;
- the printer's task.

The interface, the MCP and OrcaSlicer create and drive jobs through the same functions. The job row is the only owner of "what is printing and why", and the `print.job` events come from its transitions ([events.md §4](../api/events.md)). A print started on the printer's own screen gets a job too.

## 1. Statuses

| Status | Meaning | Final |
|---|---|---|
| `slicing` | The slicer is working on a model | |
| `slice_failed` | The slicer failed, timed out or wrote no G-code | yes |
| `ready` | The G-code is there, with time, grams, preview and mapping. Waits for a decision. | |
| `sending` | The G-code is on its way to the printer's storage, either to stay there or, when the job has a `confirmation`, to be printed next | |
| `sent` | On the printer's storage, not printing | |
| `starting` | A person confirmed and `print/start` was published. Waits for evidence that the printer took it ([events.md §6](../api/events.md)). | |
| `preparing` | The printer is heating, levelling, purging and so on | |
| `printing` | Printing | |
| `paused` | Paused by a person or by the printer, which gives a reason | |
| `completed` | The printer reported `finished` | yes |
| `cancelled` | The printer reported `stoped` or `canceled` | yes |
| `failed` | The printer reported `failed`, or the start was refused or never confirmed | yes |
| `lost` | The bridge lost track of the print and does not know how it ended | yes |
| `discarded` | Given up before printing | yes |

## 2. Transitions

```
 model ──▶ slicing ──▶ ready ◀──failed── sending ──▶ sent
              │          │  ──send/print──▶ │          │
              ▼          │                  │          │
        slice_failed     └──────print───────┴──print───┘
                                  ▼
                              starting ──refused or no evidence──▶ failed
                                  ▼
                     preparing ──▶ printing ◀──▶ paused
                                  ▼
                    completed | cancelled | failed | lost
```

The diagram is a sketch. This table is the **only** list of transitions, and each row taken writes one `print.job` event. Any other request is refused with `409 invalid_transition`.

| From | To | Trigger |
|---|---|---|
| ∅ | `slicing` | `POST /jobs` with a model |
| ∅ | `ready` | `POST /jobs` with a G-code file, or OrcaSlicer starting a stored file that has no job waiting to print |
| ∅ | `sent` | An OrcaSlicer upload, once the file is on the printer too ([moonraker-compat.md §2.5](../api/moonraker-compat.md)) |
| ∅ | `preparing`, `printing`, `paused` | The printer runs a print that no job owns (origin `printer`, [events.md §6](../api/events.md) rule 4) |
| `slicing` | `ready` | The slicer succeeded |
| `slicing` | `slice_failed` | The slicer failed, timed out or wrote no G-code, or the bridge restarted meanwhile |
| `slicing` | `discarded` | `POST /jobs/{id}/discard`, which also stops the slicer |
| `ready` | `sending` | `POST /jobs/{id}/send`, or `POST /jobs/{id}/print` when the file is not on the printer (§3) |
| `ready` | `starting` | `POST /jobs/{id}/print` when the file is already on the printer; `print/start` was published |
| `ready` | `discarded` | `POST /jobs/{id}/discard` |
| `sending` | `sent` | The upload succeeded and nobody asked to print |
| `sending` | `starting` | The upload succeeded for a print request, the checks still pass and `print/start` was published |
| `sending` | `ready` | The upload failed (`last_error.code = upload_failed`, and `printer.error upload_failed`), a check of the print request no longer passes (`last_error` has its code), or the bridge restarted during the upload (`upload_interrupted`). The `confirmation` is dropped. |
| `sent` | `sending` | `POST /jobs/{id}/print` when the printer no longer has the file |
| `sent` | `starting` | `POST /jobs/{id}/print` when the file is on the printer; `print/start` was published |
| `sent` | `discarded` | `POST /jobs/{id}/discard`, which can also delete the file from the printer (`delete_from_printer`) |
| `starting` | `preparing`, `printing`, `paused`, `completed`, `cancelled`, `failed` | The first report that is evidence for this start ([events.md §6](../api/events.md) rules 2 and 3), mapped by the table below |
| `starting` | `failed` | No evidence within 90 s of `print/start` (`print_start_unconfirmed`), or the printer refused it (`printer_rejected`) |
| `starting` | `lost` | Reconciliation (§6) |
| `preparing` | `printing`, `paused`, `completed`, `cancelled`, `failed`, `lost` | The table below, or reconciliation |
| `printing` | `paused`, `completed`, `cancelled`, `failed`, `lost` | The table below, or reconciliation |
| `paused` | `printing`, `completed`, `cancelled`, `failed`, `lost` | The table below, or reconciliation |

**Printer phase → job status**, for the job that owns the report:

| PrinterPhase | Job status | Note |
|---|---|---|
| `preparing` | `preparing` | Steps inside `preparing` are not transitions. After `printing` or `paused` it means `printing` (rule 3). |
| `printing`, `resuming` | `printing` | The raw state `resumed` is the phase `printing` ([protocol.md §7](protocol.md)) |
| `pausing`, `paused` | `paused` | Whichever comes first |
| `stopping` | no change | Waits for `cancelled`. From `starting` it still confirms the start and gives the `taskid`. |
| `finished` | `completed` | |
| `cancelled` | `cancelled` | |
| `failed` | `failed` | `error.code = printer_failed` |
| `idle`, `busy`, `unknown` | no change | Never evidence for a start. For a job on the printer, see §6. |

Rules:
1. **The printer decides.** `pause`, `resume` and `cancel` publish a command and return the job unchanged (202). The status moves when the printer reports the new state, so a refusal is never hidden.
2. **At most one active job**: `starting`, `preparing`, `printing`, `paused`, or `sending` with a `confirmation`. The transaction that accepts a print request checks this.
3. **No way back after printing.** Once a job was `printing` or `paused`, the phase `preparing` makes it `printing`, because firmware 2.x runs preparation steps again after a resume [?].
4. **Losing the link changes no job.** The job keeps its status until the link returns and §6 settles it.
5. `started_at` is the confirmed start, and `ended_at` the final transition. The printer's own `elapsed_s` is kept apart from them.

`pause` needs a job in `preparing` or `printing`, `resume` one in `paused`, and `cancel` one that is on the printer, plus `confirm: true`. All three name the print by the printer's `taskid`, or by the placeholder the printer reports in its place (`0` or `-1`). On firmware 1.2.0.6 a print started by the bridge got no id. While the job is `starting` and the printer has not confirmed it, they answer `409 printer_busy`.

## 3. Send vs print, and the confirmation rule

1. **"Send to printer" only uploads.** `POST /jobs/{id}/send` works from `ready`, puts the G-code on the printer's storage and stops at `sent`. It never publishes `print/start`.
2. **Printing needs an explicit request and a person who confirms that the bed is clear and the plate is in place.**

There is **one start function**. `POST /jobs/{id}/print` (interface and MCP) and `/printer/print/start` (OrcaSlicer, [moonraker-compat.md §2.6](../api/moonraker-compat.md)) both call it:

| Check | `POST /jobs/{id}/print` | OrcaSlicer | Failure |
|---|---|---|---|
| `confirmation` has `bed_clear` and `plate_in_place`, both `true`. This check comes first, so a missing flag is never `validation_failed`. | yes | no, recorded as `confirmed_via: orca_click` | `422 confirmation_required` |
| `confirmed_via` belongs to the listener: `ui_dialog` on the interface's, `mcp_elicitation` or `mcp_review` on the MCP's. No request may say `orca_click`. | yes | n/a | `422 validation_failed` |
| `slice_id` names the slice the person reviewed. It is required when the job has a slice. Other jobs must leave it out: their G-code is addressed by its content, so it cannot change under the confirmation. | yes | no | `409 slice_mismatch` (wrong id), `422 validation_failed` (missing or unexpected) |
| `skip_objects` is empty: skipping objects is not supported ([design.md D5](design.md#4-decisions)) | yes | n/a | `422 validation_failed` |
| The link is online and the phase is `idle`, `finished`, `cancelled` or `failed`. A final phase stays in `info/report` after a print, and [events.md §6](../api/events.md) keeps it from ending the new job. | yes | yes | `409 printer_offline`, `409 printer_busy` |
| No other active job (§2 rule 2) | yes | yes | `409 job_conflict` |
| The slot mapping still holds for the current slots (§4). An explicit `slot_mapping` in the request replaces it. | yes | yes | `409 slots_changed`, `422 mapping_unresolved`. OrcaSlicer always gets a 409 that names the slot. |

Then:
1. **The file is on the printer:** the bridge publishes `print/start` ([protocol.md §8.4](protocol.md)) and the job is `starting`. The 90 s for the evidence start here.
2. **It is not:** the job goes to `sending` with its `confirmation`, and the request returns 202 at once. A large file can take minutes, and an MCP request would hold the tunnel all that time. After the upload the bridge checks the printer's phase and the slots again, publishes `print/start` and goes to `starting`. The 90 s start only then. If anything fails, the job returns to `ready` without its `confirmation`, so the next attempt needs a new one.

A file counts as "on the printer" when its name there contains its hash and the size matches. With the original file name (preference `printer_filename_style = original`) the bridge cannot be sure, so it uploads again.

The job stores the confirmation (`bed_clear`, `plate_in_place`, `confirmed_via`, `confirmed_at`) as a record.

**Who asks the person:**
- **The interface** shows a dialog with the summary of the slice and two boxes, both empty at first. The Print button waits for both.
- **OrcaSlicer:** the click on Print is the confirmation, because a person is at the slicer ([design.md D6](design.md#4-decisions)).
- **The MCP:** the bridge cannot prove that a person answered. The Worker [printer-mcp](https://github.com/paulorsv01/printer-mcp) is responsible for that, and never takes the answer from the model. If the client supports elicitation, it shows a form with the two boxes (`mcp_elicitation`). Otherwise the owner ticks them on the Worker's card in the chat or on its review page (`mcp_review`). No tool takes the two flags as arguments, not even when the user writes in the chat that the bed is clear.

## 3a. Origin

`origin` says who ordered the print. The bridge takes it from the route that was called, never from a request:

| Route | Origin |
|---|---|
| MCP listener | `mcp` |
| Interface listener, `/api/v2` (also inside OrcaSlicer's Device tab) | `ui` |
| Moonraker routes (`/server/files/upload`, `/printer/print/start`) | `orca` |
| A print the bridge saw but did not start | `printer` |

1. Creating a job sets its `origin`.
2. The print request **replaces** it, in the transaction that accepts the request, and then it never changes again. A job that the interface created or OrcaSlicer uploaded, and that the MCP printed, has `origin: mcp`. MCP events are about what the MCP ordered to print, so its default subscription (`origin=mcp`) reports that job from there on.
3. An event keeps the origin the job had at that moment.

## 4. Slot mapping by material and colour

People name a material ("black PLA"), not a slot. Jobs created through `POST /jobs` find the slot by material and colour. OrcaSlicer uploads use the position (end of this section).

**Inputs:** the used paints of the file (one for an STL), a request `{material, color?, slot_index?}` for each, and the last observed slots.

**For each used paint:**

1. **`slot_index` given:** use that slot if it is loaded with the same material family (`explicit`). Otherwise the mapping is `unsatisfiable`.
2. **Candidates** are the loaded slots of the requested family. The families are PLA, PETG, PCTG, HIPS, BVOH, ABS, ASA, TPU (also TPE), PVA, PPA, PET, PA and PC. PLA+, PLA Silk and PLA Matte are all PLA. Names from RFID tags that mix the vendor and the material, such as "GEEETECH PLA Bas", are understood too. An unknown material is a family of its own.
3. **A variant** ("PLA Matte") prefers the slots with exactly that material. The rest of the family still counts when the colour of the exact ones does not fit.
4. **No colour requested:** one candidate → `only_match`. More than one → **`ambiguous`**: the candidates are listed and the bridge picks none.
5. **Colour requested:** compare it with the candidates by CIEDE2000.
   - The best ΔE is at most 20 and the next one at least 10 further away → `best_color`.
   - The best ΔE is at most 20 but another is within 10 → `ambiguous`.
   - The best ΔE is above 20 → `unsatisfiable`: that colour is not loaded. The closest slot is still listed, so it can be chosen explicitly.

   The two limits were chosen with four real spools (`#75787B`, `#FF7F32`, `#9EA6B4`, `#212721`):

   | Request | ΔE to each slot | Result |
   |---|---|---|
   | black `#000000` | 36.8, 60.9, 55.5, **10.9** | slot 3, `best_color` |
   | orange `#FFA500` | 37.3, **16.4**, 36.2, 64.3 | slot 1, `best_color` |
   | grey `#808080` | **3.9**, 30.4, 14.2, 32.1 | slot 0, `best_color` |
   | white `#FFFFFF` | 36.3, 35.6, 22.4, 77.9 | `unsatisfiable`, closest is slot 2 |

6. Each paint is resolved alone, so two of them may land on the same slot. The response shows it.

**The result** is `job.slot_mapping {status, entries[], resolved_against}`. Creating a job never fails because of the mapping. An `ambiguous` or `unsatisfiable` one shows in `ready`, and `/print` then needs an explicit `slot_mapping`, or it answers `422 mapping_unresolved`.

**At print time** the mapping is checked against the **current** slots. A slot that is no longer loaded, or that has another family now, answers `409 slots_changed`. The printer itself refuses a mapping to an empty slot ([protocol.md §8.4](protocol.md), which also has the rules for unused tools).

**OrcaSlicer uploads (positional).** Used paint N prints from slot N. With filament sync the person already chose the slot of each filament in OrcaSlicer, so the bridge does not second-guess it. The mapping is `resolved` when slot N is loaded with the family the G-code declares for paint N. Otherwise it is `unsatisfiable`, and `/printer/print/start` answers 409. The colour does not matter here, so two similar spools never make such a print `ambiguous`.

**Slicing uses the mapping.** Each slot has a filament profile: the one the user chose, else the one that matches the spool's RFID data, else `Generic <material>` (`Generic PLA Silk`), else `Generic <family>`. The slicer takes the preset with the name of that profile, else the first preset of the family. A family without a preset answers 422. [`rust/presets`](../rust/presets) has one filament preset, `Anycubic PLA KX`, so **the server slices only PLA today**. G-code sliced elsewhere can use any material. If the mapping is unresolved when the job is created, the family's preset is used and the job gets a warning: grams and time are then close, not exact.

## 5. Slicing

- **Input:** a stored `.stl` or `.3mf`, a process preset (default "Balanced Fast 0.20 @Kobra X") and the filaments of §4. With several plates in a 3MF, a job slices one (`plate`, default 1).
- **Slicer:** the OrcaSlicer CLI, as a child process with a limit of 10 minutes and a working directory under the data directory. One slice runs at a time.
- **Presets** are in [`rust/presets`](../rust/presets/README.md), with everything they inherit. The bridge flattens them, because the CLI does not resolve `inherits` for this vendor. The bed type is always written ("Textured PEI Plate"): without it the CLI assumes a cool plate, 35 °C instead of 60 °C for PLA.
- **Placing:** an STL is oriented and arranged, and a plain 3MF is arranged. A 3MF project made for another printer becomes a Kobra X project with one material.
- **Scene** ([design.md D4](design.md#4-decisions)): a job with `scene` slices the plate as laid out in the interface, with up to 256 objects and four materials. The bridge writes it as an OrcaSlicer project with the meshes, places, paint and settings. Without a scene, a model is sliced with one filament.
- **Settings:** `process_settings`, `filament_settings` and the settings of an object or part change the preset for this job only. Only the keys and limits that `GET /presets/settings` lists are accepted.
- **Output:** a normal `gcode` file, which `slice.gcode_file_id` points to.
- **Result fields** come from the comments OrcaSlicer writes:

  | Field | Line |
  |---|---|
  | `estimated_duration_s` | `; estimated printing time (normal mode) =`, or `total estimated time:` |
  | `total_grams` | `; total filament used [g] =` |
  | `paints[].grams` | `; filament used [g] =`, one value per filament |
  | `layer_count` | `; total layer number:` |
  | `layer_height_mm` | `; layer_height =` |
  | `process_preset` | `; print_settings_id =` |

- **`paint_info`:** the printer's screen needs this block, and `ams_info`, to show which slot prints which filament. The bridge adds them to any OrcaSlicer G-code for the Kobra X that lacks them, before the hash of the file is computed.
- **Preview:** a picture that the bridge draws from the G-code, which also goes into the file for the printer's screen. If it cannot draw one, the picture that came in the file.
- **Refused files:** `.gcode.3mf` ([design.md D7](design.md#4-decisions)) and binary G-code.

A failure gives `slice_failed`, with `error.code`:
- `slicer_failed`: any other failure. The last 2 KB of the slicer's output go to the bridge's log, not to the event;
- `slicer_timeout`;
- `model_invalid`: the slicer cannot use the model (exit codes 204 and 206), the bridge cannot read the 3MF or place the scene in it, or a painted model came without a scene.

## 6. Reconciliation (restart and link recovery)

This runs when the bridge starts and whenever the link returns, after the first `info/report` and `print/report`:

| Job | Printer now | Result |
|---|---|---|
| `slicing`, after a restart | any | `slice_failed` |
| `sending`, after a restart | any | `ready` (`last_error.code = upload_interrupted`), without its `confirmation` |
| `starting` | a report that is evidence for this start ([events.md §6](../api/events.md) rule 2) | follows the phase table of §2 |
| `starting` | no evidence, older than 90 s | `failed` (`print_start_unconfirmed`) |
| `starting` | no evidence, younger than 90 s | stays `starting` |
| `preparing`, `printing`, `paused` | the same `taskid`, or the same file when the `taskid` is unknown | follows the phase, also when it is final |
| `preparing`, `printing`, `paused` | `free`, or another file or `taskid` | `lost` (`error.code = lost_track`) |

- **Another print is running:** it gets a job of its own (origin `printer`), and `related_job_id` of the lost job points to it. This does not wait for a reconnect.
- **`free` without a reconnect:** after 30 s the job is `lost` too. The final report was missed, and a job that stayed active would block every later print.
- **A start that failed as unconfirmed and shows up later** becomes a job with origin `printer`, whose `related_job_id` points to the failed one.
- **The 90 s run from `print/start`**, but they are only judged while the link is online and reconciled.

`lost` is the honest answer when the bridge cannot know how a print ended.

## 7. Failure states and their errors

| Situation | Job | `printer.error` |
|---|---|---|
| The slicer fails | `slice_failed` (`slicer_failed`, `slicer_timeout`, `model_invalid`) | none |
| The upload to the printer fails | `sending` → `ready` with `last_error`; `print/start` is never published | `upload_failed` |
| The printer refuses `print/start` ([protocol.md §8.6](protocol.md)) | `failed` (`printer_rejected`, `printer_code`) | `command_rejected` |
| No evidence within 90 s of `print/start` | `failed` (`print_start_unconfirmed`) | `print_start_unconfirmed` |
| The printer pauses with a message or a code, such as a filament runout | `paused` with `error` | `print_paused_by_printer`, cleared when the job leaves `paused` |
| The printer reports `failed` | `failed` (`printer_failed`, with `printer_code` if there is one) | `print_failed` |
| The link is lost during a print | unchanged | `connection_lost`, cleared on reconnect |
| The bridge cannot match the print after a restart or a reconnect | `lost` (`lost_track`) | none |

## 8. What the MCP can do

The MCP listener serves only the operations with `mcp` in `x-surface` of [`openapi.yaml`](../api/openapi.yaml). Everything else answers 404 there, also the Moonraker routes.

| Area | Operations |
|---|---|
| Status | printer, storage, camera and snapshot, filament slots and profiles, health, updates, preferences (read only) |
| Printer | light, speed mode |
| Files | list, read, upload, thumbnail |
| Presets | list, settings |
| Jobs | list, read, preview, create, send, print, pause, resume, cancel, discard |
| Events | `GET /events` ([events.md](../api/events.md)) |

A `503` from the snapshot means that the camera is unavailable, never an old picture. Whether the printer sends frames without `video/startCapture` is unverified ([design.md §5](design.md#5-facts-to-verify)), so a snapshot may only work while the camera is on in the interface, or during a print with `camera_on_print`.
