/** Names for the contract's shapes. `npm run generate` writes schema.d.ts. */
import type { components, operations } from './schema'

type Schemas = components['schemas']
type Json<R> = R extends { content: { 'application/json': infer T } } ? T : never
type Answer<Op extends keyof operations, Status extends keyof operations[Op]['responses']> = Json<
  operations[Op]['responses'][Status]
>
type Request<Op extends keyof operations> = operations[Op] extends {
  requestBody?: { content: { 'application/json': infer T } }
}
  ? T
  : never

export type PrinterState = Schemas['PrinterState']
export type PrinterPhase = PrinterState['printer']['phase']
export type FilamentSlot = Schemas['FilamentSlot']
export type SpeedMode = Schemas['SpeedMode']
export type Job = Schemas['Job']
export type JobStatus = Job['status']
export type JobOrigin = Job['origin']
export type JobError = NonNullable<Job['error']>
export type JobCreate = Schemas['JobCreate']
export type Settings = Schemas['Settings']
export type SettingsCatalog = Schemas['SettingsCatalog']
export type SettingDefinition = Schemas['SettingDefinition']
export type MaterialRequest = Schemas['MaterialRequest']
export type PrintRequest = Schemas['PrintRequest']
export type StoredFile = Schemas['StoredFile']
export type FileKind = Schemas['FileKind']
export type PresetCatalog = Schemas['PresetCatalog']
export type Preferences = Schemas['Preferences']
export type PreferencesPatch = Schemas['PreferencesPatch']
export type SystemInfo = Schemas['SystemInfo']
export type UpdateStatus = Schemas['UpdateStatus']
export type CameraStatus = Schemas['CameraStatus']
export type FilamentProfile = Schemas['FilamentProfile']
export type Problem = Schemas['Problem']

export type PrinterStorage = Answer<'listPrinterStorage', 200>
export type FilesPage = Answer<'listFiles', 200>
export type JobsPage = Answer<'listJobs', 200>
export type ProfileImport = Answer<'importFilamentProfiles', 201>
export type StreamToken = Answer<'createStreamToken', 201>
export type LightRequest = Request<'setLight'>
export type TemperaturesRequest = Request<'setTemperatures'>
export type SlotUpdate = { material?: string; color?: string; profile_id?: string | null }

type Entry = { event_id: string; occurred_at: string }
export type PrintJobEvent = Schemas['print-job-event']
export type PrinterErrorEvent = Schemas['printer-error-event']
/** Restated because the generated type intersects both payloads. */
export type LogEntry =
  | (Entry & { type: 'print.job'; data: PrintJobEvent })
  | (Entry & { type: 'printer.error'; data: PrinterErrorEvent })
export type EventsPage = Omit<Schemas['events-page'], 'events'> & { events: LogEntry[] }
