// What only a person may decide: starting a print and cancelling one. The
// assistant can prepare either. It runs from the card or the review page.
import type { Bridge, Job, PrinterState, PrintRequest, StoredFile } from "./bridge";
import { BridgeError } from "./bridge";

export type Action =
  | { kind: "print"; job: string; slice: string | null; slots: NonNullable<PrintRequest["slot_mapping"]> | null }
  | { kind: "cancel"; job: string };

export const ACTION_TTL_MS = 15 * 60_000;

export type Check = { label: string; hint: string };

export type Review = {
  kind: Action["kind"];
  job_id: string;
  name: string;
  /** The color is a hex code, for a swatch. */
  facts: [label: string, value: string, color?: string][];
  warnings: string[];
  /** Of each filament to print with, by its number in the G-code. */
  colors?: string[];
  /** What the owner must tick, all of them. */
  checks: Check[];
  button: string;
};

/** What the owner is asked, next to the job's name. */
export const QUESTION = { print: "Print it?", cancel: "Cancel it?" } satisfies Record<Action["kind"], string>;

export type Prepared = { action: Action; review: Review };

const CHECKS: Check[] = [
  { label: "The bed is clear", hint: "Empty and clean, with nothing left from the last print." },
  { label: "The plate is in place", hint: "Seated flat on the bed." },
];

export function duration(seconds: number): string {
  const minutes = Math.round(seconds / 60);
  return minutes < 60 ? `${minutes} min` : `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

/** Null under a minute, because the printer says 0 until it knows. */
export const wholeMinutes = (seconds: number | null | undefined) => (seconds && seconds >= 60 ? duration(seconds) : null);

/** Whole percent, rounded down. The inner rounding is for fractions such as 0.29, which times 100 is just under 29. */
export const percent = (progress: { fraction: number } | null) => progress && Math.floor(Math.round(progress.fraction * 1000) / 10);

/** The word a person would use for a color such as #FF7F32. */
export function colorName(hex: string): string {
  const [r, g, b] = [1, 3, 5].map((at) => Number.parseInt(hex.slice(at, at + 2), 16)) as [number, number, number];
  const max = Math.max(r, g, b);
  const chroma = max - Math.min(r, g, b);
  if (max < 48) return "black";
  if (chroma < 32) return max < 64 ? "black" : max > 232 ? "white" : "gray";
  const sector = max === r ? (g - b) / chroma : max === g ? 2 + (b - r) / chroma : 4 + (r - g) / chroma;
  const hue = (sector * 60 + 360) % 360;
  if (hue < 15 || hue >= 345) return "red";
  if (hue < 45) return max < 160 ? "brown" : "orange";
  if (hue < 70) return "yellow";
  if (hue < 165) return "green";
  if (hue < 195) return "cyan";
  if (hue < 255) return "blue";
  return hue < 290 ? "purple" : "pink";
}

/** Every preset is for this printer, so its name says nothing by repeating that. */
const presetName = (id: string) => id.replace(/ @Kobra X$/, "");

/** What a slot holds, in the words the owner uses. */
const loaded = (state: PrinterState, index: number) => {
  const slot = state.filament.slots.find((slot) => slot.index === index);
  const color = slot?.color ?? undefined;
  return { name: `${color ? `${colorName(color)} ` : ""}${slot?.profile?.name ?? slot?.material ?? "filament"}`, slot: index + 1, color };
};
/** The color of each filament, by its number in the G-code: that of the spool it prints from. */
export function filamentColors(entries: { paint_index: number; slot_index: number | null; requested?: { color?: string | null } }[], state: PrinterState): string[] {
  const colors: string[] = [];
  for (const { paint_index, slot_index, requested } of entries) {
    colors[paint_index] = state.filament.slots.find(({ index }) => index === slot_index)?.color ?? requested?.color ?? "#888888";
  }
  return colors;
}

const capital = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);

const slotName = (state: PrinterState, index: number) => {
  const slot = state.filament.slots.find((slot) => slot.index === index);
  return `${slot?.profile?.name ?? slot?.material ?? "empty"}${slot?.color ? ` ${slot.color}` : ""}, slot ${index + 1}`;
};

/** Checks that a job can print and says what the owner is about to confirm. */
export function reviewPrint(job: Job, file: StoredFile | null, state: PrinterState, slots: Map<number, number>): Prepared {
  if (job.status !== "ready" && job.status !== "sent") {
    throw new BridgeError(`Job ${job.id} is ${job.status}. Only a ready or sent job can print.`, "invalid_transition");
  }
  // The bridge would refuse it, and its card would close the one that follows the running print.
  if (state.active_job_id && state.active_job_id !== job.id) {
    throw new BridgeError(`Job ${state.active_job_id} is printing. Prepare this one when that print is over.`, "job_conflict");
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
  if (numbers?.process_preset) facts.push(["Quality", presetName(numbers.process_preset)]);
  for (const { name, slot, color } of mapping.map(({ slot_index }) => loaded(state, slot_index))) facts.push(["Using", `${capital(name)}, slot ${slot}`, color]);
  return {
    action: { kind: "print", job: job.id, slice: slice?.slice_id ?? null, slots: slots.size ? mapping : null },
    review: { kind: "print", job_id: job.id, name: job.name, facts, warnings: slice?.warnings ?? [], colors: filamentColors(mapping, state), checks: CHECKS, button: "Print" },
  };
}

export function reviewCancel(job: Job): Prepared {
  if (!["preparing", "printing", "paused"].includes(job.status)) {
    throw new BridgeError(`Job ${job.id} is ${job.status}, so there is no print to cancel.`, "no_active_print");
  }
  const facts: Review["facts"] = [];
  const left = wholeMinutes(job.progress?.remaining_s);
  if (job.progress) facts.push(["Done", `${percent(job.progress)}%`]);
  if (left) facts.push(["Left", left]);
  const warnings = ["The part stops where it is and cannot be resumed."];
  return {
    action: { kind: "cancel", job: job.id },
    review: { kind: "cancel", job_id: job.id, name: job.name, facts, warnings, checks: [], button: "Cancel print" },
  };
}

/** Runs a confirmed action. The bridge refuses it if the job or its slice changed since the review. */
export async function perform(bridge: Bridge, action: Action): Promise<string> {
  if (action.kind === "cancel") {
    const job = await bridge.cancel(action.job);
    return `Cancelling ${job.name}.`;
  }
  const job = await bridge.print(action.job, {
    ...(action.slice && { slice_id: action.slice }),
    ...(action.slots && { slot_mapping: action.slots }),
    confirmation: { bed_clear: true, plate_in_place: true, confirmed_via: "mcp_review" },
  });
  return job.status === "sending" ? `Sending ${job.name} to the printer. The print starts when it arrives.` : `Starting ${job.name}.`;
}
