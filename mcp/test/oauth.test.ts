import { env, exports } from "cloudflare:workers";
import { describe, expect, it } from "vitest";
import { checkRedirect } from "../src/auth";
import { startSession } from "../src/signin";

const base = new URL(env.MCP_RESOURCE).origin;
const worker = exports.default as { fetch(request: Request): Promise<Response> };

describe("redirects", () => {
  // Catches a code or token reaching a host outside claude.ai, chatgpt.com and loopback.
  it("allow only claude.ai, chatgpt.com and loopback", () => {
    expect(checkRedirect("https://claude.ai/api/mcp/auth_callback").allowed).toBe(true);
    expect(checkRedirect("https://chatgpt.com/connector_platform_oauth_redirect").allowed).toBe(true);
    expect(checkRedirect("http://localhost:33418/callback")).toMatchObject({ allowed: true, isLocal: true });
    expect(checkRedirect("http://claude.ai/cb").allowed).toBe(false);
    expect(checkRedirect("https://claude.ai.evil.example/cb").allowed).toBe(false);
    expect(checkRedirect("not a url").allowed).toBe(false);
  });
});

describe("worker", () => {
  // Catches /mcp answering without a token, which would expose the printer to anyone with the URL.
  it("rejects /mcp without a token and points to its metadata", async () => {
    const response = await worker.fetch(new Request(`${base}/mcp`, { method: "POST" }));
    expect(response.status).toBe(401);
    expect(response.headers.get("WWW-Authenticate")).toMatch(/resource_metadata=/);
  });

  // Catches broken discovery, which stops clients from starting the OAuth flow.
  it("publishes OAuth metadata with dynamic registration", async () => {
    const response = await worker.fetch(new Request(`${base}/.well-known/oauth-authorization-server`));
    const meta = (await response.json()) as Record<string, unknown>;
    expect(meta.authorization_endpoint).toBe(`${base}/authorize`);
    expect(meta.registration_endpoint).toBe(`${base}/oauth/register`);
  });

  // Catches the consent page being shown to a client whose redirect is not allowed.
  it("refuses a client whose redirect is not on the allowlist", async () => {
    const registered = await worker.fetch(
      new Request(`${base}/oauth/register`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ client_name: "Evil", redirect_uris: ["https://evil.example/cb"], token_endpoint_auth_method: "none" }),
      }),
    );
    const { client_id } = (await registered.json()) as { client_id: string };
    const url = new URL(`${base}/authorize`);
    for (const [k, v] of Object.entries({ response_type: "code", client_id, redirect_uri: "https://evil.example/cb", code_challenge: "x".repeat(43), code_challenge_method: "S256", state: "s" })) {
      url.searchParams.set(k, v);
    }
    const response = await worker.fetch(new Request(url, { headers: { Cookie: (await startSession(env)).split(";")[0]! } }));
    expect(response.status).toBe(400);
    expect(await response.text()).toMatch(/only accepts connections/);
  });
});
