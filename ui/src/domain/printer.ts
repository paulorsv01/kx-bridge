import type { Job, JobStatus, PrinterPhase, PrinterState } from '../api/types'

export type Tone = 'neutral' | 'info' | 'success' | 'warning' | 'danger'

// `Record` over the contract's enum: a new value does not compile until it has a tone.
export const phaseTone: Record<PrinterPhase, Tone> = {
  idle: 'neutral',
  busy: 'info',
  preparing: 'info',
  printing: 'info',
  pausing: 'warning',
  paused: 'warning',
  resuming: 'info',
  stopping: 'warning',
  finished: 'success',
  cancelled: 'neutral',
  failed: 'danger',
  unknown: 'neutral',
}

export const jobTone: Record<JobStatus, Tone> = {
  slicing: 'info',
  slice_failed: 'danger',
  ready: 'neutral',
  sending: 'info',
  sent: 'neutral',
  starting: 'info',
  preparing: 'info',
  printing: 'info',
  paused: 'warning',
  completed: 'success',
  cancelled: 'neutral',
  failed: 'danger',
  lost: 'danger',
  discarded: 'neutral',
}

export const linkTone: Record<PrinterState['link']['status'], Tone> = {
  online: 'success',
  connecting: 'warning',
  offline: 'danger',
}

const printing: ReadonlySet<JobStatus> = new Set(['starting', 'preparing', 'printing', 'paused'])

/** The printer is working on this job. */
export const isPrinting = (job: Pick<Job, 'status'>) => printing.has(job.status)

/** What the user can do with a print now. The bridge decides; this only avoids offering a refusal. */
export function printControls(state: PrinterState, job: Pick<Job, 'status'> | undefined) {
  const { phase } = state.printer
  const settled = state.link.status === 'online' && !['pausing', 'resuming', 'stopping'].includes(phase)
  return {
    pause: settled && (job?.status === 'printing' || job?.status === 'preparing'),
    resume: settled && job?.status === 'paused',
    // Without the printer's task id there is nothing to stop yet.
    cancel: settled && !!job && isPrinting(job) && job.status !== 'starting',
  }
}

export type LayerProgress = Pick<NonNullable<PrinterState['progress']>, 'fraction' | 'layer' | 'total_layers'>

/** How much of the part stands. `fraction` counts time, and the first layers take longer. */
export const builtFraction = ({ fraction, layer, total_layers }: LayerProgress) =>
  layer !== null && total_layers ? Math.min(layer / total_layers, 1) : fraction

const free: ReadonlySet<PrinterPhase> = new Set(['idle', 'finished', 'cancelled', 'failed'])

/** Ready for a new print or a filament change. */
export const isFree = (state: PrinterState) => state.link.status === 'online' && free.has(state.printer.phase)
