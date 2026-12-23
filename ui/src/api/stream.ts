import { request } from './client'
import type { Job, LogEntry, PrinterState } from './types'

export type StreamMessage =
  | { event: 'state'; data: PrinterState }
  | { event: 'job'; data: Job }
  | { event: 'log'; data: LogEntry }

/** Splits a server-sent event stream. Comments have no `data`, so they yield nothing. */
export function sseParser(onMessage: (message: StreamMessage, id: string | null) => void) {
  let buffer = ''
  return (chunk: string) => {
    buffer += chunk
    const messages = buffer.split('\n\n')
    buffer = messages.pop() ?? ''
    for (const message of messages) {
      const fields = new Map<string, string>()
      for (const line of message.split('\n')) {
        const colon = line.indexOf(':')
        if (colon > 0) fields.set(line.slice(0, colon), line.slice(colon + 1).trimStart())
      }
      const [event, data] = [fields.get('event'), fields.get('data')]
      if (event && data) {
        onMessage({ event, data: JSON.parse(data) } as StreamMessage, fields.get('id') ?? null)
      }
    }
  }
}

const RETRY_MS = 2_000
/** The bridge sends a keepalive every 15 s. */
const SILENCE_MS = 40_000

/**
 * Follows `/stream` until aborted, reconnecting after the last log entry seen.
 * `fetch` instead of EventSource, because it can send the token.
 */
export async function follow(
  signal: AbortSignal,
  onMessage: (message: StreamMessage) => void,
  onConnection: (open: boolean) => void,
) {
  let last: string | null = null
  while (!signal.aborted) {
    const attempt = new AbortController()
    const stop = () => attempt.abort()
    signal.addEventListener('abort', stop)
    let silence = setTimeout(stop, SILENCE_MS)
    try {
      const headers: Record<string, string> = last ? { 'Last-Event-ID': last } : {}
      const response = await request('GET', '/stream', { signal: attempt.signal, headers })
      onConnection(true)
      const reader = response.body!.getReader()
      const decoder = new TextDecoder()
      const parse = sseParser((message, id) => {
        last = id ?? last
        onMessage(message)
      })
      for (;;) {
        const { done, value } = await reader.read()
        if (done) break
        clearTimeout(silence)
        silence = setTimeout(stop, SILENCE_MS)
        parse(decoder.decode(value, { stream: true }))
      }
    } catch (error) {
      if (!signal.aborted) console.warn('stream', error)
    }
    clearTimeout(silence)
    signal.removeEventListener('abort', stop)
    if (signal.aborted) return
    onConnection(false)
    await new Promise((resolve) => setTimeout(resolve, RETRY_MS))
  }
}
