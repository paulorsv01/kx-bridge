// The status card, an MCP App: the camera, the print and its progress. It asks
// for news by itself while somebody can see it.
import { APP_SCRIPT_PATH } from "./card";
import { BRAND, REVIEW_STYLE } from "./review";

export const STATUS_URI = "ui://printer/status.html";

const STYLE = `
.review .phase { font-size:12px; font-weight:600; padding:4px 10px; border-radius:20px; background:var(--wash); color:var(--soft) }
.review .phase[data-active="true"] { background:var(--tint); color:var(--brand) }
.review .live { display:grid; grid-template-columns:minmax(0,1.15fr) minmax(0,1fr); gap:20px; align-items:center }
.review .live > div { min-width:0; display:grid; gap:14px }
.review .camera { display:block; width:100%; aspect-ratio:16/9; object-fit:cover; border-radius:12px; background:var(--wash) }
.review .amount { display:flex; align-items:baseline; justify-content:space-between; gap:12px; color:var(--soft); font-variant-numeric:tabular-nums }
.review .amount b { font-size:34px; line-height:1; letter-spacing:-.04em; font-weight:650; color:var(--ink) }
.review progress { appearance:none; display:block; width:100%; height:8px; border:0; border-radius:8px; overflow:hidden; background:var(--wash) }
.review progress::-webkit-progress-bar { background:var(--wash) }
.review progress::-webkit-progress-value { background:var(--brand) }
.review progress::-moz-progress-bar { background:var(--brand) }
.review button.plain { border-color:var(--line); color:var(--ink) }
.review button.plain:hover:enabled { background:var(--wash) }
.review .live:has(> .camera[hidden]) { grid-template-columns:minmax(0,1fr) }
@container (max-width:560px) { .review .live { grid-template-columns:minmax(0,1fr) } }
.review [hidden],.review .phase:empty { display:none }
`;

export const statusHtml = (origin: string) => `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width"><meta name="color-scheme" content="light dark"><title>Printer status</title>
<style>:root{color-scheme:light dark}body{margin:0}${REVIEW_STYLE}${STYLE}</style></head>
<body><main class="review" id="card" aria-busy="true">
<header>${BRAND}<span class="phase" id="phase" role="status">Loading…</span></header>
<div class="notice" id="notice" role="alert" hidden></div>
<div class="live" id="live" hidden>
<img class="camera" id="camera" alt="The printer's camera" hidden>
<div><h1 id="title"></h1>
<div id="print" style="display:contents"><div class="amount"><b id="percent"></b><span id="left"></span></div><progress id="bar" max="100" aria-label="Print progress"></progress></div>
<dl id="facts"></dl></div>
</div>
<div class="actions" id="actions" hidden><button class="plain" id="light"></button><button class="plain" id="hold" hidden></button></div>
</main><script type="module">
import { App, applyDocumentTheme, applyHostFonts, applyHostStyleVariables } from ${JSON.stringify(origin + APP_SCRIPT_PATH)};
const $ = (id) => document.getElementById(id);
const app = new App({ name: "Printer status", version: "1.0.0" }, {}, { autoResize: true });
const style = (context) => {
  if (context?.theme) applyDocumentTheme(context.theme);
  if (context?.styles?.variables) applyHostStyleVariables(context.styles.variables);
  if (context?.styles?.css?.fonts) applyHostFonts(context.styles.css.fonts);
};
app.onhostcontextchanged = style;

const PHASES = { idle: "Idle", busy: "Busy", preparing: "Preparing", printing: "Printing", pausing: "Pausing", paused: "Paused", resuming: "Resuming", stopping: "Stopping", finished: "Finished", cancelled: "Cancelled", failed: "Failed" };
const REST = { finished: "The print is done", cancelled: "The print was cancelled", failed: "The print failed" };
const ACTIVE = ["preparing", "printing", "pausing", "resuming", "stopping"];
const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const say = (text, tone = "") => { $("notice").hidden = !text; $("notice").dataset.tone = tone; $("notice").textContent = text; };

let now = null; // What the printer said last.
let retired = false; // A newer card took over.

function show(status) {
  now = status;
  const { phase, print, nozzle_celsius: nozzle, bed_celsius: bed } = status;
  $("card").removeAttribute("aria-busy");
  $("live").hidden = $("actions").hidden = false;
  $("phase").textContent = PHASES[phase] ?? "Unknown";
  $("phase").dataset.active = String(ACTIVE.includes(phase));
  say(status.problem ?? "", "danger");
  $("title").textContent = print?.name ?? REST[phase] ?? "Nothing is printing";
  const progress = print?.progress_percent ?? null;
  $("print").style.display = progress === null ? "none" : "contents";
  $("percent").textContent = progress + "%";
  $("left").textContent = print?.remaining ? print.remaining + " left" : "";
  $("bar").value = progress ?? 0;
  const heat = ({ current, target }) => Math.round(current) + " °C" + (target && Math.abs(target - current) > 2 ? ", going to " + Math.round(target) + " °C" : "");
  const ends = print?.remaining_s && phase === "printing" ? new Date(Date.now() + print.remaining_s * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : null;
  const facts = [
    ["Ends at", ends],
    ["Layer", print?.layer && print.total_layers ? print.layer + " of " + print.total_layers : null],
    ["Nozzle", heat(nozzle)],
    ["Bed", heat(bed)],
  ];
  $("facts").replaceChildren(...facts.filter(([, value]) => value).flatMap(([label, value]) =>
    [["dt", label], ["dd", value]].map(([tag, textContent]) => Object.assign(document.createElement(tag), { textContent }))));
  $("light").textContent = status.light_on ? "Turn light off" : "Turn light on";
  $("hold").hidden = !["printing", "paused"].includes(phase);
  $("hold").textContent = phase === "paused" ? "Resume" : "Pause";
}

async function call(name, args = {}) {
  const answer = await app.callServerTool({ name, arguments: args });
  if (answer.isError) throw new Error(answer.content?.[0]?.text ?? "The printer gave no answer.");
  return answer;
}

async function look() {
  // Without a camera the rest of the card still helps.
  const picture = await call("get_camera_snapshot").then((answer) => answer.content.find(({ type }) => type === "image"), () => null);
  if (retired) return;
  $("camera").hidden = !picture;
  if (picture) $("camera").src = "data:" + picture.mimeType + ";base64," + picture.data;
}

async function refresh() {
  const camera = look();
  try {
    const answer = await call("get_printer_status");
    if (!retired) show(answer.structuredContent);
  } catch (error) {
    if (!retired) say(error.message, "danger");
  }
  await camera;
}

function button(id, action) {
  $(id).onclick = async () => {
    for (const other of ["light", "hold"]) $(other).disabled = true;
    try {
      await action();
      // The printer needs a moment to do it and to say so.
      await wait(1500);
      await refresh();
    } catch (error) {
      say(error.message, "danger");
    }
    for (const other of ["light", "hold"]) $(other).disabled = false;
  };
}
button("light", () => call("set_light", { on: !now.light_on }));
button("hold", async () => {
  const name = now.phase === "paused" ? "resume_print" : "pause_print";
  await call(name);
  app.updateModelContext({ content: [{ type: "text", text: "On the status card, the owner used " + name + "." }] }).catch(() => {});
});

// Asks for news only while the card is on screen, and only the newest card.
let onScreen = true;
new IntersectionObserver(([entry]) => { onScreen = entry.isIntersecting; }).observe($("card"));
async function follow() {
  while (!retired) {
    if (onScreen && !document.hidden) await refresh();
    await wait(ACTIVE.includes(now?.phase) ? 10_000 : 30_000);
  }
}

function retire() {
  retired = true;
  $("live").hidden = $("actions").hidden = true;
  $("phase").textContent = "";
  say("There is a newer status card below.");
}
/** Each call of the tool brings another card. They compare the time of their results. */
function elect(at) {
  const channel = new BroadcastChannel("printer-status");
  channel.onmessage = ({ data }) => {
    if (data > at) retire();
    else if (data < at) channel.postMessage(at);
  };
  channel.postMessage(at);
}

let started = false;
app.ontoolresult = (result) => {
  if (started) return;
  started = true;
  if (result.structuredContent) show(result.structuredContent);
  else {
    $("card").removeAttribute("aria-busy");
    $("phase").textContent = "No answer";
    say(result.content?.[0]?.text ?? "The printer gave no answer.", "danger");
  }
  try { elect(result.structuredContent?.at ?? 0); } catch { /* A client without channels shows every card. */ }
  follow();
};
app.connect().then(() => style(app.getHostContext()), () => say("The card is not available here. Ask in the chat instead.", "danger"));
</script></body></html>`;
