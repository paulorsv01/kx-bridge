import { Client, StreamableHTTPClientTransport } from "@modelcontextprotocol/client";
import { env, exports } from "cloudflare:workers";
import { expect, it, vi } from "vitest";
import { startSession } from "../src/signin";
import { fakeProvider } from "./fake-provider";

const base = new URL(env.MCP_RESOURCE).origin;
const worker = exports.default as { fetch(request: Request): Promise<Response> };

// Catches regressions anywhere in connecting a client: the sign-in in front of the
// consent, the handoff page, code exchange, refresh, and /mcp with the issued token.
it("connects a client once the owner is signed in and allows it", async () => {
  const redirectUri = "https://chatgpt.com/connector_platform_oauth_redirect";
  const registered = await worker.fetch(
    new Request(`${base}/oauth/register`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ client_name: "ChatGPT", redirect_uris: [redirectUri], token_endpoint_auth_method: "none" }),
    }),
  );
  const { client_id } = (await registered.json()) as { client_id: string };
  const url = new URL(`${base}/authorize`);
  for (const [k, v] of Object.entries({ response_type: "code", client_id, redirect_uri: redirectUri, code_challenge: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM", scope: "offline_access", code_challenge_method: "S256", state: "s" })) {
    url.searchParams.set(k, v);
  }
  const provider = vi.spyOn(globalThis, "fetch").mockImplementation(fakeProvider(env.OWNER_ID).fetcher);
  const stranger = await worker.fetch(new Request(url, { redirect: "manual" }));
  expect(stranger.headers.get("Location")).toContain(env.OIDC_ISSUER);
  provider.mockRestore();
  const session = (await startSession(env)).split(";")[0]!;
  const consent = await worker.fetch(new Request(url, { headers: { Cookie: session } }));
  expect(consent.status).toBe(200);
  const html = await consent.text();
  expect(html).toMatch(/always asks you to confirm/);
  const handle = /name="handle" value="([^"]+)"/.exec(html)![1]!;
  const consentCookie = consent.headers.getSetCookie().map((c) => c.split(";")[0]).join("; ");
  const cookie = `${session}; ${consentCookie}`;

  const unsigned = await worker.fetch(
    new Request(url, { method: "POST", headers: { Cookie: consentCookie }, body: new URLSearchParams({ handle, decision: "approve" }) }),
  );
  expect(unsigned.status).toBe(403);
  const approved = await worker.fetch(
    new Request(url, { method: "POST", redirect: "manual", headers: { Cookie: cookie }, body: new URLSearchParams({ handle, decision: "approve" }) }),
  );
  // A redirect chain from the form POST can be blocked on the final hop to the client.
  expect(approved.status).toBe(200);
  expect(approved.headers.has("Location")).toBe(false);
  expect(approved.headers.get("Referrer-Policy")).toBe("no-referrer");
  const handoff = await approved.text();
  const link = /<a href="([^"]+)"/.exec(handoff)![1]!;
  expect(handoff).toContain(`http-equiv="refresh" content="0;url=${link}"`);
  const returned = new URL(link.replace(/&#(\d+);/g, (_, code) => String.fromCharCode(Number(code))));
  expect(returned.origin + returned.pathname).toBe(redirectUri);
  expect(returned.searchParams.get("state")).toBe("s");
  const code = returned.searchParams.get("code")!;

  const exchange = (fields: Record<string, string>) =>
    worker.fetch(new Request(`${base}/oauth/token`, { method: "POST", body: new URLSearchParams({ client_id, ...fields }) }));
  const issued = await exchange({ grant_type: "authorization_code", code, redirect_uri: redirectUri, code_verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk" });
  expect(issued.status).toBe(200);
  const { refresh_token } = (await issued.json()) as { refresh_token: string };
  expect(refresh_token).toBeTruthy();
  const refreshed = await exchange({ grant_type: "refresh_token", refresh_token });
  expect(refreshed.status).toBe(200);
  const { access_token } = (await refreshed.json()) as { access_token: string };

  const transport = new StreamableHTTPClientTransport(new URL(env.MCP_RESOURCE), {
    // Real requests carry Host; a Request built in workerd does not, and the MCP handler checks it.
    fetch: (input, init) => {
      const request = new Request(input, init);
      request.headers.set("Host", new URL(env.MCP_RESOURCE).host);
      return worker.fetch(request);
    },
    requestInit: { headers: { Authorization: `Bearer ${access_token}` } },
  });
  const client = new Client({ name: "test", version: "1.0.0" });
  await client.connect(transport);
  const { tools } = await client.listTools();
  expect(tools.map((t) => t.name)).toContain("get_printer_status");
  await client.close();
});
