// Pages for the owner's browser: the review page, for clients that show no
// card, and the upload page.
import { type Action, perform, type Review } from "./actions";
import { type Bridge, BridgeError } from "./bridge";
import { defaultBridge } from "./connection";
import { escape, page } from "./page";
import { unseal } from "./seal";
import { askToSignIn, signedIn } from "./signin";

const swatch = (value: string) => {
  const color = /#[0-9A-F]{6}\b/i.exec(value)?.[0];
  return color ? `<span class="swatch" style="background:${color}"></span>` : "";
};

const problem = (error: unknown) => {
  if (error instanceof BridgeError) return page(502, `<title>Not done</title><h1>Not done</h1><p>${escape(error.message)}</p>`);
  throw error;
};

export async function reviewPage(request: Request, env: Env, token: string, bridge: Bridge = defaultBridge()): Promise<Response> {
  const sealed = await unseal<{ action: Action; review: Review }>("review", token);
  if (!sealed) return page(410, "<title>Expired</title><h1>This link expired</h1><p>Ask the assistant to prepare it again.</p>");
  const { action, review } = sealed;
  if (!(await signedIn(request, env))) return askToSignIn(request, env);
  const form = (status: number, notice = "") =>
    page(
      status,
      `<title>${escape(review.title)}</title><h1>${escape(review.title)}</h1>
${notice && `<p role="alert"><strong>${escape(notice)}</strong></p>`}
<dl>${review.facts.map(([label, value]) => `<dt>${escape(label)}</dt><dd>${swatch(value)}${escape(value)}</dd>`).join("")}</dl>
${review.warnings.map((warning) => `<p>${escape(warning)}</p>`).join("")}
<form method="post">
${review.checks.map((check, i) => `<label><input type="checkbox" name="check${i}" required> ${escape(check)}</label>`).join("")}
<button class="primary">${escape(review.button)}</button>
</form>`,
    );
  if (request.method === "GET") return form(200);
  if (request.method !== "POST") return new Response(null, { status: 405 });
  // The cookie is SameSite=Lax, which no cross-site POST carries. This covers older browsers.
  if (request.headers.get("Origin") !== new URL(request.url).origin) return new Response("Forbidden", { status: 403 });
  const fields = await request.formData();
  if (!review.checks.every((_, i) => fields.has(`check${i}`))) return form(422, "Tick every box first.");
  try {
    const done = await perform(bridge, action, "mcp_review");
    return page(200, `<title>Done</title><h1>${escape(done)}</h1><p>You can close this page.</p>`);
  } catch (error) {
    return problem(error);
  }
}

/** The link itself is the permission. It can only store a file on the bridge, and only for a while. */
export async function uploadPage(request: Request, token: string, bridge: Bridge = defaultBridge()): Promise<Response> {
  if (!(await unseal("upload", token))) return page(410, "<title>Expired</title><h1>This upload link expired</h1><p>Ask the assistant for a new one.</p>");
  if (request.method === "GET") {
    return page(
      200,
      `<title>Upload a model</title><h1>Upload a model</h1>
<form method="post" enctype="multipart/form-data">
<label>File <input type="file" name="file" accept=".3mf,.stl,.gcode" required></label>
<button class="primary">Upload</button>
</form>
<p class="meta">.3mf, .stl or .gcode, up to 100 MB. Nothing prints from here.</p>`,
    );
  }
  const type = request.headers.get("Content-Type") ?? "";
  if (request.method !== "POST" || !request.body || !type.startsWith("multipart/form-data")) {
    return Response.json({ error: "POST the file as multipart/form-data, in a part named file." }, { status: 415 });
  }
  const browser = request.headers.get("Accept")?.includes("text/html");
  try {
    const file = await bridge.upload(request.body, type);
    if (browser) return page(200, `<title>Uploaded</title><h1>${escape(file.filename)} is uploaded</h1><p>Go back to the chat and say it is there.</p>`);
    return Response.json({ file_id: file.id, filename: file.filename, kind: file.kind });
  } catch (error) {
    if (browser || !(error instanceof BridgeError)) return problem(error);
    return Response.json({ error: error.message }, { status: 502 });
  }
}
