# UI inventory for the React rewrite

Source: the 1.0.0-rc2 web UI (`web/themes/default/index.html` 909 lines, `app.js` 5 057 lines, `style.css` 454 lines). The full inventory with line citations is in the ui-config report; this file is the keep/drop/improve decision list the redesign builds against.

Stack (settled): React + TypeScript + Vite + Tailwind v4.

Every endpoint named here is in `api/openapi.yaml`.

## 1. Hard constraints

1. **One self-contained HTML document.** Inline all JS and CSS. Do not use `<script src>` or `<link rel=stylesheet>`, because OrcaSlicer's Device tab webview reportedly loads no external assets (`bridge_endpoints.py:1379-1388`, upstream issue 29). Images come from same-origin API URLs or data URIs. Build with a single-file Vite plugin. A contract test asserts the constraint (moonraker-compat §5, test 7).
2. **Works inside OrcaSlicer's webview.** The webview is an old, frozen Chromium (`tests/test_plugin_js_es5.py:1-5`). The ES target and the CSS features must be checked against it before committing to Tailwind v4, which relies on cascade layers, `@property` and `color-mix()`. **OPEN (README D10):** the webview's Chromium version. If it is below Chromium 111, Tailwind v4 output needs a fallback build, or the project uses Tailwind v3.
3. **No native `confirm`/`prompt`/`alert`.** Their behaviour inside the webview is unverified, so use in-app dialogs.
4. **Server push, not polling.** One `EventSource` on `/api/v2/stream` (state snapshots + event log + job updates) replaces the 2 s `/api/state` poll and the SSE log ring buffer (`app.js:2774-2803, 1550-1557`).
5. **Every external string is rendered as text.** Filenames, `pause` messages, printer names, profile names and release notes are all external. Upstream injects them into `innerHTML` (ui-config report §6 #2). Release notes render as Markdown with raw HTML disabled.
6. **Every non-2xx response is an error.** The client reads `problem+json` and shows `title`/`detail` inline. Upstream's `post()` never checks `r.ok` (`app.js:1568`).
7. **Auth (if D1 is accepted).** The token is entered once and stored in `localStorage`. Inside OrcaSlicer, `X-Api-Key` is injected into `fetch`. `<img>` and `EventSource` URLs use `POST /api/v2/camera/stream-token`.

## 2. Screens

### Keep (rebuilt)

| Screen / element | v1 behaviour | API |
|---|---|---|
| **Header**: printer name, link badge, phase badge, active job chip, update dot | Link and phase are separate badges. Offline is not shown as "error". | `stream` (state) |
| **Banners**: connection lost / credentials rejected; printer pause reason with Anycubic wiki link | From `link` and `pause`, both rendered as text | `stream` |
| **Printer: plate** | The part drawn from its G-code, in its filament's colour: solid up to the current layer, a ghost above it, beside a scale of the layers. The camera (MJPEG `<img>`) takes its place while it runs. Light toggle; a change the printer has not reported yet counts as requested (`light.requested`). An empty plate asks for a file. | `jobs/{id}/preview`, `camera/stream`, `camera`, `printer/light`, `camera/capture`, `camera/reset` |
| **Printer: print** | When it ends, time left, name, phase or preparation step, percent and layer. Pause/Resume. Cancel uses an in-app dialog with `confirm: true`. After a print its part stays on the plate until the next one. | `stream` (job), `jobs/{id}/pause|resume|cancel` |
| **Printer: temperatures** | Current/target nozzle and bed, set and off | `printer/temperatures` |
| **Printer: speed mode** | Quiet/Normal/Sport. Shown only while printing, because it is a `print/update`. Not optimistic. | `printer/speed-mode` |
| **Printer: fan** | Slider 0-100 | `printer/fan` |
| **Printer: filament** | 4 spools: colour, material, profile, what is left, active/loading/unloading. Click opens the slot dialog. | `filament/slots` |
| **Files** | One list of stored files (models and G-code) with the part's picture, search, delete, upload by drop or click (`.3mf,.stl,.gcode`), and a **Prepare** action that creates a job. A tab shows printer storage (list, delete). | `files`, `printer/storage` |
| **Prepare / print dialog** (replaces the upstream filament/print-start dialog) | Preset selector (default Balanced Fast 0.20), material request per paint, slicing progress, result (time, grams, preview, mapping with ambiguity resolution), auto-levelling toggle. Two actions: **Send to printer** and **Print**. Print needs both checkboxes ("bed is clear", "plate is in place"), unchecked by default. | `presets`, `jobs`, `jobs/{id}`, `jobs/{id}/send`, `jobs/{id}/print` |
| **Slot dialog** | Material and colour (native `<input type=color>`; Pickr is dropped because it was not inlined, so it never worked in the Device tab), profile dropdown filtered by family, Load/Unload. Printer-side changes show "pending" until the printer reports them, and a rejection surfaces as an error. | `filament/slots/{i}` PATCH, `filament/slots/{i}/feed`, `filament/profiles` |
| **Filament profiles** (Settings) | User profile import (ZIP/JSON) with warnings, delete | `filament/profiles` |
| **History** (new) | Ended jobs: status, origin, duration, file, error, links to the file and "print again" (creates a new job) | `jobs?state=ended` |
| **History: log** (new, replaces the console for users) | Event log list with a filter (prints, errors), and printer errors with the wiki link | `events?start=oldest`, `stream` |
| **Settings: Preferences** | default preset, auto-levelling, vibration compensation, camera on print, delete after print, tip forming, printer filename style. Each field saves on change (PATCH), with no restart and no global Save button. | `preferences` |
| **Settings: Connection** | Read-only (host, port, model id, device id suffix, "managed by Nix") | `system` |
| **Settings: System** | Version, update status (docs/rewrite/update.md §5), slicer version | `system`, `system/update` |
| Language | English, with `Intl` for dates and numbers (README D11) | — |
| Theme | Light/dark following `prefers-color-scheme`, with a manual override | — |

### Drop

| Upstream element | Why |
|---|---|
| Printers panel, add-printer dialog, `/printer{N}` | Multi-printer is OUT |
| Plugin runtime (`window.KX`, about 830 lines), plugin settings dialogs, plugin cards | Plugin system is OUT |
| Spoolman, Obico, KXGauge, MQTT debug console | OUT |
| ACE dryer cards and dialog, auto-refill toggles | The live Kobra X reports `filament_mode: toolhead` with no ACE units (`api/fixtures/live-0.9.29/api_state.json`). These come back only if an ACE unit is ever reported. |
| Axis control (jog, home, motors off) | Not in the settled v1 scope list. It was also unsafe: enabled mid-print (`app.js:3325-3351`). |
| Connect/Disconnect header button | The supervisor reconnects by itself. Upstream's Disconnect sets state to error/offline (`bridge_endpoints.py:1456-1465`). |
| GridStack customisable dashboard, presets, hidden cards | A fixed responsive layout replaces it. About 470 lines of complexity (`app.js:2813-3278`). README D12. |
| Web-upload "made for Kobra X?" verify gate | Replaced by the `printer_model` check in G-code metadata, shown as a warning in the Prepare dialog |
| File-ready banner and "dialog vs bar" setting (`print_start_dialog`) | Replaced by the job flow: an upload creates nothing until "Prepare" |
| Console with raw RX/TX regex filters, log download | Replaced by the Events screen. Raw logs stay in the journal (`journalctl`). |
| Power (smart plug) button | Not in scope |
| Update "Install now" / docker clipboard | Our updater (update.md) |
| Poll-interval setting | Push replaces polling. The bridge→printer interval is fixed at 3 s. |

### Undecided (see README)

- **Object skip** (pre-print in the Prepare dialog, mid-print dialog with SVG): it exists upstream but is not in the settled scope (D5).

## 3. Fixes the redesign must not regress on (from ui-config report §6)

| # | Upstream defect | v1 rule |
|---|---|---|
| 1 | Credentials readable by any origin | No credential in any response. No `ACAO: *`. |
| 2 | Stored XSS through filenames and `pause_msg` | Text rendering only. A test uploads a file named `<img src=x onerror=alert(1)>.gcode`. |
| 3 | Controls enabled mid-print | Disabled by phase: feed and slot edit only when idle; speed mode only while printing; temperatures allowed (`print/update`); jog does not exist |
| 4 | Errors treated as success | Typed client: a non-2xx response throws a Problem |
| 5 | Plugin save wipes the printer name | PATCH semantics; the printer name is not user-editable in v1 |
| 6 | Restart on every save, toast storm | No restarts. Toasts are deduplicated by event id. Stream reconnect is silent for 10 s. |
| 10 | SSE replays the whole buffer on reconnect | `Last-Event-ID` = cursor |
| 11 | No colour picker in OrcaSlicer | Native colour input |
| 13 | Thumbnail in every poll | Thumbnails are separate, immutable URLs |
| 20 | Native dialogs | In-app dialogs |
| 21 | Malformed HTML, no ARIA, emoji icons | Semantic markup, labelled icon buttons, keyboard-reachable dialogs |

## 4. Accessibility and layout baseline

- Mobile (≤768 px): bottom navigation with Printer, Files, History and Settings. Desktop: the same four at the top.
- The OrcaSlicer Device tab is a mid-size panel, so the layout must work at about 900×600 without horizontal scroll.
- Status is never conveyed by colour alone (phase badges include text).
- Targets are at least 44 px. Focus is visible.
