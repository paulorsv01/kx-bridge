// A KX-Bridge in memory: one printer, one sliced job. It records what it is
// asked to do, and answers with shapes typed by the bridge's own API.
import type { Fetcher, Job, PrinterState, StoredFile } from "../src/bridge";

const NOW = "2026-12-23T18:00:00.000Z";
export const JOB = "job_01JFZ8Q4M2X7T3";
export const FILE = "a".repeat(64);

export const state = (changes: Partial<PrinterState> = {}): PrinterState => ({
  link: { status: "online", reason: null, since: NOW, message: null },
  printer: { name: "Kobra X", model: "Anycubic Kobra X", firmware_version: null, phase: "idle", raw_state: "free", preparation_step: null },
  active_job_id: null,
  progress: null,
  temperatures: { nozzle: { current: 25, target: 0 }, bed: { current: 24, target: 0 } },
  fan: { part_cooling_percent: 0 },
  light: { on: null, brightness_percent: null, requested: null },
  speed_mode: { mode: "normal", raw: 2 },
  filament: {
    mode: "toolhead",
    active_slot: null,
    slots: ["#757575", "#FF7F32"].map((color, index) => ({
      index, color, status: "loaded", raw_status: 5, material: "PLA", material_family: "PLA", sku: null,
      remaining_percent: 80, spool_weight_g: null, profile: null, activity: "idle", is_active: false,
    })),
  },
  storage: null,
  pause: null,
  updated_at: NOW,
  ...changes,
});

export const job = (changes: Partial<Job> = {}): Job => ({
  id: JOB, origin: "mcp", status: "ready", name: "phone-stand", file_id: FILE, printer_filename: null,
  process_preset: "Balanced Fast 0.20 @Kobra X",
  slot_mapping: {
    status: "resolved",
    resolved_against: NOW,
    entries: [{ paint_index: 0, requested: { material: "PLA", color: "#757575" }, slot_index: 0, resolution: "best_color", delta_e: 0, candidates: [0] }],
  },
  slice: {
    slice_id: "slice_1", gcode_file_id: "b".repeat(64), process_preset: "Balanced Fast 0.20 @Kobra X", filament_presets: [], presets_revision: null,
    slicer_version: null, estimated_duration_s: 13_426, total_grams: 73.3, paints: [], layer_count: 880, layer_height_mm: 0.2, sliced_at: NOW, warnings: [],
  },
  confirmation: null, printer_task_id: null, progress: null, created_at: NOW, started_at: null, ended_at: null, error: null, last_error: null, related_job_id: null,
  ...changes,
});

export const file: StoredFile = {
  id: FILE, kind: "model_stl", filename: "phone-stand.stl", size_bytes: 4, uploaded_at: NOW, has_thumbnail: false,
  metadata: { type: "model", plates: 1, paints: [] },
};

type Call = { route: string; query: Record<string, string>; body: unknown; headers: Headers };
type Answers = Record<string, unknown>;

export function fakeBridge(answers: Answers = {}) {
  const calls: Call[] = [];
  const known: Answers = {
    "GET /printer": state(),
    [`GET /jobs/${JOB}`]: job(),
    [`GET /files/${FILE}`]: file,
    [`POST /jobs/${JOB}/print`]: job({ status: "sending" }),
    [`POST /jobs/${JOB}/cancel`]: job({ status: "printing" }),
    ...answers,
  };
  const fetcher: Fetcher = {
    async fetch(url, init = {}) {
      const { pathname, searchParams } = new URL(url);
      const route = `${init.method} ${pathname.replace("/api/v2", "")}`;
      const raw = init.body ? await new Response(init.body).text() : undefined;
      const headers = new Headers(init.headers);
      const isJson = headers.get("Content-Type") === "application/json";
      calls.push({ route, query: Object.fromEntries(searchParams), body: isJson ? JSON.parse(raw!) : raw, headers });
      let answer = known[route];
      if (typeof answer === "function") answer = answer();
      if (answer instanceof Response) return answer;
      return answer === undefined ? refusal(404, "not_found", "no such thing") : Response.json(answer);
    },
  };
  /** The calls that change something. */
  const changes = () => calls.filter(({ route }) => !route.startsWith("GET")).map(({ route, body }) => ({ route, body }));
  return { fetcher, calls, changes };
}

export const refusal = (status: number, code: string, detail: string) => Response.json({ type: "about:blank", title: code, status, code, detail }, { status });
