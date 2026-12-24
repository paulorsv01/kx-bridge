/** The few settings that most prints need, next to what they do. */
import type { Settings, SettingsCatalog } from '../api/types'
import { t } from '../text'
import { Cutaway } from './cutaway'
import { Setting } from './form'
import { allSettings, changed } from './settings'

type Key = keyof typeof t.editor.common

const order = Object.keys(t.editor.common) as Key[]
const steps: Partial<Record<Key, number>> = { sparse_infill_density: 5, wall_loops: 1 }
/** These say how, and matter only with supports on. */
const supportDetails: Key[] = ['support_type', 'support_on_build_plate_only']

export function CommonSettings({
  pages,
  settings,
  base,
  onChange,
}: {
  pages: SettingsCatalog['process']
  settings: Settings
  base: (key: string) => string | undefined
  onChange: (settings: Settings) => void
}) {
  const known = allSettings(pages)
  const value = (key: string) => settings[key] ?? base(key) ?? ''
  const hasSupport = value('enable_support') === '1'
  const rows = order.flatMap((key) => {
    const setting = known.find((setting) => setting.key === key)
    return setting && (hasSupport || !supportDetails.includes(key)) ? [{ key, setting }] : []
  })
  if (!rows.length) return null
  return (
    <div className="flex flex-col gap-1 [--control:--spacing(46)] sm:[--control:--spacing(36)]">
      <Cutaway
        walls={Number(value('wall_loops'))}
        infill={Number.parseFloat(value('sparse_infill_density')) || 0}
        support={hasSupport}
        brim={value('brim_type') !== 'no_brim'}
      />
      {rows.map(({ key, setting }) => (
        <Setting
          key={key}
          setting={setting}
          label={t.editor.common[key]}
          value={value(key)}
          isChanged={key in settings}
          step={steps[key]}
          onChange={(next) => onChange(changed(settings, key, next, base(key)))}
        />
      ))}
    </div>
  )
}
