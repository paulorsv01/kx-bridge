import { QueryClient } from '@tanstack/react-query'
import { expect, it, vi } from 'vitest'
import { sliced } from '../test/bridge'
import { apply, keys } from './live'
import { sseParser } from './stream'
import type { LogEntry } from './types'

const entry = {
  event_id: 'evt_1',
  occurred_at: '2026-12-23T18:00:00.000Z',
  type: 'printer.error',
  data: { error_id: 'err_1' },
} as LogEntry

it('reads messages cut anywhere, and skips keepalives', () => {
  const seen = vi.fn()
  const parse = sseParser(seen)
  const text = `: keepalive\n\nid: cur_7\nevent: log\ndata: ${JSON.stringify(entry)}\n\nevent: job\ndata: {"id":"a: b"}\n\n`
  for (const character of text) parse(character)
  expect(seen.mock.calls).toEqual([
    [{ event: 'log', data: entry }, 'cur_7'],
    [{ event: 'job', data: { id: 'a: b' } }, null],
  ])
})

it('keeps one copy of a replayed log entry', () => {
  const client = new QueryClient()
  client.setQueryData(keys.events, [])
  apply(client, { event: 'log', data: entry })
  apply(client, { event: 'log', data: entry })
  expect(client.getQueryData(keys.events)).toEqual([entry])
})

it('reads the job lists again when a status changes, not at every progress', () => {
  const client = new QueryClient()
  const refresh = vi.spyOn(client, 'invalidateQueries')
  const lists = () => refresh.mock.calls.filter(([filter]) => filter?.queryKey === keys.jobs).length
  apply(client, { event: 'job', data: sliced({ status: 'printing' }) })
  apply(client, { event: 'job', data: sliced({ status: 'printing' }) })
  expect(lists()).toBe(1)
  apply(client, { event: 'job', data: sliced({ status: 'completed' }) })
  expect(lists()).toBe(2)
})
