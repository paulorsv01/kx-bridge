import { env } from "cloudflare:workers";
import { OAuthProvider } from "@cloudflare/workers-oauth-provider";
import { createMcpHandler } from "agents/mcp/server";
import { type AuthEnv, defaultHandler, signInProblem } from "./auth";
import { PART_SCRIPT_PATH } from "./card";
import { defaultBridge } from "./connection";
import { createEvents } from "./events";
import { APP_SCRIPT_PATH } from "./frame";
import { createServer } from "./mcp";
import { SignInError } from "./signin";
import { isWeb, web } from "./web";
import appScript from "./ui/mcp-app.vendor.js";
import partScript from "./ui/part.vendor.js";

const scripts = new Map([
  [APP_SCRIPT_PATH, appScript],
  [PART_SCRIPT_PATH, partScript],
]);

const events = createEvents(defaultBridge);
const mcpHandler = createMcpHandler(() => createServer(defaultBridge(), events));

const provider = new OAuthProvider<AuthEnv>({
  apiRoute: "/mcp",
  apiHandler: { fetch: (request: Request, env: Env, ctx: ExecutionContext) => mcpHandler(request, env, ctx) },
  defaultHandler,
  authorizeEndpoint: "/authorize",
  tokenEndpoint: "/oauth/token",
  clientRegistrationEndpoint: "/oauth/register",
  clientIdMetadataDocumentEnabled: true,
  scopesSupported: ["offline_access"],
  // A connection lives while it is used: each refresh extends it by 90 days.
  refreshTokenTTL: 90 * 24 * 3600,
  refreshTokenIdleTTL: 90 * 24 * 3600,
  resourceMetadata: { resource: env.MCP_RESOURCE },
});

export default {
  async fetch(request: Request, env: AuthEnv, ctx: ExecutionContext) {
    const { pathname } = new URL(request.url);
    const script = scripts.get(pathname);
    if (script) {
      // The card runs in the chat client's sandbox, on another origin.
      return new Response(script, {
        headers: { "Content-Type": "text/javascript", "Access-Control-Allow-Origin": "*", "Cache-Control": "public, max-age=3600" },
      });
    }
    if (isWeb(pathname)) {
      return web(request, env).catch((error) => {
        if (error instanceof SignInError) return signInProblem(error);
        throw error;
      });
    }
    return provider.fetch(request, env, ctx);
  },
};
