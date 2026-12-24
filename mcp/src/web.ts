// The bridge's own web interface, behind the owner's sign-in. The Worker holds
// the bridge's ui token, so the browser never sees it.
import type { Fetcher } from "./bridge";
import { page } from "./page";
import { askToSignIn, signedIn, startSession } from "./signin";

/** The interface is one document and this API. The rest of that listener stays out of reach. */
export const isWeb = (pathname: string) => pathname === "/" || pathname.startsWith("/api/v2/");

export async function web(request: Request, env: Env, bridge: Fetcher = env.BRIDGE_UI): Promise<Response> {
  const url = new URL(request.url);
  const reads = request.method === "GET" || request.method === "HEAD";
  // The session is a cookie, so only this site's own pages may change anything.
  if (!reads && request.headers.get("Origin") !== url.origin) return new Response("Forbidden", { status: 403 });

  if (!(await signedIn(request, env))) {
    return url.pathname === "/"
      ? askToSignIn(request, env)
      : Response.json({ type: "about:blank", title: "Sign in again", status: 401, code: "unauthorized" }, { status: 401 });
  }

  const headers = new Headers(request.headers);
  for (const name of ["Cookie", "Origin", "Referer"]) headers.delete(name);
  headers.set("Authorization", `Bearer ${env.BRIDGE_UI_TOKEN}`);
  let answer: Response;
  try {
    // No time limit: the event stream and the camera stay open.
    answer = await bridge.fetch(`http://bridge${url.pathname}${url.search}`, {
      method: request.method,
      headers,
      body: reads ? undefined : request.body,
      redirect: "manual",
    });
  } catch (error) {
    console.error("bridge ui", request.method, url.pathname, error);
    return page(502, "<title>Not reachable</title><h1>Cannot reach the printer's server</h1><p>The home server, its tunnel or KX-Bridge is down.</p>");
  }
  if (url.pathname !== "/") return answer;
  // Each visit extends the session.
  const document = new Response(answer.body, answer);
  document.headers.append("Set-Cookie", await startSession(env));
  return document;
}
