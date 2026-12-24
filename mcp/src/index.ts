import { env } from "cloudflare:workers";
import { OAuthProvider } from "@cloudflare/workers-oauth-provider";
import { createMcpHandler } from "agents/mcp/server";
import { type AuthEnv, defaultHandler, signInProblem } from "./auth";
import { APP_SCRIPT_PATH } from "./card";
import { defaultBridge } from "./connection";
import { createEvents } from "./events";
import { createServer } from "./mcp";
import { SignInError } from "./signin";
import { isWeb, web } from "./web";
import appScript from "./ui/mcp-app.vendor.js";

const events = createEvents(defaultBridge);
const mcpHandler = createMcpHandler(({ era }) => createServer(defaultBridge(), events, era));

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
    if (pathname === APP_SCRIPT_PATH) {
      // The card runs in the chat client's sandbox, on another origin.
      return new Response(appScript, {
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
