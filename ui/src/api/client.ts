import type * as T from './types'

const TOKEN_KEY = 'kx.token'

export const token = {
  get: () => localStorage.getItem(TOKEN_KEY),
  set: (value: string) => localStorage.setItem(TOKEN_KEY, value),
  clear: () => localStorage.removeItem(TOKEN_KEY),
}

/** Any answer that is not a success. */
export class ApiError extends Error {
  constructor(readonly problem: T.Problem) {
    super(problem.detail ?? problem.title)
  }
}

/**
 * Always `fetch(url, init)`: inside OrcaSlicer the page's fetch is replaced by
 * one that adds the API key to `init.headers`, so no token is stored there.
 */
export async function request(method: string, path: string, init: RequestInit = {}): Promise<Response> {
  const headers: Record<string, string> = { ...(init.headers as Record<string, string>) }
  const stored = token.get()
  if (stored) headers.Authorization = `Bearer ${stored}`
  const response = await fetch(`/api/v2${path}`, { ...init, method, headers })
  if (response.ok) return response
  const fallback = { type: 'about:blank', title: response.statusText, status: response.status, code: 'internal_error' }
  throw new ApiError((await response.json().catch(() => fallback)) as T.Problem)
}

async function json<R>(method: string, path: string, body?: unknown): Promise<R> {
  const init = body === undefined ? {} : { body: JSON.stringify(body), headers: { 'Content-Type': 'application/json' } }
  const response = await request(method, path, init)
  return (response.status === 204 ? undefined : await response.json()) as R
}

const get = <R>(path: string, query: Record<string, string | undefined> = {}) => {
  const given = Object.entries(query).filter((pair): pair is [string, string] => !!pair[1])
  return json<R>('GET', given.length ? `${path}?${new URLSearchParams(given)}` : path)
}

function form<R>(path: string, file: File): Promise<R> {
  const body = new FormData()
  body.append('file', file)
  return request('POST', path, { body }).then((response) => response.json() as Promise<R>)
}

const binary = (path: string) => request('GET', path).then((response) => response.arrayBuffer())

const job = (id: string, action: string, body: unknown = {}) => json<T.Job>('POST', `/jobs/${id}/${action}`, body)

export const api = {
  system: () => get<T.SystemInfo>('/system'),
  update: () => get<T.UpdateStatus>('/system/update'),
  checkForUpdate: () => json<T.UpdateStatus>('POST', '/system/update/check'),
  preferences: () => get<T.Preferences>('/preferences'),
  setPreferences: (patch: T.PreferencesPatch) => json<T.Preferences>('PATCH', '/preferences', patch),

  printer: () => get<T.PrinterState>('/printer'),
  setLight: (light: T.LightRequest) => json('POST', '/printer/light', light),
  setFan: (percent: number) => json('POST', '/printer/fan', { percent }),
  setSpeedMode: (mode: T.SpeedMode) => json('POST', '/printer/speed-mode', { mode }),
  setTemperatures: (targets: T.TemperaturesRequest) => json('POST', '/printer/temperatures', targets),
  printerStorage: () => get<T.PrinterStorage>('/printer/storage'),
  deleteFromPrinter: (name: string) => json('DELETE', `/printer/storage/${encodeURIComponent(name)}`),

  camera: () => get<T.CameraStatus>('/camera'),
  setCapture: (enabled: boolean) => json<T.CameraStatus>('POST', '/camera/capture', { enabled }),
  resetCamera: () => json<T.CameraStatus>('POST', '/camera/reset'),
  cameraToken: () => json<T.StreamToken>('POST', '/camera/stream-token', { scope: 'camera' }),

  updateSlot: (index: number, update: T.SlotUpdate) =>
    json<T.FilamentSlot>('PATCH', `/filament/slots/${index}`, update),
  feedSlot: (index: number, direction: 'load' | 'unload') =>
    json('POST', `/filament/slots/${index}/feed`, { direction }),
  profiles: () => get<{ profiles: T.FilamentProfile[] }>('/filament/profiles').then((page) => page.profiles),
  importProfiles: (file: File) => form<T.ProfileImport>('/filament/profiles', file),
  deleteProfile: (id: string) => json('DELETE', `/filament/profiles/${encodeURIComponent(id)}`),

  files: (q: string, page?: string) => get<T.FilesPage>('/files', { q, page_token: page }),
  file: (id: string) => get<T.StoredFile>(`/files/${id}`),
  upload: (file: File) => form<T.StoredFile>('/files', file),
  deleteFile: (id: string) => json('DELETE', `/files/${id}`),
  presets: () => get<T.PresetCatalog>('/presets'),
  settings: () => get<T.SettingsCatalog>('/presets/settings'),
  geometry: (id: string) => binary(`/files/${id}/geometry`),
  toolpath: (id: string) => binary(`/files/${id}/toolpath`),

  jobs: (state: 'active' | 'ended', page?: string) => get<T.JobsPage>('/jobs', { state, page_token: page }),
  job: (id: string) => get<T.Job>(`/jobs/${id}`),
  jobRequest: (id: string) => get<T.JobCreate>(`/jobs/${id}/request`),
  createJob: (request: T.JobCreate) => json<T.Job>('POST', '/jobs', request),
  sendJob: (id: string) => job(id, 'send'),
  printJob: (id: string, request: T.PrintRequest) => job(id, 'print', request),
  pauseJob: (id: string) => job(id, 'pause'),
  resumeJob: (id: string) => job(id, 'resume'),
  cancelJob: (id: string) => job(id, 'cancel', { confirm: true }),
  discardJob: (id: string) => job(id, 'discard'),

  /** Oldest first, following every page. */
  events: async (query: { job_id: string } | { max_age_ms: string }) => {
    const entries: T.LogEntry[] = []
    let after: string | undefined
    for (;;) {
      const from = after ? { after } : { start: 'oldest' }
      const page = await get<T.EventsPage>('/events', { ...query, ...from, limit: '1000' })
      entries.push(...page.events)
      if (!page.has_more) return entries
      after = page.cursor
    }
  },
}
