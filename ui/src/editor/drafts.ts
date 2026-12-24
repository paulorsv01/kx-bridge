/** Plates that were changed and not sliced yet, kept in this browser. */
import type { JobCreate } from '../api/types'

const KEY = 'kx.drafts'
const MOST = 5

type Drafts = [place: string, request: JobCreate][]

function all(): Drafts {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? '[]') as Drafts
  } catch {
    return []
  }
}

function store(drafts: Drafts) {
  // A plate with much paint can be more than the browser keeps. Older ones go first.
  for (let from = Math.max(0, drafts.length - MOST); from <= drafts.length; from++) {
    try {
      localStorage.setItem(KEY, JSON.stringify(drafts.slice(from)))
      return
    } catch {}
  }
}

export const drafts = {
  read: (place: string) => all().find(([at]) => at === place)?.[1],
  save: (place: string, request: JobCreate) => store([...all().filter(([at]) => at !== place), [place, request]]),
  drop: (place: string) => store(all().filter(([at]) => at !== place)),
}
