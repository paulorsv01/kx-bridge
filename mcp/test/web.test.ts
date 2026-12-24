import { env } from "cloudflare:workers";
import { expect, it, vi } from "vitest";
import { startSession } from "../src/signin";
import { isWeb, web } from "../src/web";
import { fakeProvider } from "./fake-provider";

const origin = new URL(env.MCP_RESOURCE).origin;

/** Answers everything, and keeps what reached it. */
function bridge() {
  const seen: { url: string; headers: Headers }[] = [];
  return {
    seen,
    fetch: async (url: string, init?: RequestInit) => {
      seen.push({ url, headers: new Headers(init?.headers) });
      return new Response("the interface");
    },
  };
}

const owner = async () => (await startSession(env)).split(";")[0]!;

// Catches the printer's interface answering a stranger who knows the address.
it("lets nobody through without the owner's sign-in", async () => {
  const target = bridge();
  vi.spyOn(globalThis, "fetch").mockImplementation(fakeProvider(env.OWNER_ID).fetcher);
  const page = await web(new Request(`${origin}/`), env, target);
  expect(page.headers.get("Location")).toContain(env.OIDC_ISSUER);
  expect((await web(new Request(`${origin}/api/v2/printer`), env, target)).status).toBe(401);
  const forged = new Request(`${origin}/api/v2/printer`, { headers: { Cookie: "__Host-owner=forged", Authorization: "Bearer guess" } });
  expect((await web(forged, env, target)).status).toBe(401);
  expect(target.seen).toEqual([]);
});

// Catches the session cookie leaking to the bridge, or its token to the browser.
it("passes the owner on with the bridge's own token", async () => {
  const [cookie, target] = [await owner(), bridge()];
  const answer = await web(new Request(`${origin}/api/v2/files?q=dock`, { headers: { Cookie: cookie } }), env, target);
  expect(await answer.text()).toBe("the interface");
  const [{ url, headers }] = target.seen as [{ url: string; headers: Headers }];
  expect(url).toBe("http://bridge/api/v2/files?q=dock");
  expect(headers.get("Authorization")).toBe("Bearer test-ui-token");
  expect(headers.get("Cookie")).toBeNull();
});

// Catches another site starting a print with the owner's cookie.
it("takes changes only from its own pages", async () => {
  const [Cookie, target] = [await owner(), bridge()];
  const print = (Origin: string) => web(new Request(`${origin}/api/v2/jobs/1/print`, { method: "POST", body: "{}", headers: { Cookie, Origin } }), env, target);
  expect((await print("https://evil.example")).status).toBe(403);
  expect(target.seen).toHaveLength(0);
  expect((await print(origin)).status).toBe(200);
});

// Catches the OrcaSlicer and MCP paths of the bridge becoming public.
it("serves the document and its API, nothing else of the bridge", () => {
  expect(["/", "/api/v2/printer"].every(isWeb)).toBe(true);
  expect(["/mcp", "/server/files/upload", "/printer/print/start", "/api/version"].some(isWeb)).toBe(false);
});
