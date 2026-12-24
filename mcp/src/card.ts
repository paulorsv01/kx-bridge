// The confirmation card, an MCP App. Text reaches the page through textContent
// only, because file names and printer messages come from outside.
import { BRAND, REVIEW_STYLE } from "./review";

export const CARD_URI = "ui://printer/confirm-v2.html";
/** Hosts cache the document by its address, and older conversations still ask for this one. */
export const OLD_CARD_URI = "ui://printer/confirm.html";
export const APP_SCRIPT_PATH = "/ui/mcp-app.js";
/** In the tool result's _meta, which hosts give to the card and not to the model. */
export const TICKET_META_KEY = "printer/ticket";
export const PREVIEW_META_KEY = "printer/preview";

export const cardHtml = (origin: string) => `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width"><meta name="color-scheme" content="light dark"><title>Confirm</title>
<style>:root{color-scheme:light dark}body{margin:0}${REVIEW_STYLE}</style></head>
<body><main class="review" id="card" aria-busy="true">
<header>${BRAND}<span class="expiry" id="expiry"></span></header>
<div class="part"><img id="preview" alt="" hidden><div><h1 id="title">Loading…</h1><dl id="facts"></dl></div></div>
<div id="warnings" style="display:contents"></div>
<ul id="checks" aria-label="Before it starts"></ul>
<div class="notice" id="status" role="status" hidden></div>
<div class="actions" id="actions" hidden><button class="decline" id="decline"></button><button class="primary" id="go" disabled></button></div>
</main><script type="module">
import { App, applyDocumentTheme, applyHostFonts, applyHostStyleVariables } from ${JSON.stringify(origin + APP_SCRIPT_PATH)};
const $ = (id) => document.getElementById(id);
const make = (tag, props = {}, ...children) => {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
};
const app = new App({ name: "Printer confirmation", version: "2.0.0" }, {}, { autoResize: true });
const style = (context) => {
  if (context?.theme) applyDocumentTheme(context.theme);
  if (context?.styles?.variables) applyHostStyleVariables(context.styles.variables);
  if (context?.styles?.css?.fonts) applyHostFonts(context.styles.css.fonts);
};
app.onhostcontextchanged = style;

const say = (text, tone = "") => {
  $("card").removeAttribute("aria-busy");
  $("status").hidden = false;
  $("status").dataset.tone = tone;
  $("status").textContent = text;
};
let timer;
/** A final state: nothing left to press, and the result stays on the card. */
const settle = (text, tone) => {
  clearInterval(timer);
  $("expiry").textContent = "";
  $("checks").hidden = $("actions").hidden = true;
  say(text, tone);
};
const tell = (text) => app.updateModelContext({ content: [{ type: "text", text }] }).catch(() => {});

let shown = false;
app.ontoolresult = (result) => {
  // A replayed result must not bring a used card back.
  if (shown) return;
  shown = true;
  const review = result.structuredContent;
  if (!review?.title) {
    $("title").textContent = "Nothing to confirm";
    return say(result.content?.[0]?.text ?? "The printer gave no answer.", "danger");
  }
  $("card").removeAttribute("aria-busy");
  $("title").textContent = review.title;
  $("facts").replaceChildren(...review.facts.flatMap(([label, value, color]) => {
    const cell = make("dd", {}, value);
    if (color) { const swatch = make("span", { className: "swatch" }); swatch.style.background = color; cell.prepend(swatch); }
    return [make("dt", {}, label), cell];
  }));
  $("warnings").replaceChildren(...review.warnings.map((text) => { const note = make("p", { className: "notice" }, text); note.dataset.tone = "warning"; return note; }));
  if (!(review.expires_at > Date.now())) return settle("This card expired. Ask for the print again.", "warning");
  const preview = result._meta?.[${JSON.stringify(PREVIEW_META_KEY)}];
  // A model without a picture still prints.
  if (preview) { $("preview").onload = () => { $("preview").hidden = false; }; $("preview").src = preview; }
  const ticket = result._meta?.[${JSON.stringify(TICKET_META_KEY)}];
  if (!ticket) return settle("This chat cannot confirm from the card. Use the review link in the message.", "warning");

  const boxes = review.checks.map(({ label, hint }) => {
    const box = make("input", { type: "checkbox", onchange: () => { $("go").disabled = !ready(); } });
    $("checks").append(make("li", {}, make("label", {}, box, make("b", {}, label), make("small", {}, hint))));
    return box;
  });
  const ready = () => boxes.every((box) => box.checked);
  const busy = (is) => { for (const control of [...boxes, $("decline")]) control.disabled = is; $("go").disabled = is || !ready(); };
  const cancelling = review.kind === "cancel";
  $("go").textContent = review.button;
  $("go").classList.toggle("danger", cancelling);
  $("decline").textContent = cancelling ? "Keep printing" : "Not now";
  $("actions").hidden = false;
  busy(false);

  const tick = () => {
    const minutes = Math.ceil((review.expires_at - Date.now()) / 60_000);
    if (minutes <= 0) return settle("This card expired. Ask for the print again.", "warning");
    $("expiry").dataset.soon = String(minutes <= 2);
    $("expiry").textContent = minutes > 1 ? "Expires in " + minutes + " min" : "Expires in under a minute";
  };
  tick();
  timer = setInterval(tick, 15_000);

  $("decline").onclick = () => {
    settle(cancelling ? "The print goes on." : "Not printed. The job is still ready.");
    tell("The owner declined on the card. Nothing happened.");
  };
  $("go").onclick = async () => {
    clearInterval(timer);
    busy(true);
    say("Working…");
    try {
      const answer = await app.callServerTool({ name: "confirm_action", arguments: { ticket, checked: boxes.length } });
      const text = answer.content?.[0]?.text ?? (answer.isError ? "It failed." : "Done.");
      settle(text, answer.isError ? "danger" : "success");
      tell((answer.isError ? "The owner confirmed, and it failed: " : "The owner confirmed: ") + text);
    } catch {
      settle("No answer. Ask for the printer's status before trying again.", "danger");
    }
  };
};
app.connect().then(() => style(app.getHostContext()), () => settle("Card unavailable. Use the review link in the message.", "warning"));
</script></body></html>`;
