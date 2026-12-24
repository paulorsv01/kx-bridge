// What only a person may decide: starting a print and cancelling one. The
// assistant can prepare either. It runs from a card, a form or the review page.
import type { Bridge, Job, PrinterState, PrintRequest, StoredFile } from "./bridge";
import { BridgeError } from "./bridge";

export type Action =
  | { kind: "print"; job: string; slice: string | null; slots: NonNullable<PrintRequest["slot_mapping"]> | null }
  | { kind: "cancel"; job: string };

export const ACTION_TTL_MS = 15 * 60_000;

export type Review = {
  kind: Action["kind"];
  title: string;
  facts: [label: string, value: string][];
  warnings: string[];
  /** What the owner must tick, all of them. */
  checks: string[];
  button: string;
};

const CHECKS = ["The bed is empty and clean", "The plate is seated in place"];

export function duration(seconds: number): string {
  const minutes = Math.round(seconds / 60);
  return minutes < 60 ? `${minutes} min` : `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

const slotName = (state: PrinterState, index: number) => {
  const slot = state.filament.slots.find((slot) => slot.index === index);
  return `${slot?.profile?.name ?? slot?.material ?? "empty"}${slot?.color ? ` ${slot.color}` : ""}, slot ${index + 1}`;
};

/** Checks that a job can print and says what the owner is about to confirm. */
export function reviewPrint(job: Job, file: StoredFile | null, state: PrinterState, slots: Map<number, number>): { action: Action; review: Review } {
  if (job.status !== "ready" && job.status !== "sent") {
    throw new BridgeError(`Job ${job.id} is ${job.status}. Only a ready or sent job can print.`, "invalid_transition");
  }
  const mapping = (job.slot_mapping?.entries ?? []).map((entry) => {
    const slot = slots.get(entry.paint_index) ?? entry.slot_index;
    if (slot === null) {
      const options = entry.candidates.length ? entry.candidates : state.filament.slots.filter(({ status }) => status === "loaded").map(({ index }) => index);
      throw new BridgeError(
        `No single filament matches ${entry.requested.material} ${entry.requested.color ?? ""} (filament ${entry.paint_index + 1}). ` +
          (options.length ? `Ask the owner which to use and pass it in slots: ${options.map((index) => slotName(state, index)).join("; ")}.` : "Nothing is loaded in the printer."),
        "mapping_unresolved",
      );
    }
    return { paint_index: entry.paint_index, slot_index: slot };
  });
  const { slice } = job;
  // G-code that came already sliced has its numbers in the file.
  const numbers = slice ?? (file?.metadata.type === "gcode" ? file.metadata : null);
  const facts: Review["facts"] = [];
  if (numbers?.estimated_duration_s) facts.push(["Time", duration(numbers.estimated_duration_s)]);
  if (numbers?.total_grams) facts.push(["Filament", `${Math.round(numbers.total_grams * 10) / 10} g`]);
  if (numbers?.process_preset) facts.push(["Quality", numbers.process_preset]);
  for (const { slot_index } of mapping) facts.push(["Using", slotName(state, slot_index)]);
  return {
    action: { kind: "print", job: job.id, slice: slice?.slice_id ?? null, slots: slots.size ? mapping : null },
    review: { kind: "print", title: `Print ${job.name}?`, facts, warnings: slice?.warnings ?? [], checks: CHECKS, button: "Print" },
  };
}

export function reviewCancel(job: Job): { action: Action; review: Review } {
  if (!["preparing", "printing", "paused"].includes(job.status)) {
    throw new BridgeError(`Job ${job.id} is ${job.status}, so there is no print to cancel.`, "no_active_print");
  }
  const facts: Review["facts"] = [];
  if (job.progress) {
    facts.push(["Done", `${Math.floor(job.progress.fraction * 100)}%`]);
    if (job.progress.remaining_s !== null) facts.push(["Left", duration(job.progress.remaining_s)]);
  }
  return {
    action: { kind: "cancel", job: job.id },
    review: {
      kind: "cancel",
      title: `Cancel ${job.name}?`,
      facts,
      warnings: ["The part stops where it is and cannot be resumed."],
      checks: [],
      button: "Cancel print",
    },
  };
}

/** Runs a confirmed action. The bridge refuses it if the job or its slice changed since the review. */
export async function perform(bridge: Bridge, action: Action, via: "mcp_elicitation" | "mcp_review"): Promise<string> {
  if (action.kind === "cancel") {
    const job = await bridge.cancel(action.job);
    return `Cancelling ${job.name}.`;
  }
  const job = await bridge.print(action.job, {
    ...(action.slice && { slice_id: action.slice }),
    ...(action.slots && { slot_mapping: action.slots }),
    confirmation: { bed_clear: true, plate_in_place: true, confirmed_via: via },
  });
  return job.status === "sending" ? `Sending ${job.name} to the printer. The print starts when it arrives.` : `Starting ${job.name}.`;
}
