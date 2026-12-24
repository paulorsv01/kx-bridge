/** What the slicer can be told, and which value counts. */
import type { SettingDefinition, Settings, SettingsCatalog } from '../api/types'

export type Pages = SettingsCatalog['process']
export type Level = SettingDefinition['level']
export const levels: Level[] = ['simple', 'advanced', 'expert']

export const allSettings = (pages: Pages) => pages.flatMap(({ groups }) => groups).flatMap(({ settings }) => settings)

export const nameOf = ({ label, full_label }: SettingDefinition) => full_label ?? label

/** The pages with only the settings that `keep` accepts. */
export function filtered(pages: Pages, keep: (setting: SettingDefinition) => boolean): Pages {
  return pages
    .map((page) => ({
      ...page,
      groups: page.groups
        .map((group) => ({ ...group, settings: group.settings.filter(keep) }))
        .filter(({ settings }) => settings.length),
    }))
    .filter(({ groups }) => groups.length)
}

/** Every word of the query, anywhere in the name. */
export function matches(setting: SettingDefinition, query: string): boolean {
  const text = `${setting.label} ${setting.full_label ?? ''} ${setting.key.replaceAll('_', ' ')}`.toLowerCase()
  return query.toLowerCase().split(/\s+/).every((word) => text.includes(word))
}

/** The value as the slicer writes it, or null when it would refuse it. */
export function parse({ kind, min, max }: SettingDefinition, text: string): string | null {
  const trimmed = text.trim().replace(',', '.')
  const share = trimmed.endsWith('%')
  const digits = share ? trimmed.slice(0, -1).trim() : trimmed
  const value = Number(digits)
  if (digits === '' || !Number.isFinite(value)) return null
  if (kind === 'integer' && !Number.isInteger(value)) return null
  if (kind === 'number_or_percent' && share) return value >= 0 && value <= 1000 ? `${value}%` : null
  if (share && kind !== 'percent') return null
  if (value < (min ?? -1e6) || value > (max ?? 1e6)) return null
  return kind === 'percent' ? `${value}%` : `${value}`
}

/** The changes with one more, or one less when it is what counts anyway. */
export function changed(settings: Settings, key: string, value: string | null, base: string | undefined): Settings {
  const { [key]: _, ...rest } = settings
  return value === null || value === base ? rest : { ...rest, [key]: value }
}
