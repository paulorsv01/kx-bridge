import { Client, type ClientOptions, StreamableHTTPClientTransport } from "@modelcontextprotocol/client";
import { EventsClientExtension } from "@modelcontextprotocol/client/ext/events";
import { createMcpHandler } from "agents/mcp/server";
import { createExecutionContext } from "cloudflare:test";
import { env } from "cloudflare:workers";
import { describe, expect, it, vi } from "vitest";
import { colorName } from "../src/actions";
import { Bridge } from "../src/bridge";
import { createEvents } from "../src/events";
import { createServer } from "../src/mcp";
import { partMoves, previewPicture, reviewPage, uploadPage } from "../src/pages";
import { startSession } from "../src/signin";
import { fakeProvider } from "./fake-provider";
import { seal, unseal } from "../src/seal";
import type { Job, PrinterState } from "../src/bridge";
import { FILE, fakeBridge, file, JOB, job, refusal, state } from "./fake-bridge";

type Result = { content: { type: string; text?: string }[]; isError?: boolean; structuredContent?: unknown; _meta?: Record<string, string> };

/** A client talking HTTP to the real handler, with a simulated bridge behind it. */
async function connect(answers: Record<string, unknown> = {}, options: ClientOptions = {}) {
  const fake = fakeBridge(answers);
  const bridge = new Bridge(fake.fetcher, env.BRIDGE_TOKEN);
  const events = createEvents(() => bridge);
  const handler = createMcpHandler(() => createServer(bridge, events));
  const url = new URL(env.MCP_RESOURCE);
  const transport = new StreamableHTTPClientTransport(url, {
    fetch: (input, init) => {
      const request = new Request(input, init);
      request.headers.set("Host", url.host);
      return handler(request, env, createExecutionContext());
    },
  });
  const client = new Client({ name: "test", version: "1.0.0" }, options);
  await client.connect(transport);
  const call = async (name: string, args: Record<string, unknown> = {}) => {
    const result = (await client.callTool({ name, arguments: args })) as Result;
    return { ...result, text: result.content[0]?.text ?? "" };
  };
  return { client, call, bridge, ...fake };
}

const modern: ClientOptions = { versionNegotiation: { mode: "auto" } };
const print = { route: `POST /jobs/${JOB}/print` };
const linkIn = (text: string) => /\((https:[^)]+)\)/.exec(text)![1]!;
const tokenIn = (text: string) => linkIn(text).split("/review/")[1]!;

describe("printing needs the owner", () => {
  it("prepares without touching the printer, and prints when the card confirms", async () => {
    const { call, changes } = await connect();
    const prepared = await call("prepare_print", { job_id: JOB });
    expect(prepared.structuredContent).toMatchObject({ kind: "print", job_id: JOB, name: "phone-stand", facts: expect.arrayContaining([["Time", "3 h 44 min"], ["Using", "Gray PLA, slot 1", "#757575"]]) });
    expect(changes()).toEqual([]);
    const ticket = prepared._meta!["printer/ticket"]!;
    // What the model can read must not be enough to confirm.
    expect(JSON.stringify([prepared.content, prepared.structuredContent])).not.toContain(ticket);
    expect((await call("confirm_action", { ticket: tokenIn(prepared.text), checked: 2 })).isError).toBe(true);
    expect((await call("confirm_action", { ticket, checked: 1 })).isError).toBe(true);
    expect(changes()).toEqual([]);

    expect((await call("confirm_action", { ticket, checked: 2 })).text).toMatch(/The print starts when it arrives/);
    expect(changes()).toEqual([
      { ...print, body: { slice_id: "slice_1", confirmation: { bed_clear: true, plate_in_place: true, confirmed_via: "mcp_review" } } },
    ]);
  });

  it.each([
    ["a client that announces nothing", {}],
    ["claude.ai, which announces only its forms", { ...modern, capabilities: { elicitation: { form: {} } } }],
  ])("asks on the card and the review page in %s", async (_, options) => {
    const { call } = await connect({}, options);
    const { _meta, structuredContent, text } = await call("prepare_print", { job_id: JOB });
    expect(_meta!["printer/ticket"]).toBeTruthy();
    expect(text).toMatch(/review page/);
    expect((structuredContent as { expires_at: number }).expires_at).toBeGreaterThan(Date.now());
    expect(structuredContent).toMatchObject({ message: expect.stringContaining("nothing happened yet") });
  });

  // Catches a question that closes the card of the running print, and that the bridge would refuse anyway.
  it("asks for no print while another one runs", async () => {
    const { call } = await connect({ "GET /printer": state({ active_job_id: "job_01JFZ8Q4M2X7T4" }) });
    expect(await call("prepare_print", { job_id: JOB })).toMatchObject({ isError: true, text: expect.stringContaining("job_01JFZ8Q4M2X7T4 is printing") });
  });

  it.each([
    ["#212721", "black"],
    ["#F9F9F9", "white"],
    ["#757575", "gray"],
    ["#FF7F32", "orange"],
    ["#6B3A1E", "brown"],
    ["#C1121F", "red"],
    ["#F4C0D1", "pink"],
    ["#2850E0", "blue"],
  ])("calls %s %s", (hex, name) => expect(colorName(hex)).toBe(name));

  it("wants a choice when no slot fits, and prints from the chosen one", async () => {
    const entry = { ...job().slot_mapping!.entries[0]!, slot_index: null, candidates: [0, 1] };
    const { call, changes } = await connect({ [`GET /jobs/${JOB}`]: job({ slot_mapping: { ...job().slot_mapping!, status: "ambiguous", entries: [entry] } }) });
    const refused = await call("prepare_print", { job_id: JOB });
    expect(refused).toMatchObject({ isError: true, text: expect.stringContaining("PLA #FF7F32, slot 2") });
    const prepared = await call("prepare_print", { job_id: JOB, slots: [{ filament: 1, slot: 2 }] });
    expect(prepared.structuredContent).toMatchObject({ colors: ["#FF7F32"] });
    await call("confirm_action", { ticket: prepared._meta!["printer/ticket"], checked: 2 });
    expect(changes()).toMatchObject([{ body: { slot_mapping: [{ paint_index: 0, slot_index: 1 }] } }]);
  });

  it("does not cancel before the owner confirms", async () => {
    const { call, changes } = await connect({ "GET /printer": state({ active_job_id: JOB }), [`GET /jobs/${JOB}`]: job({ status: "printing" }) });
    const prepared = await call("prepare_cancel");
    expect(changes()).toEqual([]);
    await call("confirm_action", { ticket: prepared._meta!["printer/ticket"], checked: 0 });
    expect(changes()).toEqual([{ route: `POST /jobs/${JOB}/cancel`, body: { confirm: true } }]);
  });
});

describe("the review page", () => {
  const post = (url: string, fields: Record<string, string>, headers: Record<string, string> = {}) =>
    new Request(url, { method: "POST", body: new URLSearchParams(fields), headers: { Origin: new URL(url).origin, ...headers } });

  it("prints only for the signed-in owner, with every box ticked", async () => {
    const { call, bridge, changes } = await connect();
    const link = linkIn((await call("prepare_print", { job_id: JOB })).text);
    const visit = (request: Request) => reviewPage(request, env, link.split("/review/")[1]!, bridge);
    const boxes = { check0: "on", check1: "on" };
    const Cookie = (await startSession(env)).split(";")[0]!;

    const provider = vi.spyOn(globalThis, "fetch").mockImplementation(fakeProvider(env.OWNER_ID).fetcher);
    expect((await visit(new Request(link))).headers.get("Location")).toContain(env.OIDC_ISSUER);
    provider.mockRestore();
    await expect(visit(post(link, boxes))).rejects.toMatchObject({ status: 403 });
    expect((await visit(post(link, { check0: "on" }, { Cookie }))).status).toBe(422);
    expect((await visit(post(link, boxes, { Cookie, Origin: "https://evil.example" }))).status).toBe(403);
    expect(changes()).toEqual([]);

    expect((await visit(post(link, boxes, { Cookie }))).status).toBe(200);
    expect(changes()).toMatchObject([{ ...print, body: { confirmation: { confirmed_via: "mcp_review" } } }]);
  });

  it("escapes names that came from a file", async () => {
    const { call, bridge } = await connect({ [`GET /jobs/${JOB}`]: job({ name: "<script>alert(1)</script>" }) });
    const token = tokenIn((await call("prepare_print", { job_id: JOB })).text);
    expect(await (await reviewPage(new Request("https://x/review", { headers: { Cookie: (await startSession(env)).split(";")[0]! } }), env, token, bridge)).text()).not.toContain("<script>");
  });
});

it("opens a sealed token only for its purpose, unchanged and in time", async () => {
  const token = await seal("card", { job: 1 }, 60_000);
  expect(await unseal("card", token)).toEqual({ job: 1 });
  expect(await unseal("review", token)).toBeUndefined();
  expect(await unseal("card", `x${token}`)).toBeUndefined();
  expect(await unseal("card", await seal("card", 1, -1))).toBeUndefined();
});

describe("getting a model in", () => {
  it("passes an upload through, with the bridge's token and only on a valid link", async () => {
    const { call, bridge, calls } = await connect({ "POST /files": file });
    const { link } = JSON.parse((await call("create_upload_link")).text) as { link: string };
    const form = new FormData();
    form.append("file", new File(["mesh"], "stand.stl"));
    const answer = await uploadPage(new Request(link, { method: "POST", body: form }), link.split("/upload/")[1]!, bridge);
    expect(await answer.json()).toEqual({ file_id: FILE, filename: "phone-stand.stl", kind: "model_stl" });
    const upload = calls.at(-1)!;
    expect(upload.headers.get("Authorization")).toBe("Bearer test-bridge-token");
    expect(upload.headers.get("Content-Type")).toMatch(/^multipart\/form-data; boundary=/);
    expect(upload.body).toContain("mesh");
    expect((await uploadPage(new Request(link), "forged.token", bridge)).status).toBe(410);
  });

  it("waits for the slice and tells its time and filament", async () => {
    let reads = 0;
    const { call, changes } = await connect({
      "POST /jobs": job({ status: "slicing", slice: null }),
      [`GET /jobs/${JOB}`]: () => job(reads++ ? {} : { status: "slicing", slice: null }),
    });
    const result = JSON.parse((await call("create_job", { file_id: FILE, material: "PLA", color: "#ff7f32" })).text);
    expect(result).toMatchObject({ job_id: JOB, status: "ready", estimated_time: "3 h 44 min", filament_grams: 73.3 });
    expect(changes()).toEqual([{ route: "POST /jobs", body: { file_id: FILE, plate: 1, materials: [{ material: "PLA", color: "#FF7F32" }] } }]);
  });
});

describe("events", () => {
  const page = (events: unknown[], cursor: string) => ({ events, cursor, has_more: false, truncated: false, next_poll_ms: 1_000 });
  const entry = {
    event_id: "evt_1",
    occurred_at: "2026-12-23T18:00:00.000Z",
    type: "print.job",
    data: { job_id: JOB, origin: "mcp", status: "completed", previous_status: "printing", name: "phone-stand", progress: 1, estimated_remaining_s: 0, error: null },
  };

  it("starts from now, follows the bridge's cursor and asks only for this server's prints", async () => {
    const following = new EventsClientExtension({ pollIntervalFloorMs: 1 });
    let polls = 0;
    const { client, calls } = await connect(
      { "GET /events": () => (polls++ === 0 ? page([], "c0") : page(polls === 2 ? [entry] : [], `c${polls}`)) },
      { ...modern, extensions: [following] },
    );
    const subscription = await following.subscribe({ name: "print.job", delivery: "poll" });
    for await (const event of subscription) {
      expect(event).toMatchObject({ eventId: "evt_1", data: { status: "completed" } });
      break;
    }
    await client.close();
    const reads = calls.filter(({ route }) => route === "GET /events").map(({ query }) => query);
    expect(reads[0]).toMatchObject({ type: "print.job", origin: "mcp" });
    expect(reads[0]).not.toHaveProperty("after");
    expect(reads[1]).toMatchObject({ after: "c0", origin: "mcp" });
  });
});

describe("tools", () => {
  it("mark what they do, and keep the confirmation out of the assistant's reach", async () => {
    const { client } = await connect();
    const { tools } = await client.listTools();
    for (const { name, annotations } of tools) expect(annotations, name).toMatchObject({ readOnlyHint: expect.any(Boolean), destructiveHint: expect.any(Boolean) });
    for (const app of ["confirm_action", "follow_print"]) expect(tools.find(({ name }) => name === app)!._meta).toMatchObject({ ui: { visibility: ["app"] } });
  });

  const active = (status: Job["status"], phase: PrinterState["printer"]["phase"], changes: Partial<Job> = {}) => ({
    "GET /printer": state({ active_job_id: JOB, printer: { ...state().printer, phase } }),
    [`GET /jobs/${JOB}`]: job({ status, ...changes }),
  });

  // Catches a card for each look the assistant takes by itself.
  it("open a card only to decide or to show the printer, and always the same one", async () => {
    const { client } = await connect();
    const { tools } = await client.listTools();
    const cards = tools.flatMap(({ name, _meta }) => {
      const uri = (_meta?.ui as { resourceUri?: string } | undefined)?.resourceUri;
      return uri ? [[name, uri]] : [];
    });
    expect(cards.map(([name]) => name).sort()).toEqual(["prepare_cancel", "prepare_print", "show_printer"]);
    expect(new Set(cards.map(([, uri]) => uri)).size).toBe(1);
    expect(tools.find(({ name }) => name === "show_printer")!._meta!["openai/ui"]).toEqual({ entrypoints: [{ type: "global" }] });
    const page = async (uri: string) => (await client.readResource({ uri })).contents[0] as { mimeType: string; text: string };
    const current = await page(cards[0]![1]!);
    expect(current).toMatchObject({ mimeType: "text/html;profile=mcp-app", _meta: { ui: { csp: { connectDomains: [new URL(env.MCP_RESOURCE).origin] } } } });
    // Older conversations still ask for these.
    for (const name of ["confirm", "confirm-v2", "status"]) expect((await page(`ui://printer/${name}.html`)).text).toBe(current.text);
  });

  it("give the assistant the printer's status in text and in data", async () => {
    const progress = { fraction: 0.417, layer: 96, total_layers: 410, elapsed_s: 1800, remaining_s: 2580 };
    const { call } = await connect({ ...active("printing", "printing"), "GET /printer": state({ active_job_id: JOB, progress: progress as never, printer: { ...state().printer, phase: "printing" } }) });
    const { text, structuredContent } = await call("get_printer_status");
    expect(structuredContent).toMatchObject({ phase: "printing", print: { name: "phone-stand", progress_percent: 41, remaining: "43 min", remaining_s: 2580 } });
    // Some clients give the assistant only one of the two.
    expect(structuredContent).toMatchObject(JSON.parse(text));
  });

  type Part = { built: number | null; colors: string[]; moves: string; picture: string };
  const follow = async (answers: Record<string, unknown>) =>
    (await (await connect(answers)).call("follow_print", { job_id: JOB })).structuredContent as { job: Record<string, unknown>; part: Part | null };
  const followed = async (answers: Record<string, unknown>) => (await follow(answers)).job;
  const confirmation = { bed_clear: true, plate_in_place: true, confirmed_via: "mcp_review", confirmed_at: "2026-12-23T18:00:00.000Z" } as const;

  // Catches a card that takes the end of the print before for the end of its own.
  it.each<[string, Job["status"], PrinterState["printer"]["phase"], Partial<Job>, string]>([
    ["sent to print while the printer shows the last print", "sending", "finished", { confirmation }, "sending"],
    ["started, not yet reported", "starting", "cancelled", { confirmation }, "sending"],
    ["only copied to the printer", "sending", "finished", {}, "ready"],
    ["stored on the printer", "sent", "finished", {}, "ready"],
    ["stopping", "printing", "stopping", { confirmation }, "cancelling"],
  ])("follow a job by its own state: %s", async (_, status, phase, changes, expected) => {
    expect((await followed(active(status, phase, changes))).state).toBe(expected);
  });

  it("follow a job to its end, whatever prints now", async () => {
    const ended = { status: "completed", started_at: "2026-12-23T18:00:00.000Z", ended_at: "2026-12-23T21:09:10.000Z" } as const;
    const answers = { "GET /printer": state({ active_job_id: "job_01JFZ8Q4M2X7T4", printer: { ...state().printer, phase: "stopping" } }), [`GET /jobs/${JOB}`]: job(ended) };
    expect(await followed(answers)).toMatchObject({ state: "completed", took: "3 h 9 min" });
  });

  // Catches "0 min left" on a print that just began.
  it.each<[Job["status"], number | null]>([["preparing", 7200], ["printing", 0], ["printing", null]])("say no time left when %s with %s s", async (status, remaining_s) => {
    const progress = { fraction: 0, layer: null, total_layers: null, remaining_s };
    expect(await followed(active(status, status as "printing", { progress }))).toMatchObject({ remaining: null, remaining_s: null });
  });

  // Catches a part drawn as finished before it is, or not growing with its layers.
  it.each<[Job["status"], Job["progress"], number | null]>([
    ["ready", null, null],
    ["preparing", { fraction: 0.02, layer: 1, total_layers: 160, remaining_s: null }, 0],
    ["printing", { fraction: 0.5, layer: 40, total_layers: 160, remaining_s: null }, 0.25],
    ["printing", { fraction: 0.5, layer: null, total_layers: null, remaining_s: null }, 0.5],
  ])("say how much of the part stands when %s with %o", async (status, progress, built) => {
    expect((await follow(active(status, "printing", { progress }))).part).toMatchObject({ built, colors: ["#757575"] });
  });

  // Catches a card without its part, and links that open more than they are for.
  it("link the part's moves and picture for the card alone", async () => {
    const answers = { ...active("printing", "printing"), [`GET /jobs/${JOB}/preview`]: () => new Response("png"), [`GET /files/${"b".repeat(64)}/toolpath`]: () => new Response("moves") };
    const { call, bridge } = await connect(answers);
    const { moves, picture } = (await follow(answers)).part!;
    const [toolpath, preview] = [moves.split("/toolpath/")[1]!, picture.split("/preview/")[1]!];
    const answer = await partMoves(toolpath, bridge);
    expect(await answer.text()).toBe("moves");
    expect(answer.headers.get("Access-Control-Allow-Origin")).toBe("*");
    expect(await (await previewPicture(preview, bridge)).text()).toBe("png");
    expect((await partMoves(preview, bridge)).status).toBe(404);
    expect((await previewPicture(toolpath, bridge)).status).toBe(404);
    expect(JSON.stringify(await call("show_printer"))).not.toMatch(/toolpath|preview/);
  });

  it("show no part of a print whose file is only on the printer", async () => {
    expect((await follow(active("printing", "printing", { file_id: null, slice: null }))).part).toBeNull();
  });

  it("have an icon that Claude accepts", async () => {
    const server = (await connect()).client.getServerVersion()!;
    expect(server.icons![0]!.src).toMatch(/^data:image\/png;base64,/);
    // Past about 16,000 characters Claude drops the whole description.
    expect(JSON.stringify(server).length).toBeLessThan(16_000);
  });

  it("say why the printer needs attention", async () => {
    const paused = state({ pause: { printer_code: 11402, message: "Filament runout", help_url: null, error_id: "err_1" } });
    expect(JSON.parse((await (await connect({ "GET /printer": paused })).call("get_printer_status")).text).problem).toBe("The printer paused by itself: Filament runout");
  });

  it("pass on the bridge's refusal, and say when it cannot be reached", async () => {
    const busy = await connect({ [`POST /jobs/${JOB}/send`]: refusal(409, "printer_offline", "the printer is offline") });
    expect(await busy.call("send_to_printer", { job_id: JOB })).toMatchObject({ isError: true, text: "the printer is offline (printer_offline)" });
    const invalid = Response.json({ type: "about:blank", title: "Validation failed", status: 422, code: "validation_failed", errors: [{ pointer: "/materials", message: "name the material to print with" }] }, { status: 422 });
    expect((await (await connect({ "POST /jobs": invalid })).call("create_job", { file_id: FILE })).text).toBe("materials: name the material to print with (validation_failed)");
    const down = await connect({ "GET /printer": () => { throw new TypeError("Network connection lost."); } });
    expect(await down.call("get_printer_status")).toMatchObject({ isError: true, text: expect.stringContaining("Cannot reach KX-Bridge") });
  });
});
