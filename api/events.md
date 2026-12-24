# Event log and MCP events

The bridge owns an append-only event log in SQLite. Every consumer reads it by cursor:

- the React UI, through `GET /api/v2/stream` (SSE) or `GET /api/v2/events`;
- the MCP server, a Cloudflare Worker in [`mcp/`](../mcp), whose SEP-3415 `check()` proxies `GET /api/v2/events`.

The Worker is stateless. It keeps no copy of the log. The bridge is the single owner of "what happened".

Schemas (single source of truth; the Worker uses the payload schemas as `payloadSchema`):

| Schema | Describes |
|---|---|
| [`schemas/event.json`](schemas/event.json) | Log entry envelope |
| [`schemas/print-job-event.json`](schemas/print-job-event.json) | `print.job` payload |
| [`schemas/printer-error-event.json`](schemas/printer-error-event.json) | `printer.error` payload |
| [`schemas/events-page.json`](schemas/events-page.json) | `GET /api/v2/events` response |
| [`schemas/common.json`](schemas/common.json) | Shared enums (`JobStatus`, `JobOrigin`, `PrinterErrorKind`, ...) |

Examples that validate against these schemas: [`fixtures/v2/`](fixtures/v2/).

Primary sources for the MCP side:

- SEP-3415, the Events extension: https://modelcontextprotocol.io/seps/3415-events-extension (status Final, extension Beta).
- `@modelcontextprotocol/server` 2.6.0, `dist/ext/events/index.d.mts` and `CheckEventDefinition` in its type bundle. `check(ctx, args, cursor)` returns `{events, cursor, nextPollMs?, truncated?, hasMore?}`. `ctx.maxEvents` defaults to 100 for poll and is capped at 1000, and `ctx.maxAgeMs` is optional. On a first call with `cursor: null`, the SDK drops the returned events and keeps only the cursor. Every event needs a non-empty, stable `eventId`.

---

## 1. Envelope

```json
{
  "event_id": "k7f3q9:000000000042",
  "type": "print.job",
  "occurred_at": "2026-12-23T18:40:12.031Z",
  "data": { "...": "payload per type" }
}
```

| Field | Rule |
|---|---|
| `event_id` | `<epoch>:<seq>`, opaque to clients. Stable for the life of the entry, so a replay returns the same id. The Worker passes it as `eventId`. |
| `type` | `print.job` or `printer.error`. There are no other types. |
| `occurred_at` | When the bridge observed the transition. This is not the MQTT message timestamp: firmware clocks are not trusted. The Worker passes it as `timestamp`, and `maxAgeMs` is judged against it. |
| `data` | Payload. It validates against the schema for its `type`. |

The log epoch is a random id written when the database is created. If the database is wiped or restored from an older backup, the epoch changes. A cursor from another epoch is answered with `truncated: true` (section 3).

## 2. Event types and MCP arguments

| MCP event (Worker) | Bridge filter | Arguments (`inputSchema`) | Delivers |
|---|---|---|---|
| `print.job` | `type=print.job` | `origin`: `"mcp"` (default) or `"any"`. `job_id`: optional, follows a single job. | One event per job status transition, for jobs the MCP started (default) or for every job. |
| `printer.error` | `type=printer.error` | `include_cleared`: boolean, default `false`. | Every error from any origin. Cleared notices are included only when asked for. |

Bridge query parameters (`GET /api/v2/events`):

| Param | Meaning |
|---|---|
| `after` | Cursor from a previous page. Absent means `start`. |
| `start` | Only used without `after`. `now` (default) returns no events and the head cursor, matching SEP-3415 `cursor: null`. `oldest` returns entries from the oldest retained one, for UI backfill. |
| `limit` | 1..1000, default 100. Same default and cap as the SDK's `ctx.maxEvents`. |
| `type` | Repeatable. Omitted means all types. |
| `origin` | `mcp`, `ui`, `orca`, `printer` or `any` (default `any`). Applies to `print.job` only. `printer.error` entries are never filtered by origin. |
| `job_id` | Applies to `print.job` and to `printer.error` entries that carry that `job_id`. |
| `include_cleared` | Default `true` for the HTTP API. The Worker sends `false` unless the subscription asked for cleared events. |
| `max_age_ms` | Do not return entries older than now minus this value. Mirrors SEP-3415 `maxAgeMs`. |

The Worker maps each subscription to one bridge call:

```ts
// sketch, not normative
check: async (ctx, args, cursor) => {
  const q = new URLSearchParams({ type: "print.job", limit: String(ctx.maxEvents ?? 100) });
  if (cursor) q.set("after", cursor); else q.set("start", "now");
  if (args.origin !== "any") q.set("origin", "mcp");
  if (args.job_id) q.set("job_id", args.job_id);
  if (ctx.maxAgeMs) q.set("max_age_ms", String(ctx.maxAgeMs));
  const page = await bridge.get(`/api/v2/events?${q}`);          // VPC service binding
  return {
    events: page.events.map(e => ({ eventId: e.event_id, timestamp: e.occurred_at, data: e.data })),
    cursor: page.cursor, hasMore: page.has_more, truncated: page.truncated, nextPollMs: page.next_poll_ms,
  };
}
```

## 3. Cursor semantics

These rules follow SEP-3415 `events/poll`. Each rule names what it protects against.

1. **Opaque.** Internally the cursor is `base64url("v1:<epoch>:<seq>")`, where `seq` is the last log position the server scanned. Clients must not parse it. *Protects:* the freedom to change the encoding.
2. **From now.** A call without `after` and with `start=now` returns `events: []` and the head cursor. *Protects:* the SDK's first `check(…, null)`, whose events are dropped anyway, and new subscribers who would otherwise flood with history.
3. **Always advances.** The returned `cursor` points past every entry the server scanned, matched or not. A filtered subscription during a quiet period still moves forward, so its cursor stays inside retention. *Protects:* a cursor that drifts out of retention behind filtered entries.
4. **Paging.** At most `limit` matching entries per page. The server also stops after scanning 10 × `limit` entries. If either cap stops the scan before the end of the log, `has_more: true`, and the page may be empty. *Protects:* unbounded scans through the tunnel.
5. **Replay is exact.** The same cursor returns the same entries with the same `event_id`s until retention removes them. Delivery is at-least-once, so consumers deduplicate by `event_id`. *Protects:* events lost across Worker isolate restarts.
6. **Truncation.** The server sets `truncated: true` and resumes from the oldest entry it can serve when:
   - the entry right after the cursor was pruned: `oldest_retained_seq > cursor_seq + 1`, or, when the log is empty, `head_seq > cursor_seq`. `seq` has no gaps (rule 9), so a cursor that is exactly caught up (`cursor_seq + 1 == oldest_retained_seq`) is not truncated;
   - the cursor's epoch differs from the current epoch, in which case it resumes from the oldest entry of the current epoch;
   - `max_age_ms` moves the start past the cursor and skips entries.

   It never returns an error for these cases. *Protects:* the SEP-3415 rule that an expired cursor is not an error.
7. **Malformed cursor.** A cursor that does not decode returns `400` with problem code `invalid_cursor`. The Worker maps this to JSON-RPC `InvalidParams` (-32602).
8. **Retention.** The log keeps entries for 30 days or the newest 20 000 entries, whichever is smaller. Pruning runs on insert. *Protects:* SQLite growth on the server.
9. **Ordering.** `seq` is assigned inside the same SQLite transaction that changes the job or error row. The log order is therefore the commit order, and a reader never sees an event for a state the database has not committed. `seq` comes from a counter row incremented in that same transaction, so committed values have no gaps and pruning never resets the counter.

`next_poll_ms` is 5000 while any job is active (`starting`, `preparing`, `printing`, `paused`, or `sending` toward a print; jobs.md §2 rule 2), and 30000 otherwise. The SDK caps it at half of `pollSubscriptionTtlMs`.

## 4. What produces `print.job`

A `print.job` event is written **only when a job row's `status` changes**. These never produce one: progress, layer, temperature and remaining-time updates; a printer preparation sub-step (`nozzle_heating` → `hotbed_heating`, ...); and repeated MQTT reports.

Every transition in the table in docs/jobs.md §2 writes exactly one `print.job` event, in the transaction that changes the row. That table is the only list of transitions and their triggers. How a printer phase moves the owning job is in jobs.md §2 ("Printer phase → job status"), and how a report is matched to a job is in section 6 below.

The `origin` in each event is the job's origin at the time of the transition (jobs.md §3a). A job created by the UI and printed through the MCP carries `origin: mcp` from the print request on, so the Worker's default `origin=mcp` subscription follows it from there.

### Dedup rules

The printer repeats itself. The bridge polls it every 3 s and each answer states the current phase again. After a print ends, `info/report` keeps naming that print and its final state. These rules turn the repetition into one event per change.

1. Events are edge-triggered on the **derived job status**, never on message receipt. If the old and new status are equal, nothing is written.
2. The bridge derives a `PrinterPhase` from each report (docs/protocol.md §7). A raw state it does not know keeps the previous phase, and it logs the raw string at WARN once per distinct value. Guessing a phase instead would make the status flicker.
3. After a job reaches a terminal status, later reports that still name the same file in a terminal state (`finished`, `stoped`, `canceled`, `failed`) change nothing. A report that still shows that print as running creates no new job either, when it carries the same `taskid`, or, without a `taskid` to compare, when it names the same file within 15 s of the end. The same leftover state must not close a **new** job: while a job is `starting`, only reports that differ from the start baseline count (section 6, rule 2). Without that, a reprint of the same file would be closed as `completed` by the previous print's lingering `project.state=finished`.
4. `print/report` without a top-level `state` changes no phase. Whether the firmware's ACKs look like this is unverified.
5. A status regression is not a transition. Once a job has reached `printing`, a `preparing` phase keeps it in `printing`, and after a pause it returns the job to `printing`. Firmware 2.x may run preparation steps again after a resume (unverified).

## 5. What produces `printer.error`

An error has an identity: `(kind, key)`. While an error with the same identity is raised, repeated observations write nothing. A `cleared` event is written when the clearing condition holds. Re-raising after a clear creates a new `error_id`.

Kinds whose "Cleared when" is **Never** are point events: each one is raised once and is never in a raised state that could swallow a later occurrence. Their `key` identifies the occurrence (a job or a request), so a duplicate delivery of the same report still writes nothing, and a second occurrence always writes a new event.

| `kind` | Raised when | `key` (dedup identity) | Cleared when | Notes |
|---|---|---|---|---|
| `print_paused_by_printer` | The active job is `paused` and a `print/report` carries a non-empty top-level `msg` and no success `code` (200) | `job_id` + `code` + `msg` | The job leaves `paused` (resume, cancel, finish, fail, lost) | The UI shows it as the pause reason (`PrinterState.pause`). |
| `print_failed` | The printer reports `failed` for the active job | `job_id` (point event) | Never. It is a terminal fact, and `cleared` is not emitted. | `message` and `printer_code` come from the report when it has them. What a `failed` report carries is unverified. |
| `print_start_unconfirmed` | `starting` timed out (a rejected `print/start` is a `command_rejected`) | `job_id` (point event) | Never | The reply to `print/start` proves nothing, so only reports count (section 6). |
| `command_rejected` | A non-success reply the bridge can attribute to one request it sent (docs/protocol.md §8.6): a msgid match; a failure without a msgid while only one request of that `type/action` is in flight; the file action of an ACK-then-report pair; or a `multiColorBox/report` with `state: "failed"` (its `data` is a list), which is the printer refusing the last `multiColorBox/setInfo` | `detail.request_id` (point event) | Never. One event per rejected request. | `detail.command` is the request's `type/action`, `detail.request_id` its msgid, and `detail.slot_index` the slot of a refused `setInfo`. Known codes: `10501` ("设置失败", setting failed) for a `setInfo`, reported for a slot of an ACE unit, and `10112` for file actions. |
| `upload_failed` | HTTP upload to printer port 18910 fails or the response is not success | `file_id` of the G-code | Next successful upload of that file | |
| `connection_lost` | The link leaves `online` and is not back within 15 s | singleton | Link is `online` again | A silent disconnect is itself noticed after 15 s without a byte from the printer ([protocol.md §5](../docs/protocol.md)). Not raised when the reason is `credentials_rejected`, which has its own kind. |
| `credentials_rejected` | CONNACK return code 4 or 5 for credentials the bridge has just fetched | singleton | Link is `online` again | The bridge first fetches refused credentials again. Only a second refusal raises this. |

Rules:

1. `connection_lost` is debounced by 15 s, so a single reconnect that succeeds within that time is not an error. While `connection_lost` is raised, no other kind is raised from MQTT data, because none arrives.
2. While the link is offline, an active job does **not** change status. Its fate is decided when the link returns (docs/jobs.md §6). This keeps `print.job` from emitting a false `failed` on a Wi-Fi blip.
3. Camera problems are not printer errors. They are reported by `GET /api/v2/camera`.
4. `message` for `print_paused_by_printer` is the printer's text verbatim. It is external input, so the UI must render it as text, never as HTML.

## 6. Matching printer reports to a job

The printer does not echo the bridge's job id, and a reply to `print/start` is weak evidence: whether replies carry the request's msgid is unverified (docs/protocol.md §8.6). Ownership is decided like this:

1. When a job enters `starting` (the moment `print/start` is published, jobs.md §3), the bridge stores on the job row `printer_filename`, `start_requested_at` and a **start baseline**: the last observed `PrinterPhase`, report filename and `taskid`. The row survives a restart, so reconciliation (jobs.md §6) uses the same rules.
2. A report is **evidence for this start** only when all of these hold:
   - it was received after `start_requested_at`;
   - its filename equals `printer_filename`;
   - it differs from the baseline: its phase or filename is not the baseline's, or it carries a `taskid` that is not the baseline `taskid`. A report without a `taskid`, such as `info/report`, never differs by `taskid`. Neither does a terminal report when the baseline has no `taskid`: it may be the old print naming itself for the first time;
   - its phase is not `idle`, `busy` or `unknown`.

   The baseline rule exists because the printer keeps repeating the previous print's terminal `project.state` and filename in `info/report` after it ends, and a print may start from the phases `finished`, `cancelled` and `failed`. A reprint of the same file would otherwise read the old `finished` and close as `completed` before the printer moved.
3. The first piece of evidence within 90 s confirms the start, whatever its phase: `preparing`, `printing`, `resuming`, `pausing`/`paused` (the printer paused at once, or the pause fell between two 3 s polls), `stopping`, or a terminal phase (the printer cancelled or failed the print right away). The job then moves by the phase table in jobs.md §2, so `starting` can go straight to `paused`, `completed`, `cancelled` or `failed`. The `taskid` from that report is stored on the job, because pause, resume and stop need it. A `buried/report` `PrintStart` whose `task_name` is the job's file, with or without its extension, also confirms (→ `preparing`).
4. A running print the bridge sees while no job is active creates a job with origin `printer`, so prints started at the touchscreen are in the history too. While a job is `starting`, a report that is not evidence for it (for example the baseline `finished`) creates nothing. When the print of a job that ended as `print_start_unconfirmed` shows up later, the observed job links to it through `related_job_id`.
5. After the start is confirmed, `taskid` is the identity, or the file name when either side has no `taskid`. A report of another running print while a job is active means a different print. The old job becomes `lost`, and an observed job is created for the new one, linked through the old job's `related_job_id`.

## 7. Examples

Validated examples live in [`fixtures/v2/`](fixtures/v2/):

- `events-page.mcp-print.json`: an MCP print from `starting` through `completed`, with a printer pause in between. It is the page for `GET /api/v2/events?after=<cursor>` with no `type` or `origin` filter and the default `include_cleared=true`, so it holds the pause error's `raised` and `cleared` entries. Gaps in `seq` are entries of other jobs that the example leaves out.
- `events-page.empty-from-now.json`: the `start=now` bootstrap.
- `events-page.truncated.json`: a cursor from an old epoch.
