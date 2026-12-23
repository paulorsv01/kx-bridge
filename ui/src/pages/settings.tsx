import { ArrowPathIcon, ArrowUpTrayIcon, TrashIcon } from '@heroicons/react/16/solid'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useRef, useState } from 'react'
import { api, token } from '../api/client'
import { useAction, usePrinter } from '../api/hooks'
import { keys } from '../api/live'
import type { Preferences, PreferencesPatch } from '../api/types'
import { LoadError } from '../components/errors'
import { useToast } from '../components/toasts'
import { Button, ButtonLink, Facts, Field, List, Loading, Note, Page, Section, Segmented, Select, Toggle } from '../components/ui'
import { format, t } from '../text'
import { readTheme, setTheme, type Theme } from '../theme'

export function Settings() {
  return (
    <Page title={t.settings.title}>
      <div className="grid grid-cols-1 gap-x-16 gap-y-12 md:grid-cols-2 lg:gap-x-24">
        <div className="flex min-w-0 flex-col gap-12">
          <Printing />
          <Profiles />
        </div>
        <div className="flex min-w-0 flex-col gap-12">
          <System />
          <Updates />
          <Browser />
        </div>
      </div>
    </Page>
  )
}

const toggles = [
  'auto_leveling',
  'vibration_compensation',
  'camera_on_print',
  'delete_printer_file_after_print',
  'tip_forming_after_feed',
] as const satisfies (keyof Preferences)[]

/** Each field saves by itself, so no other client's change is overwritten. */
function Printing() {
  const client = useQueryClient()
  const { run, busy } = useAction()
  const preferences = useQuery({ queryKey: keys.preferences, queryFn: api.preferences })
  const { data: presets } = useQuery({ queryKey: keys.presets, queryFn: api.presets })
  const save = (patch: PreferencesPatch) =>
    run(() => api.setPreferences(patch).then((saved) => client.setQueryData(keys.preferences, saved)))
  return (
    <Section title={t.settings.printing}>
      {preferences.isPending && <Loading />}
      {preferences.isError && <LoadError error={preferences.error} onRetry={() => void preferences.refetch()} />}
      {preferences.data && (
        <>
          <Field label={t.settings.default_process_preset}>
            {(id) => (
              <Select
                id={id}
                name="default_process_preset"
                disabled={busy}
                value={preferences.data.default_process_preset}
                onChange={(event) => save({ default_process_preset: event.target.value })}
              >
                {presets?.process.map(({ id }) => (
                  <option key={id} value={id}>
                    {id.replace(' @Kobra X', '')}
                  </option>
                ))}
              </Select>
            )}
          </Field>
          {toggles.map((name) => (
            <Toggle
              key={name}
              name={name}
              label={t.settings[name]}
              disabled={busy}
              checked={preferences.data[name]}
              onChange={(event) => save({ [name]: event.target.checked })}
            />
          ))}
          <Field label={t.settings.printer_filename_style}>
            {(id) => (
              <Select
                id={id}
                name="printer_filename_style"
                disabled={busy}
                value={preferences.data.printer_filename_style}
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
          </Field>
        </>
      )}
    </Section>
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
    <Section
      title={t.settings.profiles}
      action={
        <Button icon={ArrowUpTrayIcon} disabled={busy} onClick={() => picker.current?.click()}>
          {t.settings.import}
        </Button>
      }
    >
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
      <Note>{t.settings.profilesText}</Note>
      {own?.length === 0 && <Note>{t.settings.noProfiles}</Note>}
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
    </Section>
  )
}

function System() {
  const { data: system } = useQuery({ queryKey: keys.system, queryFn: api.system })
  const { data: state } = usePrinter()
  if (!system) return null
  return (
    <>
      <Section title={t.settings.printer}>
        <Facts
          items={[
            [t.settings.model, state?.printer.model ?? system.printer.model_id],
            [t.settings.address, system.printer.host],
            [t.settings.firmware, state?.printer.firmware_version ?? t.common.unknown],
          ]}
        />
        <Note>{t.settings.managed[system.printer.settings_source]}</Note>
      </Section>
      <Section title={t.settings.system}>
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
      </Section>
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
  return (
    <Section
      title={t.settings.updates}
      action={
        <Button
          icon={ArrowPathIcon}
          disabled={busy || check_error?.code === 'no_token'}
          onClick={() => run(() => api.checkForUpdate().then((status) => client.setQueryData(keys.update, status)))}
        >
          {t.settings.check}
        </Button>
      }
    >
      {update.update_available && latest ? (
        <>
          <p className="type-label text-base sm:text-sm">{t.settings.available(latest.version)}</p>
          <Note>{apply.instructions}</Note>
          <div className="flex flex-wrap gap-2">
            {pipeline && (
              <ButtonLink look="primary" href={pipeline} target="_blank" rel="noreferrer">
                {t.settings.seePipeline}
              </ButtonLink>
            )}
            <ButtonLink href={latest.html_url} target="_blank" rel="noreferrer">
              {t.settings.seeRelease}
            </ButtonLink>
          </div>
        </>
      ) : (
        <Note>
          {check_error
            ? check_error.code === 'no_token'
              ? t.settings.noToken
              : check_error.message
            : checked_at
              ? `${t.settings.upToDate} ${t.settings.checkedAt(format.dateTime(checked_at))}`
              : t.settings.neverChecked}
        </Note>
      )}
    </Section>
  )
}

function Browser() {
  const client = useQueryClient()
  const [theme, setChosen] = useState<Theme>(readTheme)
  return (
    <>
      <Section title={t.settings.theme}>
        <Segmented
          label={t.settings.theme}
          options={t.settings.themes}
          value={theme}
          onChange={(theme) => {
            setTheme(theme)
            setChosen(theme)
          }}
        />
      </Section>
      {token.get() && (
        <Section title={t.settings.session}>
          <div>
            <Button
              onClick={() => {
                token.clear()
                void client.resetQueries()
              }}
            >
              {t.settings.signOut}
            </Button>
          </div>
        </Section>
      )}
    </>
  )
}
