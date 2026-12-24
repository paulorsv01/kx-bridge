// The only module that talks to KX-Bridge: over the BRIDGE Workers VPC Service
// binding, to the bridge's MCP listener, with the mcp token. That listener
// serves only the operations this server may use. The moves of a part are the
// exception (connection.ts).
import type { components, operations } from "./bridge-api";

type Schemas = components["schemas"];
type Json<R> = R extends { content: { "application/json": infer T } } ? T : never;

export type Job = Schemas["Job"];
export type JobCreate = Schemas["JobCreate"];
export type PrintRequest = Schemas["PrintRequest"];
export type PrinterState = Schemas["PrinterState"];
export type Slot = Schemas["FilamentSlot"];
export type StoredFile = Schemas["StoredFile"];
export type SpeedMode = Schemas["SpeedMode"];
export type PresetCatalog = Schemas["PresetCatalog"];
export type EventsPage = Omit<Schemas["events-page"], "events"> & {
  events: { event_id: string; occurred_at: string; data: Record<string, unknown> }[];
};
type JobsPage = Json<operations["listJobs"]["responses"][200]>;
type FilesPage = Json<operations["listFiles"]["responses"][200]>;

/** `env.BRIDGE`, or a fake in tests. */
export type Fetcher = { fetch(url: string, init?: RequestInit): Promise<Response> };

/** Text the assistant can act on. `code` is the bridge's stable problem code. */
export class BridgeError extends Error {
  constructor(message: string, readonly code: string) {
    super(message);
  }
}

type Options = { query?: Record<string, string | number | boolean | undefined>; json?: unknown; body?: BodyInit; headers?: HeadersInit; timeoutMs?: number };

export class Bridge {
  constructor(private readonly fetcher: Fetcher, private readonly token: string) {}

  async #send(method: string, path: string, { query = {}, json, body, headers, timeoutMs = 10_000 }: Options = {}): Promise<Response> {
    // The service binding decides the real host.
    const url = new URL(`http://bridge/api/v2${path}`);
    for (const [name, value] of Object.entries(query)) if (value !== undefined) url.searchParams.set(name, String(value));
    const all = new Headers(headers);
    all.set("Authorization", `Bearer ${this.token}`);
    if (json !== undefined) all.set("Content-Type", "application/json");
    let response: Response;
    try {
      response = await this.fetcher.fetch(url.href, {
        method,
        headers: all,
        body: json === undefined ? body : JSON.stringify(json),
        signal: AbortSignal.timeout(timeoutMs),
      });
    } catch (error) {
      console.error("bridge", method, path, error);
      throw error instanceof DOMException && error.name === "TimeoutError"
        ? new BridgeError("KX-Bridge did not answer in time. Try again, and check the home server if it keeps happening.", "timeout")
        : new BridgeError("Cannot reach KX-Bridge. The home server, its tunnel or the bridge is down.", "unreachable");
    }
    if (response.ok) return response;
    const problem = (await response.json().catch(() => ({}))) as Partial<Schemas["Problem"]>;
    if (response.status === 401) {
      throw new BridgeError("KX-Bridge refused this server's token. The BRIDGE_TOKEN secret must match the bridge's mcp token.", "unauthorized");
    }
    // For a rejected request, the fields say more than the general text.
    const fields = problem.errors?.map(({ pointer, message }) => `${pointer.slice(1)}: ${message}`).join("; ");
    const what = fields || problem.detail || problem.title || `HTTP ${response.status}`;
    throw new BridgeError(problem.code ? `${what} (${problem.code})` : what, problem.code ?? "unknown");
  }

  async #json<T>(method: string, path: string, options?: Options): Promise<T> {
    return (await this.#send(method, path, options)).json();
  }

  printer = () => this.#json<PrinterState>("GET", "/printer");
  setLight = (on: boolean) => this.#send("POST", "/printer/light", { json: { on } });
  setSpeedMode = (mode: SpeedMode) => this.#send("POST", "/printer/speed-mode", { json: { mode } });
  /** The bridge waits up to 5 s for a frame. */
  snapshot = () => this.#send("GET", "/camera/snapshot").then((response) => response.arrayBuffer());

  files = (q: string | undefined, limit: number) => this.#json<FilesPage>("GET", "/files", { query: { q, limit } }).then((page) => page.files);
  file = (id: string) => this.#json<StoredFile>("GET", `/files/${id}`);
  /** Only for the web interface's listener. The time limit covers the body too. */
  toolpath = (id: string) => this.#send("GET", `/files/${id}/toolpath`, { timeoutMs: 60_000 });
  presets = () => this.#json<PresetCatalog>("GET", "/presets");
  /** `body` is a multipart form with one `file` part. It streams through. */
  upload = (body: ReadableStream, contentType: string) =>
    this.#json<StoredFile>("POST", "/files", { body, headers: { "Content-Type": contentType }, timeoutMs: 600_000 });

  jobs = (state: "active" | "ended", limit: number) =>
    this.#json<JobsPage>("GET", "/jobs", { query: { state, limit } }).then((page) => page.jobs);
  job = (id: string) => this.#json<Job>("GET", `/jobs/${id}`);
  createJob = (request: JobCreate) => this.#json<Job>("POST", "/jobs", { json: request });
  preview = (id: string) => this.#send("GET", `/jobs/${id}/preview`).then((response) => response.arrayBuffer());
  print = (id: string, request: PrintRequest) => this.#json<Job>("POST", `/jobs/${id}/print`, { json: request });
  /** One of the calls with no more to say than the job. */
  act = (id: string, action: "send" | "pause" | "resume" | "discard") => this.#json<Job>("POST", `/jobs/${id}/${action}`, { json: {} });
  cancel = (id: string) => this.#json<Job>("POST", `/jobs/${id}/cancel`, { json: { confirm: true } });

  events = (query: { type: string; after?: string; origin?: string; include_cleared?: boolean; limit?: number; max_age_ms?: number }) =>
    this.#json<EventsPage>("GET", "/events", { query });
}
