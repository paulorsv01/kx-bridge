// What the card shows. A print is told by its job: until the printer reports a
// new print it still shows the one before, maybe with the same name.
import { ACTION_TTL_MS, filamentColors, percent, wholeMinutes } from "./actions";
import type { Bridge, Job, PrinterState } from "./bridge";
import { origin } from "./connection";
import { seal } from "./seal";

/** What keeps the printer from working, or null. */
export function troubleOf({ link, pause }: PrinterState): string | null {
  if (link.status !== "online") return `The bridge has no connection to the printer (${link.reason ?? link.status}). It may be off or away from the network.`;
  return pause && `The printer paused by itself: ${pause.message}${pause.help_url ? ` (${pause.help_url})` : ""}`;
}

/** Where a job is, for its owner. A copy to the printer that nobody asked to print leaves it ready. */
function stateOf(job: Job, state: PrinterState): string {
  if (job.status === "starting" || (job.status === "sending" && job.confirmation)) return "sending";
  if (job.status === "sending" || job.status === "sent") return "ready";
  return !job.ended_at && state.active_job_id === job.id && state.printer.phase === "stopping" ? "cancelling" : job.status;
}

const took = ({ started_at, ended_at }: Job) => (started_at && ended_at ? wholeMinutes((Date.parse(ended_at) - Date.parse(started_at)) / 1000) : null);

/** How much of the part stands, from 0 to 1, or null when none of it is still to come. */
function builtOf({ progress }: Job, at: string): number | null {
  if (at === "ready") return null;
  if (!progress || at === "sending" || at === "preparing") return 0;
  // The fraction counts time, and the first layers take longer.
  return progress.layer !== null && progress.total_layers ? Math.min(progress.layer / progress.total_layers, 1) : progress.fraction;
}

const sealed = async (purpose: "preview" | "toolpath", id: string) => `${origin()}/${purpose}/${await seal(purpose, id, ACTION_TTL_MS)}`;

/** What the card draws. Null for a print from the printer's own menu, whose file the bridge does not have. */
async function partOf(job: Job, state: PrinterState) {
  // G-code that came already sliced is the job's own file.
  const gcode = job.slice?.gcode_file_id ?? job.file_id;
  return (
    gcode && {
      built: builtOf(job, stateOf(job, state)),
      colors: filamentColors(job.slot_mapping?.entries ?? [], state),
      moves: await sealed("toolpath", gcode),
      picture: await sealed("preview", job.id),
    }
  );
}

/** The given job, or the one printing now, and the printer. */
export async function view(bridge: Bridge, id?: string) {
  const state = await bridge.printer();
  const active = id ?? state.active_job_id;
  const job = active ? await bridge.job(active) : null;
  const { temperatures, light, link, printer } = state;
  const left = job && job.status !== "preparing" ? wholeMinutes(job.progress?.remaining_s) : null;
  return {
    at: Date.now(),
    job: job && {
      job_id: job.id,
      name: job.name,
      state: stateOf(job, state),
      progress_percent: percent(job.progress),
      layer: job.progress?.layer ?? null,
      total_layers: job.progress?.total_layers ?? null,
      remaining: left,
      remaining_s: left && job.progress!.remaining_s,
      took: took(job),
      reason: (job.error ?? job.last_error)?.message ?? null,
    },
    part: job && (await partOf(job, state)),
    printer: {
      online: link.status === "online",
      phase: printer.phase,
      problem: troubleOf(state),
      nozzle_celsius: temperatures.nozzle,
      bed_celsius: temperatures.bed,
      light_on: light.on,
    },
  };
}
