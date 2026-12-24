// The confirmation card, an MCP App. Text reaches the page through textContent
// only, because file names and printer messages come from outside.
export const CARD_URI = "ui://printer/confirm.html";
export const APP_SCRIPT_PATH = "/ui/mcp-app.js";
/** In the tool result's _meta, which hosts give to the card and not to the model. */
export const TICKET_META_KEY = "printer/ticket";
export const PREVIEW_META_KEY = "printer/preview";

export const cardHtml = (origin: string) => `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width"><meta name="color-scheme" content="light dark"><title>Confirm</title>
<style>
:root{color-scheme:light dark;--ink:var(--color-text-primary,light-dark(#141413,#faf9f5));--soft:var(--color-text-secondary,light-dark(#5e5d59,#b0aea5));--line:var(--color-border-tertiary,light-dark(#1414131a,#faf9f526));--paper:var(--color-background-primary,light-dark(#fff,#262624))}
*{box-sizing:border-box}
body{margin:0;font:14px/1.5 var(--font-sans,system-ui,sans-serif);color:var(--ink)}
main{display:grid;gap:16px;padding:20px;border:1px solid var(--line);border-radius:16px;background:var(--paper);overflow-wrap:anywhere}
h1,p,dl,dd{margin:0}h1{font-size:18px;line-height:1.3;font-weight:600}
.top{display:flex;gap:20px;align-items:flex-start;flex-wrap:wrap}
img{width:120px;height:120px;object-fit:contain;border-radius:10px;background:var(--line)}
dl{display:grid;grid-template-columns:max-content minmax(0,1fr);gap:4px 16px;flex:1 1 200px}
dt{font-weight:500}dd{color:var(--soft)}
#warnings:empty,#checks:empty{display:none}
.swatch{display:inline-block;width:12px;height:12px;margin-right:6px;border:1px solid var(--line);border-radius:3px;vertical-align:-1px}
#checks{display:grid;gap:4px}
label{display:flex;gap:10px;align-items:center;min-height:44px;cursor:pointer}
input{width:20px;height:20px;margin:0;accent-color:#2563eb}
button{min-height:44px;padding:8px 18px;border:0;border-radius:10px;font:inherit;font-weight:600;background:#2563eb;color:#fff;cursor:pointer;justify-self:start}
button.danger{background:#dc2626}
button:disabled{background:var(--line);color:var(--soft);cursor:default}
:focus-visible{outline:2px solid #3b82f6;outline-offset:2px}
#status{color:var(--soft)}[hidden]{display:none!important}
</style></head><body><main>
<h1 id="title">Loading…</h1>
<div class="top"><img id="preview" alt="" hidden><dl id="facts"></dl></div>
<div id="warnings"></div><div id="checks"></div>
<button id="go" disabled hidden></button>
<p id="status" role="status" hidden></p>
</main><script type="module">
import { App, applyDocumentTheme, applyHostFonts, applyHostStyleVariables } from ${JSON.stringify(origin + APP_SCRIPT_PATH)};
const $ = (id) => document.getElementById(id);
const make = (tag, text) => Object.assign(document.createElement(tag), { textContent: text });
const fact = (value) => {
  const cell = make("dd", value);
  const color = /#[0-9A-F]{6}\\b/i.exec(value)?.[0];
  if (color) { const swatch = make("span", ""); swatch.className = "swatch"; swatch.style.background = color; cell.prepend(swatch); }
  return cell;
};
const app = new App({ name: "Printer confirmation", version: "1.0.0" }, {}, { autoResize: true });
const say = (text) => { $("status").hidden = false; $("status").textContent = text; };
const style = (context) => {
  if (context?.theme) applyDocumentTheme(context.theme);
  if (context?.styles?.variables) applyHostStyleVariables(context.styles.variables);
  if (context?.styles?.css?.fonts) applyHostFonts(context.styles.css.fonts);
};
app.onhostcontextchanged = style;
let shown = false;
app.ontoolresult = (result) => {
  // A replayed result must not bring a used card back.
  if (shown) return;
  shown = true;
  const review = result.structuredContent;
  if (!review?.title) { $("title").textContent = "Nothing to confirm"; return; }
  const ticket = result._meta?.[${JSON.stringify(TICKET_META_KEY)}];
  const preview = result._meta?.[${JSON.stringify(PREVIEW_META_KEY)}];
  $("title").textContent = review.title;
  $("facts").replaceChildren(...review.facts.flatMap(([label, value]) => [make("dt", label), fact(value)]));
  $("warnings").replaceChildren(...review.warnings.map((text) => make("p", text)));
  if (preview) { $("preview").src = "data:image/png;base64," + preview; $("preview").hidden = false; }
  if (!ticket) return say("This chat cannot confirm from the card. Use the review link in the message.");
  const boxes = review.checks.map((text) => {
    const box = Object.assign(document.createElement("input"), { type: "checkbox" });
    const label = make("label", ""); label.append(box, text); $("checks").append(label);
    box.onchange = () => { $("go").disabled = !boxes.every((b) => b.checked); };
    return box;
  });
  $("go").textContent = review.button;
  $("go").className = review.kind === "cancel" ? "danger" : "";
  $("go").hidden = false;
  $("go").disabled = boxes.length > 0;
  $("go").onclick = async () => {
    $("go").disabled = true; boxes.forEach((b) => { b.disabled = true; }); say("Working…");
    try {
      const answer = await app.callServerTool({ name: "confirm_action", arguments: { ticket, checked: boxes.length } });
      const text = answer.content?.[0]?.text ?? (answer.isError ? "It failed." : "Done.");
      $("go").hidden = true; $("checks").hidden = true; say(text);
      app.updateModelContext({ content: [{ type: "text", text: (answer.isError ? "The owner confirmed, and it failed: " : "The owner confirmed: ") + text }] }).catch(() => {});
    } catch {
      say("No answer. Ask for the printer's status before trying again.");
    }
  };
};
app.connect().then(() => style(app.getHostContext()), () => say("Card unavailable. Use the review link in the message."));
</script></body></html>`;
