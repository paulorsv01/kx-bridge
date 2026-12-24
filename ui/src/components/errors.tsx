import { ApiError } from '../api/client'
import { t } from '../text'
import { Banner, Button } from './ui'

/** Codes whose message carries what the printer or the slicer said. */
const quoted = new Set(['printer_rejected', 'printer_failed', 'printer_paused', 'upload_failed', 'slicer_failed', 'model_invalid', 'slots_changed'])

/** What to say about a stable error code, and the original text when it adds something. */
export function explain(code: string, message: string): { text: string; detail?: string } {
  const known = (t.problem as Record<string, string>)[code]
  if (!known) return { text: message }
  return quoted.has(code) ? { text: known, detail: message } : { text: known }
}

export function errorText(error: unknown): string {
  // fetch itself failed: there was no answer at all.
  return error instanceof ApiError ? explain(error.problem.code, error.message).text : t.common.unreachable
}

export function HelpLink({ code, href }: { code?: number | null; href?: string | null }) {
  if (!code || !href?.startsWith('https://')) return null
  return (
    <a href={href} target="_blank" rel="noreferrer" className="type-label underline decoration-ink/30 underline-offset-2 hover:decoration-ink">
      {t.common.help(code)}
    </a>
  )
}

export function LoadError({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  return (
    <Banner tone="danger">
      <p>{errorText(error)}</p>
      <div className="pt-3">
        <Button onClick={onRetry}>{t.common.retry}</Button>
      </div>
    </Banner>
  )
}
