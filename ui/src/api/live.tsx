import { type QueryClient, useQueryClient } from '@tanstack/react-query'
import { createContext, type ReactNode, useContext, useEffect, useState } from 'react'
import { follow, type StreamMessage } from './stream'
import type { Job, LogEntry, PrinterErrorEvent } from './types'

export const keys = {
  printer: ['printer'],
  jobs: ['jobs'],
  job: (id: string) => ['job', id],
  events: ['events'],
  jobEvents: (id: string) => ['events', id],
  files: ['files'],
  storage: ['storage'],
  preferences: ['preferences'],
  profiles: ['profiles'],
  presets: ['presets'],
  system: ['system'],
  update: ['update'],
  camera: ['camera'],
}

/** The stream writes into the same cache the queries read. */
export function apply(client: QueryClient, message: StreamMessage) {
  if (message.event === 'state') {
    client.setQueryData(keys.printer, message.data)
  } else if (message.event === 'job') {
    const job = message.data
    const known = client.getQueryData<Job>(keys.job(job.id))
    client.setQueryData(keys.job(job.id), job)
    // Progress alone changes no list.
    if (known?.status !== job.status) {
      void client.invalidateQueries({ queryKey: keys.jobs })
      void client.invalidateQueries({ queryKey: keys.storage })
    }
  } else {
    const entry = message.data
    client.setQueryData<LogEntry[]>(keys.events, (entries) =>
      entries && !entries.some((known) => known.event_id === entry.event_id) ? [...entries, entry] : entries,
    )
    if (entry.type === 'print.job') {
      void client.invalidateQueries({ queryKey: keys.jobEvents(entry.data.job_id), exact: true })
    }
  }
}

const Connection = createContext(true)

/** `false` once the bridge itself has been out of reach for 10 s. */
export const useBridgeReachable = () => useContext(Connection)

export function LiveProvider({
  children,
  onError,
}: {
  children: ReactNode
  onError: (error: PrinterErrorEvent) => void
}) {
  const client = useQueryClient()
  const [reachable, setReachable] = useState(true)
  useEffect(() => {
    const controller = new AbortController()
    let lost: ReturnType<typeof setTimeout> | undefined
    let connected = false
    const onConnection = (open: boolean) => {
      if (open) {
        clearTimeout(lost)
        lost = undefined
        setReachable(true)
        // Job rows are not replayed, so read again what may have been missed.
        if (connected) void client.invalidateQueries()
        connected = true
      } else {
        lost ??= setTimeout(() => setReachable(false), 10_000)
      }
    }
    const onMessage = (message: StreamMessage) => {
      apply(client, message)
      if (message.event === 'log' && message.data.type === 'printer.error' && message.data.data.state === 'raised') {
        onError(message.data.data)
      }
    }
    void follow(controller.signal, onMessage, onConnection)
    return () => {
      controller.abort()
      clearTimeout(lost)
    }
  }, [client, onError])
  return <Connection value={reachable}>{children}</Connection>
}
