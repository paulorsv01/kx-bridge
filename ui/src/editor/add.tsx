/** Brings models to the plate: a simple shape, a stored file or a new one. */
import { ArrowUpTrayIcon } from '@heroicons/react/16/solid'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useRef, useState } from 'react'
import { api } from '../api/client'
import { useAction } from '../api/hooks'
import { keys } from '../api/live'
import { Thumbnail } from '../components/job'
import { Button, Dialog, Field, Input, Note, Progress, Select } from '../components/ui'
import { t } from '../text'
import type { PartKind } from './mesh'
import { type Shape, shapeFile } from './shapes'

const kinds = Object.keys(t.editor.kind) as PartKind[]

export function AddDialog({
  to,
  onAdd,
  onClose,
}: {
  /** The object that gets a part, or null for a new object. */
  to: string | null
  onAdd: (files: string[], kind: PartKind) => Promise<void>
  onClose: () => void
}) {
  const client = useQueryClient()
  const { run, busy } = useAction()
  const [query, setQuery] = useState('')
  const [kind, setKind] = useState<PartKind>('normal_part')
  const picker = useRef<HTMLInputElement>(null)
  const { data } = useQuery({ queryKey: [...keys.files, 'list', query], queryFn: () => api.files(query) })
  const models = data?.files.filter(({ kind }) => kind !== 'gcode')

  const add = (files: () => Promise<string[]>) => run(async () => onAdd(await files(), kind).then(onClose))
  const upload = (files: File[]) =>
    add(async () => {
      const ids: string[] = []
      for (const file of files) ids.push((await api.upload(file)).id)
      void client.invalidateQueries({ queryKey: keys.files })
      return ids
    })

  return (
    <Dialog title={to === null ? t.editor.addTitle : t.editor.addPartTitle(to)} onClose={onClose}>
      {to !== null && (
        <Field label={t.editor.does}>
          {(id) => (
            <div className="flex flex-col gap-2">
              <Select id={id} value={kind} onChange={(event) => setKind(event.target.value as PartKind)}>
                {kinds.map((kind) => (
                  <option key={kind} value={kind}>
                    {t.editor.kind[kind]}
                  </option>
                ))}
              </Select>
              <Note>{t.editor.kindText[kind]}</Note>
            </div>
          )}
        </Field>
      )}
      <div role="group" aria-label={t.editor.shape} className="flex flex-wrap gap-2">
        {(Object.entries(t.editor.shapes) as [Shape, string][]).map(([shape, label]) => (
          <Button key={shape} disabled={busy} onClick={() => upload([shapeFile(shape)])}>
            {label}
          </Button>
        ))}
        <Button icon={ArrowUpTrayIcon} disabled={busy} onClick={() => picker.current?.click()}>
          {t.files.upload}
        </Button>
        <input
          ref={picker}
          type="file"
          aria-label={t.files.upload}
          hidden
          multiple
          accept=".3mf,.stl"
          onChange={(event) => {
            const files = Array.from(event.target.files ?? [])
            if (files.length) upload(files)
            event.target.value = ''
          }}
        />
      </div>
      {busy && <Progress value={null} label={t.common.loading} />}
      <div className="flex flex-col gap-3">
        <Input
          type="search"
          aria-label={t.files.search}
          placeholder={t.editor.stored}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        {models?.length === 0 && <Note>{t.editor.noModels}</Note>}
        <ul role="list" className="-mx-2 max-h-72 overflow-y-auto">
          {models?.map((file) => (
            <li key={file.id}>
              <button
                type="button"
                disabled={busy}
                onClick={() => add(async () => [file.id])}
                className="flex w-full items-center gap-3 rounded-md p-2 text-left text-base -outline-offset-2 transition-colors duration-100 hover:bg-ink/5 disabled:opacity-50 sm:text-sm"
              >
                <Thumbnail path={file.has_thumbnail ? `/files/${file.id}/thumbnail` : null} kind={t.files.kind[file.kind]} />
                <span className="min-w-0 wrap-anywhere">{file.filename}</span>
              </button>
            </li>
          ))}
        </ul>
      </div>
    </Dialog>
  )
}
