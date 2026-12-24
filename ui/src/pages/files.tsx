import { ArrowDownTrayIcon, ArrowUpTrayIcon, CheckIcon, TrashIcon } from '@heroicons/react/16/solid'
import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { useDeferredValue, useRef, useState } from 'react'
import { api, request } from '../api/client'
import { useAction } from '../api/hooks'
import { keys } from '../api/live'
import type { FileKind, StoredFile } from '../api/types'
import { errorText, LoadError } from '../components/errors'
import { Picture } from '../components/picture'
import { useToast } from '../components/toasts'
import { Banner, Button, Confirm, Empty, Input, Loading, Note, Page, Progress, Segmented } from '../components/ui'
import { UploadArea } from '../components/upload'
import { href } from '../route'
import { format, t } from '../text'

export function Files() {
  const [place, setPlace] = useState<'bridge' | 'printer'>('bridge')
  const [search, setSearch] = useState('')
  const [deleting, setDeleting] = useState(false)
  const q = useDeferredValue(search.trim())
  const Place = place === 'bridge' ? OnServer : OnPrinter
  return (
    <UploadArea>
      {(pick, uploading) => (
        <Page
          title={t.files.title}
          action={
            <Button size="md" look="primary" icon={ArrowUpTrayIcon} disabled={uploading} onClick={pick}>
              {t.files.upload}
            </Button>
          }
        >
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="w-full sm:w-72">
              <Segmented
                label={t.files.title}
                options={{ bridge: t.files.onBridge, printer: t.files.onPrinter }}
                value={place}
                onChange={setPlace}
                disabled={deleting}
              />
            </div>
            <div className="w-full sm:w-72">
              <Input
                type="search"
                name="search"
                aria-label={t.files.search}
                placeholder={t.files.search}
                value={search}
                onChange={(event) => setSearch(event.target.value)}
              />
            </div>
          </div>
          <Place search={q} onDeleting={setDeleting} />
        </Page>
      )}
    </UploadArea>
  )
}

/** One that is not drawn by then cannot be. */
const DRAWING_MS = 60_000
const isBeingDrawn = ({ kind, has_thumbnail, uploaded_at }: StoredFile) =>
  kind !== 'gcode' && !has_thumbnail && Date.now() - Date.parse(uploaded_at) < DRAWING_MS

type PlaceProps = { search: string; onDeleting: (deleting: boolean) => void }

function OnServer({ search, onDeleting }: PlaceProps) {
  const client = useQueryClient()
  const { run, busy } = useAction()
  const files = useInfiniteQuery({
    queryKey: [...keys.files, search],
    queryFn: ({ pageParam }) => api.files(search, pageParam),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (page) => page.next_page_token ?? undefined,
    placeholderData: (previous) => previous,
    // The bridge draws a model after it stored it, and the stream says nothing about files.
    refetchInterval: ({ state: { data } }) =>
      data?.pages.some(({ files }) => files.some(isBeingDrawn)) ? 3_000 : false,
  })
  if (files.isPending) return <Loading />
  if (files.isError) return <LoadError error={files.error} onRetry={() => void files.refetch()} />
  const stored = files.data.pages.flatMap((page) => page.files)
  if (!stored.length) return search ? <Note>{t.files.noneFound}</Note> : <Empty title={t.files.none} text={t.files.hint} />
  return (
    <>
      <Library
        items={stored.map(({ id, kind, filename, size_bytes, uploaded_at, has_thumbnail, metadata }) => {
          const duration = metadata.type === 'gcode' && metadata.estimated_duration_s
          return {
            id,
            name: filename,
            kind,
            picture: has_thumbnail ? `/files/${id}/thumbnail` : null,
            size: duration ? format.duration(duration) : format.bytes(size_bytes),
            at: uploaded_at,
            file_id: id,
          }
        })}
        deleteText={t.files.deleteBridge}
        remove={api.deleteFile}
        refresh={() => client.invalidateQueries({ queryKey: keys.files })}
        onDeleting={onDeleting}
        download={(ids) =>
          run(async () => {
            for (const file of stored.filter(({ id }) => ids.has(id))) await download(file)
          })
        }
        downloading={busy}
      />
      {files.hasNextPage && (
        <div>
          <Button disabled={files.isFetchingNextPage} onClick={() => void files.fetchNextPage()}>
            {t.common.more}
          </Button>
        </div>
      )}
    </>
  )
}

async function download(file: StoredFile) {
  const url = URL.createObjectURL(await (await request('GET', `/files/${file.id}/content`)).blob())
  const link = document.createElement('a')
  link.href = url
  link.download = file.filename
  link.click()
  setTimeout(() => URL.revokeObjectURL(url), 60_000)
}

function OnPrinter({ search, onDeleting }: PlaceProps) {
  const storage = useQuery({ queryKey: keys.storage, queryFn: api.printerStorage, retry: false })
  if (storage.isPending) return <Loading />
  if (storage.isError) return <LoadError error={storage.error} onRetry={() => void storage.refetch()} />
  const { files, total_bytes, used_bytes } = storage.data
  const shown = files.filter(({ filename }) => filename.toLowerCase().includes(search.toLowerCase()))
  return (
    <>
      {/* The printer tells its totals only once it has printed. */}
      {total_bytes && used_bytes !== null ? (
        <div className="flex flex-col gap-2 sm:w-72">
          <Progress value={used_bytes / total_bytes} label={t.files.used} />
          <p className="text-base text-soft tabular-nums sm:text-sm">
            {t.files.storage(format.bytes(used_bytes), format.bytes(total_bytes))}
          </p>
        </div>
      ) : (
        files.length > 0 && (
          <Note>{t.files.taken(format.bytes(files.reduce((sum, { size_bytes }) => sum + size_bytes, 0)))}</Note>
        )
      )}
      {!files.length && <Empty title={t.files.printerEmpty} />}
      {!!files.length && !shown.length && <Note>{t.files.noneFound}</Note>}
      <Library
        items={shown.map(({ filename, size_bytes, modified_at, file_id }) => ({
          id: filename,
          name: filename,
          kind: 'gcode',
          picture: file_id && `/files/${file_id}/thumbnail`,
          size: format.bytes(size_bytes),
          at: modified_at,
          file_id,
        }))}
        deleteText={t.files.deletePrinter}
        remove={api.deleteFromPrinter}
        refresh={storage.refetch}
        onDeleting={onDeleting}
      />
    </>
  )
}

type Item = {
  id: string
  name: string
  kind: FileKind
  picture: string | null
  /** How long it prints, or how big it is. */
  size: string
  at: string
  /** The file on the server, which is what opens. */
  file_id: string | null
}

function Library({
  items,
  deleteText,
  remove,
  refresh,
  onDeleting,
  download,
  downloading,
}: {
  items: Item[]
  deleteText: string
  remove: (id: string) => Promise<unknown>
  refresh: () => Promise<unknown>
  onDeleting: (deleting: boolean) => void
  download?: (ids: ReadonlySet<string>) => void
  downloading?: boolean
}) {
  const toast = useToast()
  const list = useRef<HTMLUListElement>(null)
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set())
  const [confirming, setConfirming] = useState(false)
  const [deletion, setDeletion] = useState<{ done: number; total: number }>()
  const [gone, setGone] = useState<ReadonlySet<string>>(new Set())
  const [failed, setFailed] = useState<{ name: string; reason: string }[]>([])
  const shown = items.filter(({ id }) => !gone.has(id))
  // Only what is on screen: a search never leaves a hidden file to be deleted.
  const chosen = shown.filter(({ id }) => selected.has(id))

  // One after another: the printer takes a single file action at a time.
  const deleteChosen = async () => {
    const failures: typeof failed = []
    const deleted = new Set<string>()
    setFailed([])
    onDeleting(true)
    for (const [done, { id, name }] of chosen.entries()) {
      setDeletion({ done, total: chosen.length })
      try {
        await remove(id)
        deleted.add(id)
        setGone(new Set(deleted))
      } catch (error) {
        failures.push({ name, reason: errorText(error) })
      }
    }
    await refresh()
    // The same file can come back later.
    setGone(new Set())
    setSelected(new Set(chosen.filter(({ id }) => !deleted.has(id)).map(({ id }) => id)))
    setFailed(failures)
    setDeletion(undefined)
    onDeleting(false)
    if (!failures.length) toast({ text: t.files.deleted(deleted.size), tone: 'success' })
    // Nobody sees the banner after leaving the page.
    else if (!list.current) toast({ text: t.files.notDeleted(failures.length) })
    // The button that had the focus is gone.
    if (document.activeElement === document.body) list.current?.focus({ preventScroll: true })
  }

  return (
    <>
      {failed.length > 0 && (
        <Banner tone="danger" title={t.files.notDeleted(failed.length)}>
          <ul role="list">
            {failed.map(({ name, reason }) => (
              <li key={name}>{`${name}: ${reason}`}</li>
            ))}
          </ul>
        </Banner>
      )}
      <ul
        ref={list}
        role="list"
        tabIndex={-1}
        className="grid grid-cols-2 gap-x-4 gap-y-7 outline-hidden sm:grid-cols-[repeat(auto-fill,minmax(12rem,1fr))] sm:gap-x-6 sm:gap-y-8"
      >
        {shown.map((item) => (
          <Tile
            key={item.id}
            item={item}
            selected={selected.has(item.id)}
            disabled={!!deletion}
            onSelect={(on) => {
              const next = new Set(selected)
              if (on) next.add(item.id)
              else next.delete(item.id)
              setSelected(next)
            }}
          />
        ))}
      </ul>
      {chosen.length > 0 && (
        <section
          aria-label={t.files.selection}
          className="sticky bottom-4 z-1 flex flex-wrap items-center gap-x-6 rounded-lg bg-sheet p-2 pl-4 shadow-lg max-sm:pb-4 inset-ring inset-ring-line max-md:bottom-[calc(--spacing(16)+env(safe-area-inset-bottom))] dark:shadow-none"
        >
          <div className="flex min-h-12 flex-1 items-center gap-1 max-sm:w-full max-sm:flex-none">
            <p role="status" className="type-label mr-auto text-base tabular-nums sm:mr-3 sm:text-sm">
              {deletion ? t.files.deleting(deletion.done + 1, deletion.total) : t.files.selected(chosen.length)}
            </p>
            {!deletion && (
              <>
                {chosen.length < shown.length && (
                  <Button look="ghost" onClick={() => setSelected(new Set(shown.map(({ id }) => id)))}>
                    {t.files.selectAll}
                  </Button>
                )}
                <Button
                  look="ghost"
                  onClick={() => {
                    setSelected(new Set())
                    setFailed([])
                  }}
                >
                  {t.files.clear}
                </Button>
              </>
            )}
          </div>
          {deletion ? (
            <div className="w-full pr-2 pb-2 sm:w-64 sm:pb-0">
              <Progress value={deletion.done / deletion.total} label={t.files.selection} />
            </div>
          ) : (
            <div className="grid auto-cols-fr grid-flow-col gap-2 max-sm:w-full max-sm:pr-2">
              {download && (
                <Button size="md" icon={ArrowDownTrayIcon} disabled={downloading} onClick={() => download(new Set(chosen.map(({ id }) => id)))}>
                  {t.files.download}
                </Button>
              )}
              <Button size="md" look="danger" icon={TrashIcon} onClick={() => setConfirming(true)}>
                {t.common.delete}
              </Button>
            </div>
          )}
        </section>
      )}
      {confirming && (
        <Confirm
          title={chosen.length === 1 ? t.files.deleteTitle(chosen[0]!.name) : t.files.deleteMany(chosen.length)}
          text={deleteText}
          action={t.common.delete}
          onConfirm={() => void deleteChosen()}
          onClose={() => setConfirming(false)}
        />
      )}
    </>
  )
}

function Tile({
  item: { name, kind, picture, size, at, file_id },
  selected,
  disabled,
  onSelect,
}: {
  item: Item
  selected: boolean
  disabled: boolean
  onSelect: (on: boolean) => void
}) {
  return (
    <li className="group relative flex min-w-0 flex-col gap-2.5">
      <div
        className={`aspect-4/3 overflow-hidden rounded-md outline-offset-2 outline-ink ${selected ? 'outline-3' : ''}`}
      >
        <Picture path={picture} kind={kind} />
      </div>
      <div className="min-w-0 text-base/6 sm:text-sm/5">
        <p className="type-label wrap-anywhere">
          {file_id ? (
            <a
              href={href({ page: 'prepare', id: file_id })}
              className="outline-hidden after:absolute after:inset-0 after:rounded-md after:outline-signal group-hover:underline focus-visible:after:outline-2 focus-visible:after:outline-offset-4"
            >
              {name}
            </a>
          ) : (
            name
          )}
        </p>
        <p className="text-soft tabular-nums">{`${t.files.kind[kind]}, ${size}`}</p>
        <p className="text-soft tabular-nums">{format.dateTime(at)}</p>
        {!file_id && <p className="text-soft">{t.files.onlyThere}</p>}
      </div>
      <label className="absolute top-0 left-0 z-1 grid size-12 place-items-center sm:size-10">
        <input
          type="checkbox"
          aria-label={t.files.select(name)}
          checked={selected}
          disabled={disabled}
          onChange={(event) => onSelect(event.target.checked)}
          className="col-start-1 row-start-1 size-6 appearance-none rounded-sm border-2 border-white/85 bg-black/25 checked:border-signal checked:bg-signal hover:bg-black/45 checked:hover:bg-signal focus-visible:outline-white sm:size-5 forced-colors:appearance-auto"
        />
        {selected && (
          <CheckIcon className="pointer-events-none col-start-1 row-start-1 size-5 fill-ground sm:size-4" aria-hidden="true" />
        )}
      </label>
    </li>
  )
}
