// Pages for the owner's browser: the review page, for clients that show no
// card, and the upload page.
import { type Action, perform, QUESTION, type Review } from "./actions";
import { type Bridge, BridgeError } from "./bridge";
import { LOOK, REVIEW_STYLE } from "./card";
import { defaultBridge, webBridge } from "./connection";
import { frameStyle } from "./frame";
import { escape, page } from "./page";
import { unseal } from "./seal";
import { askToSignIn, signedIn } from "./signin";

const swatch = (color?: string) => (color ? `<span class="swatch" style="background:${escape(color)}"></span>` : "");

/** A page in the clothes of the card. */
const cardPage = (status: number, name: string, detail: string, body: string) =>
  page(
    status,
    `<title>${escape(name)}</title><style>${frameStyle(LOOK)}${REVIEW_STYLE}
.card form { gap:16px; justify-items:stretch } .card .actions { margin:0 }</style>
<main class="card"><header><span class="icon">${LOOK.icon}</span><div class="names"><h1>${escape(name)}</h1><p>${escape(detail)}</p></div></header>${body}</main>`,
  );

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
    cardPage(
      status,
      review.name,
      QUESTION[review.kind],
      `<dl>${review.facts.map(([label, value, color]) => `<dt>${escape(label)}</dt><dd>${swatch(color)}${escape(value)}</dd>`).join("")}</dl>
${review.warnings.map((warning) => `<p class="notice" data-tone="warning">${escape(warning)}</p>`).join("")}
<form method="post">
<ul>${review.checks.map(({ label, hint }, i) => `<li><label><input type="checkbox" name="check${i}" required><b>${escape(label)}</b><small>${escape(hint)}</small></label></li>`).join("")}</ul>
${notice && `<p class="notice" data-tone="danger" role="alert">${escape(notice)}</p>`}
<div class="actions"><button class="button ${review.kind === "cancel" ? "danger" : "primary"}">${escape(review.button)}</button></div>
</form>`,
    );
  if (request.method === "GET") return form(200);
  if (request.method !== "POST") return new Response(null, { status: 405 });
  // The cookie is SameSite=Lax, which no cross-site POST carries. This covers older browsers.
  if (request.headers.get("Origin") !== new URL(request.url).origin) return new Response("Forbidden", { status: 403 });
  const fields = await request.formData();
  if (!review.checks.every((_, i) => fields.has(`check${i}`))) return form(422, "Tick every box first.");
  try {
    return cardPage(200, review.name, await perform(bridge, action), "<p>You can close this page.</p>");
  } catch (error) {
    if (error instanceof BridgeError) return cardPage(502, review.name, "Not done", `<p class="notice" data-tone="danger">${escape(error.message)}</p>`);
    throw error;
  }
}

/** The picture on the card, which runs on another origin and has no session: the link itself is the permission. */
export async function previewPicture(token: string, bridge: Bridge = defaultBridge()): Promise<Response> {
  const job = await unseal<string>("preview", token);
  const picture = job && (await bridge.preview(job).catch(() => undefined));
  if (!picture) return new Response(null, { status: 404 });
  return new Response(picture, {
    headers: { "Content-Type": "image/png", "Cache-Control": "private, max-age=900", "Cross-Origin-Resource-Policy": "cross-origin", "X-Content-Type-Options": "nosniff" },
  });
}

/** The moves of the part, which the card draws. A few MB, so they stream through. */
export async function partMoves(token: string, bridge: Bridge = webBridge()): Promise<Response> {
  const file = await unseal<string>("toolpath", token);
  const answer = file && (await bridge.toolpath(file).catch(() => undefined));
  const headers = { "Access-Control-Allow-Origin": "*", "X-Content-Type-Options": "nosniff" };
  if (!answer) return new Response(null, { status: 404, headers });
  return new Response(answer.body, { headers: { ...headers, "Content-Type": "application/octet-stream", "Cache-Control": "private, max-age=900" } });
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
