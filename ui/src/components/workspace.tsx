/** The plate with what belongs to it at its side: the layout of preparing, checking and printing. */
import type { ReactNode } from 'react'
import { readable } from '../color'

/** From `md` on it fills the window, and only the side scrolls. On a phone the page scrolls and `foot` stays in reach. */
export function Workspace({
  stage,
  below,
  foot,
  color,
  children,
}: {
  /** Fills its box: `absolute inset-0`, or a flex item. */
  stage: ReactNode
  /** A strip under the plate. */
  below?: ReactNode
  /** The main action. Always in view. */
  foot?: ReactNode
  /** What it prints with, for `bg-filament` and `Readout`. */
  color?: string | null
  children: ReactNode
}) {
  return (
    <div
      className="flex flex-1 flex-col md:min-h-0 md:flex-row"
      style={color ? ({ '--filament': color, '--on-filament': readable(color) } as React.CSSProperties) : undefined}
    >
      <div className="flex min-w-0 flex-col md:min-h-0 md:flex-1">
        <div className="relative isolate flex h-[46dvh] min-h-72 overflow-hidden bg-stage md:h-auto md:min-h-0 md:flex-1">
          {stage}
        </div>
        {below && <div className="border-t border-line bg-sheet">{below}</div>}
      </div>
      <aside className="flex flex-1 flex-col bg-ground md:min-h-0 md:w-80 md:flex-none md:border-l md:border-line lg:w-96">
        {/* It scrolls, so nothing in it may shrink: a child that clips its corners would lose its content. */}
        <div className="flex flex-1 flex-col gap-6 p-4 *:shrink-0 sm:p-6 md:min-h-0 md:overflow-y-auto">{children}</div>
        {foot && (
          <div className="border-t border-line bg-ground p-4 max-md:sticky max-md:bottom-[calc(3.5rem+env(safe-area-inset-bottom))] max-md:z-1 sm:px-6">
            {foot}
          </div>
        )}
      </aside>
    </div>
  )
}
