import { ArrowPathIcon, ArrowUpTrayIcon, TrashIcon } from '@heroicons/react/16/solid'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { type ReactNode, useId, useRef, useState } from 'react'
import { api, token } from '../api/client'
import { useAction, usePrinter } from '../api/hooks'
import { keys } from '../api/live'
import type { Preferences, PreferencesPatch } from '../api/types'
import { LoadError } from '../components/errors'
import { Group } from '../components/group'
import { useToast } from '../components/toasts'
import { Button, ButtonLink, Facts, List, Loading, Note, Page, Segmented, Select, Toggle } from '../components/ui'
import { format, t } from '../text'
import { readTheme, setTheme, type Theme } from '../theme'

export function Settings() {
  return (
    <Page title={t.settings.title}>
      <Printing />
      <Browser />
      <Machine />
      <Updates />
    </Page>
  )
}

/** One option: what it is, what it changes, and its control at the side. */
function Row({ label, text, children }: { label: string; text?: string; children: (id: string) => ReactNode }) {
  const id = useId()
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-8 gap-y-3 py-4 first:pt-0 last:pb-0">
      <div className="min-w-0 sm:max-w-md sm:flex-1">
        <label htmlFor={id} className="type-label text-base/6 sm:text-sm/5">
          {label}
        </label>
        {text && <Note>{text}</Note>}
      </div>
      <div className="w-full sm:w-64">{children(id)}</div>
    </div>
  )
}

function Rows({ children }: { children: ReactNode }) {
  return <div className="flex flex-col divide-y divide-line">{children}</div>
}

type Switch = 'auto_leveling' | 'vibration_compensation' | 'camera_on_print' | 'delete_printer_file_after_print' | 'tip_forming_after_feed'

/** Each field saves by itself, so no other client's change is overwritten. */
function Printing() {
  const client = useQueryClient()
  const { run } = useAction()
  const preferences = useQuery({ queryKey: keys.preferences, queryFn: api.preferences })
  const { data: presets } = useQuery({ queryKey: keys.presets, queryFn: api.presets })
  if (preferences.isPending) return <Loading />
  if (preferences.isError) return <LoadError error={preferences.error} onRetry={() => void preferences.refetch()} />
  const current = preferences.data

  const save = (patch: PreferencesPatch) => {
    client.setQueryData(keys.preferences, { ...current, ...patch })
    run(() => api.setPreferences(patch), {
      onSettled: () => void client.invalidateQueries({ queryKey: keys.preferences }),
    })
  }
  const toggle = (name: Switch) => {
    const text = `${name}Text` as const
    return (
      <div className="py-2 last:pb-0 max-sm:first:-mt-4 sm:py-4 sm:first:pt-0">
        <div className="type-label">
          <Toggle
            name={name}
            label={t.settings[name]}
            aria-describedby={text}
            checked={current[name]}
            onChange={(event) => save({ [name]: event.target.checked })}
          />
        </div>
        <div id={text} className="max-w-md pr-16 max-sm:-mt-2 max-sm:pb-2">
          <Note>{t.settings[text]}</Note>
        </div>
      </div>
    )
  }

  return (
    <>
      <Group title={t.settings.printing}>
        <Rows>
          <Row label={t.settings.default_process_preset} text={t.settings.default_process_presetText}>
            {(id) => (
              <Select
                id={id}
                name="default_process_preset"
                value={current.default_process_preset}
                onChange={(event) => save({ default_process_preset: event.target.value })}
              >
                {presets?.process.map(({ id }) => (
                  <option key={id} value={id}>
                    {id.replace(' @Kobra X', '')}
                  </option>
                ))}
              </Select>
            )}
          </Row>
          {toggle('auto_leveling')}
          {toggle('vibration_compensation')}
          {toggle('camera_on_print')}
        </Rows>
      </Group>
      <Group title={t.settings.storage}>
        <Rows>
          {toggle('delete_printer_file_after_print')}
          <Row
            label={t.settings.printer_filename_style}
            text={t.settings.printer_filename_styleText[current.printer_filename_style]}
          >
            {(id) => (
              <Select
                id={id}
                name="printer_filename_style"
                value={current.printer_filename_style}
                onChange={(event) =>
                  save({ printer_filename_style: event.target.value as Preferences['printer_filename_style'] })
                }
              >
                {Object.entries(t.settings.filenameStyle).map(([style, text]) => (
                  <option key={style} value={style}>
                    {text}
                  </option>
                ))}
              </Select>
            )}
          </Row>
        </Rows>
      </Group>
      <Group title={t.settings.filament}>
        <Rows>
          {toggle('tip_forming_after_feed')}
          <Profiles />
        </Rows>
      </Group>
    </>
  )
}

function Profiles() {
  const client = useQueryClient()
  const toast = useToast()
  const { run, busy } = useAction()
  const picker = useRef<HTMLInputElement>(null)
  const { data } = useQuery({ queryKey: keys.profiles, queryFn: api.profiles })
  const own = data?.filter(({ source }) => source === 'user')
  const refresh = () => void client.invalidateQueries({ queryKey: keys.profiles })
  return (
    <div className="flex flex-col gap-4 py-4 last:pb-0">
      <div className="flex flex-wrap items-center justify-between gap-x-8 gap-y-3">
        <div className="max-w-md min-w-0 sm:flex-1">
          <h3 className="type-label text-base/6 sm:text-sm/5">{t.settings.profiles}</h3>
          <Note>{t.settings.profilesText}</Note>
        </div>
        <Button icon={ArrowUpTrayIcon} disabled={busy} onClick={() => picker.current?.click()}>
          {t.settings.import}
        </Button>
      </div>
      <input
        ref={picker}
        type="file"
        name="profiles"
        aria-label={t.settings.import}
        hidden
        accept=".json,.zip"
        onChange={(event) => {
          const file = event.target.files?.[0]
          event.target.value = ''
          if (!file) return
          run(() =>
            api.importProfiles(file).then(({ imported }) => {
              toast({ text: t.settings.imported(imported.length), tone: 'success' })
              refresh()
            }),
          )
        }}
      />
      {!!own?.length && (
        <List>
          {own.map(({ id, name, material_family }) => (
            <li key={id} className="flex items-center justify-between gap-4 py-2 pr-2 pl-4 text-base sm:text-sm">
              <p className="min-w-0 wrap-anywhere">{`${name} (${material_family})`}</p>
              <Button
                look="ghost"
                icon={TrashIcon}
                aria-label={t.settings.deleteProfile(name)}
                disabled={busy}
                onClick={() => run(() => api.deleteProfile(id), { onSuccess: refresh })}
              />
            </li>
          ))}
        </List>
      )}
    </div>
  )
}

function Machine() {
  const { data: system } = useQuery({ queryKey: keys.system, queryFn: api.system })
  const { data: state } = usePrinter()
  if (!system) return null
  return (
    <>
      <Group title={t.settings.printer}>
        <Facts
          items={[
            [t.settings.model, state?.printer.model ?? system.printer.model_id],
            [t.settings.address, system.printer.host],
            [t.settings.firmware, state?.printer.firmware_version ?? t.common.unknown],
          ]}
        />
        <div className="pt-4">
          <Note>{t.settings.managed[system.printer.settings_source]}</Note>
        </div>
      </Group>
      <Group title={t.settings.system}>
        <Facts
          items={[
            [t.settings.version, system.version],
            [
              t.settings.slicer,
              system.slicer.available ? `OrcaSlicer ${system.slicer.version ?? ''}` : t.settings.slicerMissing,
            ],
            [t.settings.free, format.bytes(system.data_dir_bytes_free)],
          ]}
        />
      </Group>
    </>
  )
}

function Updates() {
  const client = useQueryClient()
  const { run, busy } = useAction()
  const { data: update } = useQuery({ queryKey: keys.update, queryFn: api.update })
  if (!update) return null
  const { latest, check_error, checked_at, apply } = update
  const pipeline = apply.pipeline_pr_url
  const news = update.update_available ? latest : null
  return (
    <Group title={t.settings.updates}>
      <div className="flex flex-wrap items-center justify-between gap-x-8 gap-y-3">
        <div className="max-w-md min-w-0 sm:flex-1">
          {news && <p className="type-label text-base/6 sm:text-sm/5">{t.settings.available(news.version)}</p>}
          <Note>
            {news
              ? apply.instructions
              : check_error
                ? check_error.code === 'no_token'
                  ? t.settings.noToken
                  : check_error.message
                : checked_at
                  ? `${t.settings.upToDate} ${t.settings.checkedAt(format.dateTime(checked_at))}`
                  : t.settings.neverChecked}
          </Note>
        </div>
        <div className="flex flex-wrap gap-2">
          {news && pipeline && (
            <ButtonLink look="primary" href={pipeline} target="_blank" rel="noreferrer">
              {t.settings.seePipeline}
            </ButtonLink>
          )}
          {news && (
            <ButtonLink href={news.html_url} target="_blank" rel="noreferrer">
              {t.settings.seeRelease}
            </ButtonLink>
          )}
          <Button
            icon={ArrowPathIcon}
            disabled={busy || check_error?.code === 'no_token'}
            onClick={() => run(() => api.checkForUpdate().then((status) => client.setQueryData(keys.update, status)))}
          >
            {t.settings.check}
          </Button>
        </div>
      </div>
    </Group>
  )
}

function Browser() {
  const client = useQueryClient()
  const [theme, setChosen] = useState<Theme>(readTheme)
  return (
    <Group title={t.settings.browser}>
      <Rows>
        <div className="flex flex-wrap items-center justify-between gap-x-8 gap-y-3 py-4 first:pt-0 last:pb-0">
          <p className="type-label text-base/6 sm:text-sm/5">{t.settings.theme}</p>
          <div className="w-full sm:w-64">
            <Segmented
              label={t.settings.theme}
              options={t.settings.themes}
              value={theme}
              onChange={(theme) => {
                setTheme(theme)
                setChosen(theme)
              }}
            />
          </div>
        </div>
        {token.get() && (
          <div className="flex flex-wrap items-center justify-between gap-x-8 gap-y-3 py-4 last:pb-0">
            <Note>{t.settings.signOutText}</Note>
            <Button
              onClick={() => {
                token.clear()
                void client.resetQueries()
              }}
            >
              {t.settings.signOut}
            </Button>
          </div>
        )}
      </Rows>
    </Group>
  )
}
