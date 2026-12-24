import { escape, page } from "./page";
import { partMoves, previewPicture, reviewPage, uploadPage } from "./pages";
import { askToSignIn, finishSignIn, SIGN_IN_PATH, signedIn, SignInError } from "./signin";
import { AuthorizationError, CimdFetchError, type ConsentDescription, type OAuthHelpers } from "@cloudflare/workers-oauth-provider";

export type AuthEnv = Env & { OAUTH_PROVIDER: OAuthHelpers };

/** The single owner of this server, whoever signs in as OWNER_ID. */
export const OWNER_ID = "owner";

// Only claude.ai, chatgpt.com (HTTPS) and local loopback callbacks (Claude
// Code, Codex CLI and other native MCP clients, RFC 8252) may receive a code.
const WEB_REDIRECT_HOSTS = new Set(["claude.ai", "claude.com", "chatgpt.com"]);
const LOCAL_REDIRECT_HOSTS = new Set(["localhost", "127.0.0.1", "[::1]", "::1"]);

export function checkRedirect(redirectUri: string): { allowed: boolean; host: string; isLocal: boolean } {
  let url: URL;
  try {
    url = new URL(redirectUri);
  } catch {
    return { allowed: false, host: redirectUri, isLocal: false };
  }
  const host = url.hostname.toLowerCase();
  if (WEB_REDIRECT_HOSTS.has(host) && url.protocol === "https:") return { allowed: true, host, isLocal: false };
  if (LOCAL_REDIRECT_HOSTS.has(host) && (url.protocol === "http:" || url.protocol === "https:")) {
    return { allowed: true, host: url.host, isLocal: true };
  }
  return { allowed: false, host: host || redirectUri, isLocal: false };
}

export const signInProblem = (error: SignInError) => page(error.status, `<title>Not signed in</title><h1>Not signed in</h1><p>${escape(error.message)}</p>`);

const notFound = () => new Response("Not found", { status: 404 });

function consentPage(details: ConsentDescription, handle: string, redirect: { host: string; isLocal: boolean }): string {
  const name = escape(details.clientName);
  const where = redirect.isLocal
    ? `a local client on your machine (<strong>${escape(redirect.host)}</strong>). Any program on that machine could be listening there`
    : `<strong>${escape(redirect.host)}</strong>`;
  return `<title>Connect ${name} to your 3D printer</title>
<h1>Allow ${name} to use your 3D printer?</h1>
<p>Access goes to ${where}.</p>
<p class="meta">It can see the printer, its camera and its files, slice models, send files, and pause or resume a print. Starting or cancelling a print always asks you to confirm.</p>
<form method="post">
  <input type="hidden" name="handle" value="${escape(handle)}">
  <div class="actions"><button class="primary" name="decision" value="approve">Allow</button> <button name="decision" value="deny">Deny</button></div>
</form>`;
}

async function authorize(request: Request, env: AuthEnv): Promise<Response> {
  const oauth = env.OAUTH_PROVIDER;

  if (!(await signedIn(request, env))) return askToSignIn(request, env);

  if (request.method === "GET") {
    const authRequest = await oauth.parseAuthRequest(request);
    const redirect = checkRedirect(authRequest.redirectUri);
    if (!redirect.allowed) {
      return page(400, `<p>This server only accepts connections from claude.ai, ChatGPT, or localhost, not from ${escape(redirect.host)}.</p>`);
    }
    const details = await oauth.describeConsent(authRequest);
    const consent = await oauth.beginConsent(authRequest);
    return page(200, consentPage(details, consent.handle, redirect), consent.headers);
  }

  if (request.method !== "POST") return new Response(null, { status: 405 });
  const form = await request.formData();
  const handle = String(form.get("handle") ?? "");
  if (form.get("decision") !== "approve") {
    const denied = await oauth.denyConsent(request, handle);
    return new Response(null, { status: 302, headers: denied.headers });
  }
  const approved = await oauth.approveConsent(request, handle, { scope: [] });
  const { redirectTo } = await oauth.completeAuthorization({
    request: approved.request,
    userId: OWNER_ID,
    metadata: { label: "Owner" },
    scope: approved.request.scope,
    props: {},
  });
  // End the POST here. Browsers can enforce form-action on every redirect,
  // including the hop back to the MCP client on another origin.
  const destination = escape(redirectTo);
  approved.headers.set("Referrer-Policy", "no-referrer");
  return page(200, `<title>Connected</title>
<meta http-equiv="refresh" content="0;url=${destination}">
<h1>Connecting…</h1>
<p>If this page stays open, <a href="${destination}">return to your client</a>.</p>`, approved.headers);
}

export const defaultHandler = {
  async fetch(request: Request, env: AuthEnv): Promise<Response> {
    const { pathname } = new URL(request.url);
    try {
      if (pathname === SIGN_IN_PATH) return await finishSignIn(request, env);
      if (pathname === "/authorize") return await authorize(request, env);
      const [, section, token] = pathname.split("/");
      if (section === "review" && token) return await reviewPage(request, env, token);
      if (section === "preview" && token) return await previewPicture(token);
      if (section === "toolpath" && token) return await partMoves(token);
      if (section === "upload" && token) return await uploadPage(request, token);
      return notFound();
    } catch (error) {
      if (error instanceof SignInError) return signInProblem(error);
      if (error instanceof AuthorizationError && error.redirectTo) return Response.redirect(error.redirectTo, 302);
      if (error instanceof AuthorizationError || error instanceof CimdFetchError) {
        const message = error instanceof AuthorizationError ? error.description : "This app could not be verified.";
        return page(400, `<p>${escape(message)}</p>`);
      }
      throw error;
    }
  },
};
