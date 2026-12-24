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
import { previewPicture, reviewPage, uploadPage } from "../src/pages";
import { startSession } from "../src/signin";
import { fakeProvider } from "./fake-provider";
import { seal, unseal } from "../src/seal";
import { FILE, fakeBridge, file, JOB, job, refusal, state } from "./fake-bridge";

type Result = { content: { type: string; text?: string }[]; isError?: boolean; structuredContent?: unknown; _meta?: Record<string, string> };

/** A client talking HTTP to the real handler, with a simulated bridge behind it. */
async function connect(answers: Record<string, unknown> = {}, options: ClientOptions = {}, prepare?: (client: Client) => void, name = "test") {
  const fake = fakeBridge(answers);
  const bridge = new Bridge(fake.fetcher, env.BRIDGE_TOKEN);
  const events = createEvents(() => bridge);
  const handler = createMcpHandler(({ era }) => createServer(bridge, events, era));
  const url = new URL(env.MCP_RESOURCE);
  const transport = new StreamableHTTPClientTransport(url, {
    fetch: (input, init) => {
      const request = new Request(input, init);
      request.headers.set("Host", url.host);
      return handler(request, env, createExecutionContext());
    },
  });
  const client = new Client({ name, version: "1.0.0" }, options);
  prepare?.(client);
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
    expect(prepared.structuredContent).toMatchObject({ title: "Print phone-stand?", facts: expect.arrayContaining([["Time", "3 h 44 min"], ["Using", "Gray PLA, slot 1", "#757575"]]) });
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

  const withForms = { ...modern, capabilities: { elicitation: { form: {} } } };

  it("shows the card in claude.ai, which announces forms only", async () => {
    const { call, bridge } = await connect({ [`GET /jobs/${JOB}/preview`]: () => new Response("png") }, withForms);
    const { _meta, structuredContent } = await call("prepare_print", { job_id: JOB });
    expect(_meta!["printer/ticket"]).toBeTruthy();
    expect((structuredContent as { expires_at: number }).expires_at).toBeGreaterThan(Date.now());
    expect(structuredContent).toMatchObject({ message: expect.stringContaining("nothing happened yet") });
    const token = _meta!["printer/preview"]!.split("/preview/")[1]!;
    expect(await (await previewPicture(token, bridge)).text()).toBe("png");
    expect((await previewPicture(_meta!["printer/ticket"]!, bridge)).status).toBe(404);
  });

  it("asks in a form in a terminal, which has no cards", async () => {
    let answer: Record<string, boolean> = { bed_clear: true, plate_in_place: false };
    const { call, changes } = await connect({}, withForms, (client) =>
      client.setRequestHandler("elicitation/create", async ({ params }) => {
        expect(params).toMatchObject({
          message: "Print phone-stand?\n3 h 44 min, 73.3 g, Balanced Fast 0.20.\nWith gray PLA from slot 1.",
          requestedSchema: { properties: { bed_clear: { title: "The bed is clear" }, plate_in_place: { title: "The plate is in place" } } },
        });
        return { action: "accept", content: answer };
      }),
      "claude-code",
    );
    expect((await call("prepare_print", { job_id: JOB })).text).toMatch(/did not confirm/);
    expect(changes()).toEqual([]);
    answer = { bed_clear: true, plate_in_place: true };
    expect((await call("prepare_print", { job_id: JOB })).text).toMatch(/Sending phone-stand/);
    expect(changes()).toMatchObject([{ ...print, body: { confirmation: { confirmed_via: "mcp_elicitation" } } }]);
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

  it("gives no card ticket to a client that has neither", async () => {
    const { call } = await connect({}, modern);
    const prepared = await call("prepare_print", { job_id: JOB });
    expect(prepared._meta?.["printer/ticket"]).toBeUndefined();
    expect(prepared.text).toMatch(/review page/);
  });

  it("wants a choice when no slot fits, and prints from the chosen one", async () => {
    const entry = { ...job().slot_mapping!.entries[0]!, slot_index: null, candidates: [0, 1] };
    const { call, changes } = await connect({ [`GET /jobs/${JOB}`]: job({ slot_mapping: { ...job().slot_mapping!, status: "ambiguous", entries: [entry] } }) });
    const refused = await call("prepare_print", { job_id: JOB });
    expect(refused).toMatchObject({ isError: true, text: expect.stringContaining("PLA #FF7F32, slot 2") });
    const prepared = await call("prepare_print", { job_id: JOB, slots: [{ filament: 1, slot: 2 }] });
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
    const { _meta } = tools.find(({ name }) => name === "confirm_action")!;
    expect(_meta).toMatchObject({ ui: { visibility: ["app"] } });
  });

  it("show the printer on a card, which can be opened without a chat", async () => {
    const progress = { fraction: 0.417, layer: 96, total_layers: 410, elapsed_s: 1800, remaining_s: 2580 };
    const { client, call } = await connect({
      "GET /printer": state({ active_job_id: JOB, progress: progress as never, printer: { ...state().printer, phase: "printing" } }),
      [`GET /jobs/${JOB}`]: job({ status: "printing" }),
    });
    const { text, structuredContent } = await call("get_printer_status");
    expect(structuredContent).toMatchObject({ phase: "printing", print: { name: "phone-stand", progress_percent: 41, remaining: "43 min", remaining_s: 2580 } });
    // Some clients give the assistant only one of the two.
    expect(structuredContent).toMatchObject(JSON.parse(text));
    const { _meta } = (await client.listTools()).tools.find(({ name }) => name === "get_printer_status")!;
    expect(_meta!["openai/ui"]).toEqual({ entrypoints: [{ type: "global" }] });
    const { contents } = await client.readResource({ uri: (_meta!.ui as { resourceUri: string }).resourceUri });
    expect(contents[0]).toMatchObject({ mimeType: "text/html;profile=mcp-app" });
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
