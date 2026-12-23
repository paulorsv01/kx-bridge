import { render } from '@testing-library/react'
import { vi } from 'vitest'
import type { Job, PrinterState, Problem } from '../api/types'
import { App, createClient } from '../app'

const NOW = '2026-12-23T18:00:00.000Z'

export function printerState(changes: Partial<PrinterState> = {}): PrinterState {
  return {
    link: { status: 'online', reason: null, since: NOW, message: null },
    printer: {
      name: 'Kobra X',
      model: 'Anycubic Kobra X',
      firmware_version: '1.2.0.6',
      phase: 'idle',
      raw_state: 'free',
      preparation_step: null,
    },
    active_job_id: null,
    progress: null,
    temperatures: { nozzle: { current: 25, target: 0 }, bed: { current: 24, target: 0 } },
    fan: { part_cooling_percent: 0 },
    light: { on: null, brightness_percent: null, requested: null },
    speed_mode: { mode: 'normal', raw: 2 },
    filament: {
      mode: 'toolhead',
      active_slot: null,
      slots: [0, 1].map((index) => ({
        index,
        status: 'loaded',
        raw_status: 5,
        material: 'PLA',
        material_family: 'PLA',
        color: index ? '#FF7F32' : '#757575',
        sku: null,
        remaining_percent: null,
        spool_weight_g: null,
        profile: null,
        activity: 'idle',
        is_active: false,
      })),
    },
    storage: null,
    pause: null,
    updated_at: NOW,
    ...changes,
  }
}

export function sliced(changes: Partial<Job> = {}): Job {
  return {
    id: 'job_01JFZ8Q4M2X7T3',
    origin: 'ui',
    status: 'ready',
    name: 'suporte',
    file_id: 'a'.repeat(64),
    printer_filename: null,
    process_preset: 'Balanced Fast 0.20 @Kobra X',
    slot_mapping: {
      status: 'resolved',
      resolved_against: NOW,
      entries: [
        {
          paint_index: 0,
          requested: { material: 'PLA', color: '#757575' },
          slot_index: 0,
          resolution: 'explicit',
          delta_e: 0,
          candidates: [0],
        },
      ],
    },
    slice: {
      slice_id: 'slice_1',
      gcode_file_id: 'b'.repeat(64),
      process_preset: 'Balanced Fast 0.20 @Kobra X',
      filament_presets: ['Anycubic PLA KX'],
      presets_revision: null,
      slicer_version: null,
      estimated_duration_s: 13_426,
      total_grams: 73.3,
      paints: [],
      layer_count: 880,
      layer_height_mm: 0.2,
      sliced_at: NOW,
      warnings: [],
    },
    confirmation: null,
    printer_task_id: null,
    progress: null,
    created_at: NOW,
    started_at: null,
    ended_at: null,
    error: null,
    last_error: null,
    related_job_id: null,
    ...changes,
  }
}

export const problem = (status: number, code: Problem['code'], detail = ''): Response =>
  Response.json({ type: 'about:blank', title: code, status, code, detail }, { status })

type Answer = unknown | ((request: { body: unknown; headers: Record<string, string> }) => unknown)

/** Renders the app against a bridge that gives these answers, keyed by `METHOD /path`. */
export function renderApp(hash: string, answers: Record<string, Answer>) {
  const sent: { route: string; body: unknown }[] = []
  const known: Record<string, Answer> = {
    'GET /system': {},
    'GET /system/update': { update_available: false },
    'GET /printer': printerState(),
    'GET /preferences': { auto_leveling: true, default_process_preset: 'Balanced Fast 0.20 @Kobra X' },
    'GET /presets': { process: [{ id: 'Balanced Fast 0.20 @Kobra X', layer_height_mm: 0.2, is_default: true }] },
    'GET /jobs': { jobs: [], next_page_token: null },
    'GET /events': { events: [], cursor: 'c', has_more: false },
    'GET /camera': { pipeline: 'idle', capture: 'unknown' },
    'GET /stream': () => new Response(new ReadableStream()),
    ...answers,
  }
  vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
    const route = `${init.method} ${url.replace('/api/v2', '').replace(/\?.*/, '')}`
    const body = typeof init.body === 'string' ? JSON.parse(init.body) : init.body
    if (init.method !== 'GET') sent.push({ route, body })
    if (!(route in known)) return problem(404, 'not_found')
    let answer = known[route]
    if (typeof answer === 'function') answer = answer({ body, headers: init.headers })
    return answer instanceof Response ? answer : Response.json(answer)
  })
  location.hash = hash
  render(<App client={createClient()} />)
  return { sent }
}
