// The only card, an MCP App. It asks the owner to print, follows the print and
// folds into its result. It is about one job, and asks the server where that job
// is: the result it opens with is the original one, also days later.
import { QUESTION } from "./actions";
import { type Brand, framePage } from "./frame";

export const CARD_URI = "ui://printer/print.html";
/** Hosts cache the document by its address, and older conversations still ask for these. */
export const OLD_CARD_URIS = ["ui://printer/confirm-v2.html", "ui://printer/confirm.html", "ui://printer/status.html"];
/** In the tool result's _meta, which hosts give to the card and not to the model. */
export const TICKET_META_KEY = "printer/ticket";
/** The drawing of the part (ui/part.ts). */
export const PART_SCRIPT_PATH = "/ui/part.js";

export const LOOK: Brand = {
  icon: `<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 20.5V5a1.5 1.5 0 0 1 1.5-1.5h13A1.5 1.5 0 0 1 20 5v15.5M2.5 20.5h19M4 8h16M10 8v2.5l2 2 2-2V8M8.5 17h7"/></svg>`,
  brand: "light-dark(#2a55e5,#8faaff)",
  tint: "light-dark(#e6ecfd,#2e3c62)",
};

/** What a review has beyond the frame, also on the review page. */
export const REVIEW_STYLE = `
.card .swatch { display:inline-block; width:14px; height:14px; margin-right:7px; border:1px solid light-dark(#0003,#fff5); border-radius:50%; vertical-align:-2px }
.card li input { grid-row:1/3 }
.card li b { font-weight:550 }
`;

const STYLE = `${REVIEW_STYLE}
/* For the drawing, as on the printer's own page. */
:root { --plate:#454c5c; --grid:#ffffff }
.card .scene { display:grid; grid-template-columns:minmax(0,1.15fr) minmax(0,1fr); gap:16px; align-items:center }
.card .scene > :last-child { display:grid; gap:12px }
.card .stage { position:relative; aspect-ratio:16/9; overflow:hidden; border-radius:10px; background:#c3d0f3; color:#141413 }
.card .stage > :is(img,#plate) { position:absolute; inset:0; width:100%; height:100% }
.card #still { padding:12px; object-fit:contain }
.card #camera { object-fit:cover }
.card #blind { position:absolute; inset:0 0 52px; display:grid; place-items:center; padding:12px 16px 0; font-size:13px; text-align:center }
.card .over { position:absolute; left:8px; bottom:8px; display:flex; gap:8px }
.card .over > * { display:flex; padding:2px; border:1px solid var(--line); border-radius:10px; background:var(--paper) }
.card .over button { min-height:32px; padding:4px 12px; border:0; border-radius:7px; background:none; color:var(--soft); font:inherit; font-size:13px; font-weight:550; cursor:pointer }
.card .over button[aria-pressed=true] { background:var(--tint); color:var(--brand) }
/* Without a picture only the way to the camera stays. */
.card .scene:has(> [data-empty]) { grid-template-columns:minmax(0,1fr) }
.card .stage[data-empty] { order:1; aspect-ratio:auto; background:none }
.card .stage[data-empty] .over { position:relative; left:0; bottom:0 }
.card .amount { display:flex; align-items:baseline; justify-content:space-between; gap:12px; margin-bottom:12px; color:var(--soft); font-variant-numeric:tabular-nums }
.card .amount b { font-size:28px; line-height:1; letter-spacing:-.03em; font-weight:600; color:var(--ink) }
.card .actions .button { white-space:nowrap }
.card progress { appearance:none; display:block; width:100%; height:6px; border:0; border-radius:6px; overflow:hidden; background:var(--wash) }
.card progress::-webkit-progress-bar { background:var(--wash) }
.card progress::-webkit-progress-value { background:var(--brand) }
.card progress::-moz-progress-bar { background:var(--brand) }
@container (max-width:560px) { .card .scene { grid-template-columns:minmax(0,1fr) } }
`;

const BODY = `<div class="scene" id="scene" hidden>
<div class="stage" id="stage"><img id="still" alt="The part" hidden><div id="plate" role="img" aria-label="The part on the plate"></div>
<img id="camera" alt="The printer's camera" hidden><p id="blind" role="status" hidden></p>
<div class="over"><div role="group" aria-label="View"><button id="part">Part</button><button id="live">Camera</button></div><div id="lamp"><button id="light">Light</button></div></div></div>
<div><div id="progress"><div class="amount"><b id="percent"></b><span id="left"></span></div><progress id="bar" max="100" aria-label="Print progress"></progress></div><dl id="facts"></dl></div></div>
<div id="warnings" style="display:contents"></div>
<ul id="checks" aria-label="Before it starts"></ul>`;

const ACTIONS = `<button id="back"></button><button id="main"></button>`;

const script = (origin: string) => `
const ACTIVE = { sending: "Sending", preparing: "Preparing", printing: "Printing", paused: "Paused", cancelling: "Cancelling" };
const QUESTION = ${JSON.stringify(QUESTION)};

let name = "Printer"; // What a folded line is about.
let jobId; // Undefined while the card is about the printer itself.
let request = null; // What the owner is asked, while there is a question.
let asking = null; // The request on screen.
let view = null; // What the server said last.
let seen = 0; // When, on this device, whose clock may be wrong.
let trouble = ""; // Why the last thing the owner did failed.
let cancelUntil = 0; // Until when a confirmed cancellation may take.
let claim = 0; // The time this card gives as its own, once, to be the open one.
let turn = 0; // Only the answer to the last question counts.
let busy = false;
let unsure = false; // What the owner did may have worked, and the server has not said yet.
let boxes = [];

let camera = false; // Asked for pictures only while the owner looks at it.
let blind = ""; // What stands where the camera's picture should.
let links = null; // To the part's moves and to its still picture, for a while.
let tried = null; // The links that the drawing was last asked with.
let plate = null; // The drawing.
let drawing = 0; // Its number while it is on the way.
let last = 0;

/** The server's time. */
const now = () => view.at + performance.now() - seen;

/** Joins a topic again with a new time. The channel of the old one hears it too, and must not fold this card. */
const terms = {};
function lead(topic, at, give) {
  const term = (terms[topic] = (terms[topic] ?? 0) + 1);
  newest(topic, at, () => { if (term === terms[topic]) give(); });
}
function open() {
  if (!claim) return;
  // A question to the owner stays, whatever opens after it.
  lead("printer", Math.min(claim, now()), () => { if (!asking) end("continues in another card"); });
  claim = 0;
}

function button(id, label, action, look = "") {
  $(id).hidden = !label;
  $(id).className = "button " + look;
  $(id).textContent = label || "";
  $(id).onclick = action;
}
function enable() {
  for (const control of [...boxes, $("back"), $("light"), $("main")]) control.disabled = busy || unsure;
  if (asking && !boxes.every((box) => box.checked)) $("main").disabled = true;
}
const panels = (review, online = true) => {
  $("warnings").hidden = $("checks").hidden = !review;
  $("scene").hidden = !online;
};
/** The drawing goes, because a browser has room for few of them. */
function clear() {
  plate?.dispose();
  plate = tried = null;
  drawing = 0;
}
function end(text, tone) {
  clear();
  fold(name, text, tone);
}

function show(next) {
  if (next.job?.state !== view?.job?.state) trouble = "";
  view = next;
  seen = performance.now();
  unsure = false;
  if (next.job) place(next.job);
  else idle();
  paint();
}
function place(job) {
  name = job.name;
  jobId = job.job_id;
  const valid = request && now() < request.expires_at;
  if (job.state in ACTIVE) return valid && request.kind === "cancel" && job.state !== "cancelling" ? ask() : follow();
  if (job.state === "ready") {
    if (valid && request.kind === "print") return ask();
    if (job.reason) return end("not printed: " + job.reason, "danger");
    return end(request?.kind === "print" ? "not printed, the request expired" : "not printing");
  }
  const at = job.progress_percent === null ? "" : " at " + job.progress_percent + "%";
  if (job.state === "completed") return end("printed" + (job.took ? " in " + job.took : ""));
  if (job.state === "failed") return end("failed" + at + (job.reason ? ": " + job.reason : ""), "danger");
  end({ cancelled: "cancelled" + at, lost: "ended, but nobody saw how", discarded: "discarded, not printed" }[job.state] ?? "not printing");
}

function ask() {
  const { kind, ticket, expires_at, facts: rows, warnings, checks } = request;
  const minutes = Math.ceil((expires_at - now()) / 60_000);
  head(name, QUESTION[kind], minutes + " min to answer", minutes <= 2 ? "warning" : "");
  if (trouble) say(trouble, "danger");
  else if (!ticket) say("This chat cannot confirm on the card. Use the review link in the message.", "warning");
  else if (kind === "print" && view.job.reason) say("The last try did not print: " + view.job.reason, "warning");
  else say("");
  // The rest is there already, maybe with a box ticked.
  if (asking === request) return;
  asking = request;
  open();
  lead("printer request", request.at, () => { if (asking) end("replaced by a newer request"); });
  panels(true);
  $("progress").hidden = true;
  facts($("facts"), rows);
  $("warnings").replaceChildren(...warnings.map((text) => { const note = make("p", { className: "notice" }, text); note.dataset.tone = "warning"; return note; }));
  boxes = ticket ? checks.map(() => make("input", { type: "checkbox", onchange: enable })) : [];
  $("checks").replaceChildren(...boxes.map((box, i) => make("li", {}, make("label", {}, box, make("b", {}, checks[i].label), make("small", {}, checks[i].hint)))));
  const cancelling = kind === "cancel";
  $("actions").hidden = !ticket;
  button("back", cancelling ? "Keep printing" : "Not now", cancelling ? keep : decline, "quiet");
  button("main", request.button, confirm, cancelling ? "danger" : "primary");
}

function follow() {
  const { job, printer } = view;
  if (asking) {
    // It was answered, here or on the review page. This is the card to follow now.
    asking = null;
    claim = Infinity;
  }
  if (request?.kind === "cancel") request = null;
  open();
  boxes = [];
  if (cancelUntil && cancelUntil <= now() && job.state !== "cancelling") {
    cancelUntil = 0;
    trouble = "The printer did not cancel it. Try again, or use its screen.";
  }
  const state = cancelUntil ? "cancelling" : job.state;
  const printing = !["sending", "preparing"].includes(state);
  const ends = state === "printing" && job.remaining_s ? new Date(now() + job.remaining_s * 1000) : null;
  const time = { hour: "2-digit", minute: "2-digit", timeZone: chat.timeZone, ...(job.remaining_s > 43_200 && { weekday: "short" }) };
  const detail = { sending: "On its way to the printer", preparing: "Heating and getting ready", cancelling: "Waiting for the printer to stop" }[state];
  head(name, detail ?? (ends ? "Ends at " + ends.toLocaleTimeString(chat.locale, time) : ""), ACTIVE[state], state === "paused" ? "" : "active");
  say(trouble || printer.problem || "", trouble ? "danger" : "warning");
  panels(false);
  $("progress").hidden = !printing || job.progress_percent === null;
  $("percent").textContent = job.progress_percent + "%";
  $("left").textContent = job.remaining ? job.remaining + " left" : "";
  $("bar").value = job.progress_percent ?? 0;
  facts($("facts"), [["Layer", printing && job.layer && job.total_layers ? job.layer + " of " + job.total_layers : null], ...heat(printer)]);
  $("actions").hidden = ["sending", "cancelling"].includes(state);
  button("back", "Cancel print", () => act(prepareCancel), "quiet");
  button("main", { printing: "Pause", paused: "Resume" }[state], () => act(() => hold(state === "paused" ? "resume_print" : "pause_print")));
}

/** Nothing prints. The next print is followed as soon as there is one. */
function idle() {
  const { online, phase, problem } = view.printer;
  const resting = ["idle", "finished", "cancelled", "failed"].includes(phase);
  open();
  head(online && !resting ? "The printer is busy" : "Nothing is printing",
    { finished: "The last print is done", cancelled: "The last print was cancelled", failed: "The last print failed" }[phase], online ? (resting ? "Idle" : "Busy") : "Offline");
  say(trouble || problem || "", trouble ? "danger" : "warning");
  panels(false, online);
  $("progress").hidden = true;
  facts($("facts"), heat(view.printer));
  $("actions").hidden = true;
}

/** What stands in the picture's place. Its box is the same for all of them, so nothing jumps. */
function paint() {
  if (folded) return;
  const { part, printer } = view;
  const still = $("still");
  // What failed is asked for again only with the next links.
  if (part && !(performance.now() - links?.at < LINKS_MS)) {
    links = { ...part, at: performance.now() };
    if (!still.naturalWidth) still.src = links.picture;
  }
  if (links && !camera && !plate && tried !== links) draw();
  plate?.update(part.built, asking?.colors ?? part.colors);
  still.hidden = camera || !!plate || !still.naturalWidth;
  $("plate").ariaHidden = !plate;
  $("camera").hidden = !camera || !!blind;
  $("blind").hidden = !camera || !blind;
  if ($("blind").textContent !== blind) $("blind").textContent = blind;
  $("stage").toggleAttribute("data-empty", !camera && !plate && !drawing && still.complete && !still.naturalWidth);
  $("part").ariaPressed = !camera;
  $("live").ariaPressed = camera;
  $("lamp").hidden = !camera;
  $("light").ariaPressed = !!printer.light_on;
}
// They are good for 15 minutes.
const LINKS_MS = 600_000;
let solid; // Whether this browser draws in 3D.
async function draw() {
  tried = links;
  const mine = (drawing = ++last);
  let made = null;
  try {
    solid ??= !!document.createElement("canvas").getContext("webgl2");
    if (solid) made = await (await import(${JSON.stringify(origin + PART_SCRIPT_PATH)})).drawPart($("plate"), links.moves);
  } catch { /* The still picture stays. */ }
  if (mine !== drawing || folded) return made?.dispose();
  plate = made;
  drawing = 0;
  paint();
}
$("still").onload = $("still").onerror = () => paint();

function choose(next) {
  if (camera === next) return;
  camera = next;
  blind = "Waiting for the camera…";
  if (camera) clear();
  paint();
  shoot();
}
$("part").onclick = () => choose(false);
$("live").onclick = () => choose(true);
$("light").onclick = () => act(async () => {
  await call("set_light", { on: !view.printer.light_on });
  await wait(SETTLE_MS);
});
async function shoot() {
  if (!camera || folded) return;
  try {
    const { content } = await call("get_camera_snapshot");
    const { mimeType, data } = content.find(({ type }) => type === "image");
    $("camera").src = "data:" + mimeType + ";base64," + data;
    blind = "";
  } catch (error) {
    blind = "No picture from the camera. " + error.message;
  }
  paint();
}

const heat = (printer) => [["Nozzle", printer.nozzle_celsius], ["Bed", printer.bed_celsius]].map(([label, { current, target }]) =>
  [label, Math.round(current) + " °C" + (target && Math.abs(target - current) > 2 ? ", going to " + Math.round(target) + " °C" : "")]);
// The printer needs a moment to do what it is asked and to say so.
const SETTLE_MS = 1500;

/** What the owner does here. The server then says where the job is, also when it refused. */
async function act(action) {
  busy = unsure = true;
  turn++;
  trouble = "";
  enable();
  try {
    await action();
  } catch (error) {
    trouble = error.message;
  }
  busy = false;
  await look();
  shoot();
}
async function confirm() {
  const { kind, ticket } = request;
  await act(async () => {
    const answer = await call("confirm_action", { ticket, checked: boxes.length }).catch((error) => {
      tell("The owner confirmed on the card, and the answer was: " + error.message + " Check with get_job.");
      throw error;
    });
    tell("The owner confirmed on the card: " + answer.content[0].text + " The card follows the print by itself.");
    // The question is answered, also when the next look fails.
    if (kind === "cancel") {
      request = null;
      cancelUntil = now() + 60_000;
      follow();
    } else show({ ...view, at: now(), job: { ...view.job, state: "sending" }, part: view.part && { ...view.part, built: 0 } });
  });
}
function decline() {
  turn++;
  tell("The owner declined on the card. Nothing was printed.");
  end("not printed, the job is still ready");
}
function keep() {
  turn++;
  tell("The owner chose to keep printing. Nothing was cancelled.");
  request = null;
  follow();
  enable();
}
async function prepareCancel() {
  const answer = await call("prepare_cancel", { job_id: jobId });
  const ticket = answer._meta?.[${JSON.stringify(TICKET_META_KEY)}];
  if (!ticket) throw new Error("This chat cannot confirm on the card. Ask the assistant to cancel the print.");
  request = { ...answer.structuredContent, ticket };
}
async function hold(tool) {
  await call(tool, { job_id: jobId });
  tell("On the card, the owner used " + tool + ".");
  await wait(SETTLE_MS);
}

async function look() {
  const mine = ++turn;
  const current = () => !folded && mine === turn;
  try {
    const { structuredContent } = await call("follow_print", jobId ? { job_id: jobId } : {});
    if (current()) show(structuredContent);
  } catch (error) {
    if (!current()) return;
    if (!view) head(name, "", "No answer");
    say(error.message + (request && !view ? " The review link in the message may still work." : ""), "danger");
  }
  if (!folded && !busy) enable();
}

let onScreen = true;
const watched = () => onScreen && !document.hidden && !busy && !folded;
/** The owner may come back from the review page. */
const wake = () => { if (view && watched()) look(); };
new IntersectionObserver(([entry]) => { onScreen = entry.isIntersecting; wake(); }).observe($("card"));
document.addEventListener("visibilitychange", wake);

async function run() {
  await look();
  while (!folded) {
    if (watched()) await shoot();
    await wait(view?.job?.state === "sending" ? 3_000 : view && !view.job ? 30_000 : 10_000);
    if (watched()) await look();
  }
}

let started = false;
app.ontoolresult = (result) => {
  if (started) return;
  started = true;
  const about = result.structuredContent ?? {};
  // From before this card: a status that the assistant read, or a request that does not say its job.
  if (about.phase) return fold(about.print?.name ?? name, "was " + about.phase + (about.print?.progress_percent ? " at " + about.print.progress_percent + "%" : ""));
  if (about.title) return fold(about.title, "this request is over");
  if (!about.at) return fold(name, "nothing to show, the assistant has the reason");
  claim = about.at;
  if (about.kind) {
    name = about.name;
    jobId = about.job_id;
    request = { ...about, ticket: result._meta?.[${JSON.stringify(TICKET_META_KEY)}] };
  } else jobId = about.job?.job_id;
  run();
};
`;

export const cardHtml = (origin: string) => framePage(origin, LOOK, { name: "Printer", version: "3.0.0", style: STYLE, body: BODY, actions: ACTIONS, script: script(origin) });
