/** The layout of the history, the log and the settings: headings on one side, what belongs to them on the other. */
import type { ReactNode } from 'react'
import { format } from '../text'

export function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="grid grid-cols-1 gap-x-12 gap-y-4 border-t border-line pt-5 lg:grid-cols-[13rem_minmax(0,1fr)]">
      <h2 className="type-title text-balance">{title}</h2>
      <div className="min-w-0">{children}</div>
    </section>
  )
}

/** The items of each day, both newest first. */
export function byDay<T>(items: T[], at: (item: T) => string): [day: string, items: T[]][] {
  const days = new Map<string, T[]>()
  for (const item of items.toSorted((a, b) => Date.parse(at(b)) - Date.parse(at(a)))) {
    const day = format.day(at(item))
    days.set(day, [...(days.get(day) ?? []), item])
  }
  return [...days]
}
