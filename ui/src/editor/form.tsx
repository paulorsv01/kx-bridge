/** Every slicing setting, laid out like OrcaSlicer's tabs. */
import { ArrowUturnLeftIcon, MinusIcon, PlusIcon } from '@heroicons/react/16/solid'
import { type ReactNode, type SVGProps, useId, useState } from 'react'
import type { SettingDefinition, Settings } from '../api/types'
import { Button, Input, Note, Segmented, Select, Toggle } from '../components/ui'
import { t } from '../text'
import { changed, filtered, type Level, levels, matches, nameOf, type Pages, parse } from './settings'

const LEVEL_KEY = 'kx.settingsLevel'
const readLevel = () => levels.find((level) => level === localStorage.getItem(LEVEL_KEY)) ?? 'simple'

export function SettingsForm({
  pages,
  settings,
  base,
  filaments,
  onChange,
}: {
  pages: Pages
  /** What was changed here. */
  settings: Settings
  /** What counts without a change. */
  base: (key: string) => string | undefined
  /** By name, for the settings that choose one of them. */
  filaments?: { isChoice: (key: string) => boolean; names: string[] }
  onChange: (settings: Settings) => void
}) {
  const [level, setLevel] = useState<Level>(readLevel)
  const [query, setQuery] = useState('')
  const searching = query.trim() !== ''
  const shown = filtered(pages, (setting) =>
    searching
      ? matches(setting, query)
      : // A change must not hide behind the level.
        levels.indexOf(setting.level) <= levels.indexOf(level) || setting.key in settings,
  )
  return (
    <div className="flex flex-col gap-4">
      <Input
        type="search"
        aria-label={t.editor.search}
        placeholder={t.editor.search}
        value={query}
        onChange={(event) => setQuery(event.target.value)}
      />
      {!searching && (
        <Segmented
          label={t.editor.level}
          options={t.editor.levels}
          value={level}
          onChange={(next) => {
            localStorage.setItem(LEVEL_KEY, next)
            setLevel(next)
          }}
        />
      )}
      {shown.length === 0 && <Note>{t.editor.noSettings}</Note>}
      <div className="divide-y divide-line border-y border-line">
        {shown.map((page) => {
          const count = page.groups.flatMap((group) => group.settings).filter(({ key }) => key in settings).length
          return (
            <details key={`${page.title}${searching}`} open={searching} className="group/page">
              <summary className="flex min-h-12 cursor-pointer items-center justify-between gap-3 text-base sm:min-h-10 sm:text-sm [&::-webkit-details-marker]:hidden">
                <span className="type-label">{page.title}</span>
                <span className="flex items-center gap-2 text-soft">
                  {count > 0 && <span className="text-signal">{t.editor.changed(count)}</span>}
                  <svg viewBox="0 0 8 5" width="8" height="5" fill="none" aria-hidden="true" className="stroke-current group-open/page:rotate-180">
                    <path d="M.5.5 4 4 7.5.5" />
                  </svg>
                </span>
              </summary>
              <div className="flex flex-col gap-6 pt-1 pb-5">
                {page.groups.map((group) => (
                  <fieldset key={group.title} className="flex min-w-0 flex-col gap-1">
                    <legend className="mb-1 text-base text-soft sm:text-sm">{group.title}</legend>
                    {group.settings.map((setting) => (
                      <Setting
                        key={setting.key}
                        setting={setting}
                        label={searching ? nameOf(setting) : setting.label}
                        value={settings[setting.key] ?? base(setting.key) ?? ''}
                        isChanged={setting.key in settings}
                        filaments={filaments?.isChoice(setting.key) ? filaments.names : undefined}
                        onChange={(value) => onChange(changed(settings, setting.key, value, base(setting.key)))}
                      />
                    ))}
                  </fieldset>
                ))}
              </div>
            </details>
          )
        })}
      </div>
    </div>
  )
}

/** An outline, since every row has one. */
const InfoIcon = (props: SVGProps<SVGSVGElement>) => (
  <svg viewBox="0 0 16 16" {...props}>
    <path
      fillRule="evenodd"
      d="M8 1.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13ZM2.75 8a5.25 5.25 0 1 1 10.5 0 5.25 5.25 0 0 1-10.5 0ZM8 4.4A.85.85 0 1 1 8 6.1.85.85 0 0 1 8 4.4ZM7.35 7.1h1.3v4.3h-1.3Z"
    />
  </svg>
)

/** Give the container `--control` for controls of another width. */
export function Setting({
  setting,
  label,
  value,
  isChanged,
  filaments,
  step,
  onChange,
}: {
  setting: SettingDefinition
  label: string
  value: string
  isChanged: boolean
  filaments?: string[]
  /** Adds buttons that change a number by this much. */
  step?: number
  onChange: (value: string | null) => void
}) {
  const [explained, setExplained] = useState(false)
  const id = useId()
  const { kind, help, choices, unit } = setting
  return (
    <div className="flex flex-col gap-1">
      <div className={`relative flex min-h-12 items-center gap-2 sm:min-h-10 ${isChanged ? 'text-signal' : ''}`}>
        {isChanged && (
          // In the margin, so that nothing moves when a value changes.
          <span className="sm:absolute sm:-left-7">
            <Button
              look="ghost"
              icon={ArrowUturnLeftIcon}
              aria-label={t.editor.reset(label)}
              title={t.editor.reset(label)}
              onClick={() => onChange(null)}
            />
          </span>
        )}
        {kind === 'toggle' ? (
          <div className="min-w-0 flex-1">
            <Toggle label={label} checked={value === '1'} onChange={(event) => onChange(event.target.checked ? '1' : '0')} />
          </div>
        ) : (
          <>
            <label htmlFor={id} className="min-w-0 flex-1 text-base/5 sm:text-sm/5">
              {label}
            </label>
            <div className="w-[var(--control,--spacing(32))] shrink-0">
              {choices || filaments ? (
                <Select id={id} value={value} onChange={(event) => onChange(event.target.value)}>
                  {filaments
                    ? [t.editor.automatic, ...filaments].map((name, index) => (
                        <option key={index} value={index}>
                          {name}
                        </option>
                      ))
                    : choices!.map((choice) => (
                        <option key={choice.value} value={choice.value}>
                          {choice.label}
                        </option>
                      ))}
                </Select>
              ) : step ? (
                <Stepper label={label} setting={setting} value={value} step={step} onChange={onChange}>
                  <ValueInput id={id} setting={setting} value={value} unit={unit} onChange={onChange} />
                </Stepper>
              ) : (
                <ValueInput id={id} setting={setting} value={value} unit={unit} onChange={onChange} />
              )}
            </div>
          </>
        )}
        <Button
          look="ghost"
          icon={InfoIcon}
          aria-label={t.editor.help(label)}
          title={t.editor.help(label)}
          aria-expanded={explained}
          onClick={() => setExplained(!explained)}
        />
      </div>
      {explained && (
        <div className="pb-2 whitespace-pre-line">
          <Note>{help}</Note>
        </div>
      )}
    </div>
  )
}

function Stepper({
  label,
  setting,
  value,
  step,
  onChange,
  children,
}: {
  label: string
  setting: SettingDefinition
  value: string
  step: number
  onChange: (value: string) => void
  children: ReactNode
}) {
  /** The next multiple of `step`, or null past the end. */
  const next = (by: 1 | -1) => {
    const steps = Number.parseFloat(value) / step
    return parse(setting, `${(by > 0 ? Math.floor(steps + 1) : Math.ceil(steps - 1)) * step}`)
  }
  const button = (by: 1 | -1) => {
    const target = next(by)
    const name = by > 0 ? t.editor.more(label) : t.editor.less(label)
    return (
      <Button
        icon={by > 0 ? PlusIcon : MinusIcon}
        aria-label={name}
        disabled={target === null}
        onClick={() => target !== null && onChange(target)}
      />
    )
  }
  return (
    <span className="grid grid-cols-[auto_1fr_auto] gap-1 sm:*:min-h-10">
      {button(-1)}
      {children}
      {button(1)}
    </span>
  )
}

function rangeText({ min, max }: SettingDefinition): string {
  if (min !== undefined && max !== undefined) return t.editor.range(`${min}`, `${max}`)
  if (min !== undefined) return t.editor.atLeast(`${min}`)
  return max === undefined ? t.editor.invalid : t.editor.atMost(`${max}`)
}

function ValueInput({
  id,
  setting,
  value,
  unit,
  onChange,
}: {
  id: string
  setting: SettingDefinition
  value: string
  unit?: string
  onChange: (value: string) => void
}) {
  // A percentage shows its sign as the unit, unless the value may also be a length.
  const shown = setting.kind === 'percent' ? value.replace('%', '') : value
  return (
    <DraftInput
      id={id}
      value={shown}
      suffix={shown.endsWith('%') ? undefined : unit}
      hint={rangeText(setting)}
      parse={(text) => parse(setting, text)}
      onCommit={onChange}
    />
  )
}

/** A value that counts once it is complete: on Enter or when the focus leaves. */
export function DraftInput({
  value,
  suffix,
  hint,
  parse,
  onCommit,
  ...props
}: {
  id?: string
  'aria-label'?: string
  value: string
  suffix?: string
  hint?: string
  parse: (text: string) => string | null
  onCommit: (value: string) => void
}) {
  const [draft, setDraft] = useState<string | null>(null)
  const problem = draft !== null && parse(draft) === null ? (hint ?? t.editor.invalid) : null
  const commit = () => {
    const parsed = draft === null ? null : parse(draft)
    setDraft(null)
    if (parsed !== null && draft !== value) onCommit(parsed)
  }
  return (
    <span className="relative block">
      <Input
        {...props}
        inputMode="text"
        autoComplete="off"
        value={draft ?? value}
        aria-invalid={problem !== null}
        title={problem ?? undefined}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === 'Enter') {
            event.preventDefault()
            commit()
          }
          if (event.key === 'Escape') {
            event.stopPropagation()
            setDraft(null)
          }
        }}
        style={suffix ? { paddingRight: `calc(${suffix.length}ch + 1rem)` } : undefined}
      />
      {suffix && (
        <span className="pointer-events-none absolute inset-y-0 right-2.5 flex items-center text-sm text-soft" aria-hidden="true">
          {suffix}
        </span>
      )}
      {problem && (
        <span role="alert" className="absolute top-full right-0 z-10 mt-1 rounded-md bg-fault px-2 py-1 text-sm whitespace-nowrap text-ground">
          {problem}
        </span>
      )}
    </span>
  )
}
