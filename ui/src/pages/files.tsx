import { ArrowDownTrayIcon, ArrowUpTrayIcon, TrashIcon } from '@heroicons/react/16/solid'
import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { type ReactNode, useDeferredValue, useState } from 'react'
import { api, request } from '../api/client'
import { useAction } from '../api/hooks'
import { keys } from '../api/live'
import type { StoredFile } from '../api/types'
import { LoadError } from '../components/errors'
import { Thumbnail } from '../components/job'
import { Button, ButtonLink, Confirm, Empty, Input, List, Loading, Note, Page, Progress, Segmented } from '../components/ui'
import { UploadArea } from '../components/upload'
import { href } from '../route'
import { format, t } from '../text'

export function Files() {
  const [place, setPlace] = useState<'bridge' | 'printer'>('bridge')
  const [search, setSearch] = useState('')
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
            <Segmented
              label={t.files.title}
              options={{ bridge: t.files.onBridge, printer: t.files.onPrinter }}
              value={place}
              onChange={setPlace}
            />
            {place === 'bridge' && (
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
            )}
          </div>
          {place === 'bridge' ? <Stored search={search} /> : <OnPrinter />}
        </Page>
      )}
    </UploadArea>
  )
}

function Row({
  thumbnail,
  name,
  detail,
  actions,
}: {
  thumbnail?: ReactNode
  name: string
  detail: string
  actions: ReactNode
}) {
  return (
    <li className="flex flex-wrap items-center gap-x-4 gap-y-2 p-3 pr-4">
      <div className="flex min-w-64 flex-1 items-center gap-4">
        {thumbnail}
        <div className="min-w-0 text-base/6 sm:text-sm/5">
          <p className="type-label wrap-anywhere">{name}</p>
          <p className="text-soft tabular-nums">{detail}</p>
        </div>
      </div>
      <div className="flex items-center gap-1">{actions}</div>
    </li>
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

function Stored({ search }: { search: string }) {
  const client = useQueryClient()
  const { run, busy } = useAction()
  const [deleting, setDeleting] = useState<StoredFile>()
  const q = useDeferredValue(search.trim())
  const files = useInfiniteQuery({
    queryKey: [...keys.files, q],
    queryFn: ({ pageParam }) => api.files(q, pageParam),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (page) => page.next_page_token ?? undefined,
    placeholderData: (previous) => previous,
  })
  const shown = files.data?.pages.flatMap((page) => page.files)
  if (files.isPending) return <Loading />
  if (files.isError) return <LoadError error={files.error} onRetry={() => void files.refetch()} />
  if (!shown?.length && !q) return <Empty title={t.files.none} text={t.files.hint} />
  return (
    <>
      {!shown?.length && <Note>{t.files.noneFound}</Note>}
      <List>
        {shown?.map((file) => (
          <Row
            key={file.id}
            thumbnail={
              <Thumbnail path={file.has_thumbnail ? `/files/${file.id}/thumbnail` : null} kind={t.files.kind[file.kind]} />
            }
            name={file.filename}
            detail={[
              format.bytes(file.size_bytes),
              format.dateTime(file.uploaded_at),
              file.metadata.type === 'gcode' &&
                file.metadata.estimated_duration_s &&
                format.duration(file.metadata.estimated_duration_s),
            ]
              .filter(Boolean)
              .join(', ')}
            actions={
              <>
                <ButtonLink href={href({ page: 'prepare', id: file.id })}>{t.files.prepare}</ButtonLink>
                <Button
                  look="ghost"
                  icon={ArrowDownTrayIcon}
                  aria-label={`${t.files.download} ${file.filename}`}
                  disabled={busy}
                  onClick={() => run(() => download(file))}
                />
                <Button
                  look="ghost"
                  icon={TrashIcon}
                  aria-label={`${t.common.delete} ${file.filename}`}
                  onClick={() => setDeleting(file)}
                />
              </>
            }
          />
        ))}
      </List>
      {files.hasNextPage && (
        <div>
          <Button disabled={files.isFetchingNextPage} onClick={() => void files.fetchNextPage()}>
            {t.common.more}
          </Button>
        </div>
      )}
      {deleting && (
        <Confirm
          title={t.files.deleteTitle(deleting.filename)}
          text={t.files.deleteBridge}
          action={t.common.delete}
          onConfirm={() =>
            run(() => api.deleteFile(deleting.id), {
              onSuccess: () => void client.invalidateQueries({ queryKey: keys.files }),
            })
          }
          onClose={() => setDeleting(undefined)}
        />
      )}
    </>
  )
}

function OnPrinter() {
  const { run } = useAction()
  const [deleting, setDeleting] = useState<string>()
  const storage = useQuery({ queryKey: keys.storage, queryFn: api.printerStorage, retry: false })
  if (storage.isPending) return <Loading />
  if (storage.isError) return <LoadError error={storage.error} onRetry={() => void storage.refetch()} />
  const { files, total_bytes, used_bytes } = storage.data
  return (
    <>
      {!!total_bytes && used_bytes !== null && (
        <div className="flex max-w-xs flex-col gap-2">
          <p className="text-base text-soft tabular-nums sm:text-sm">
            {t.files.storage(format.bytes(used_bytes), format.bytes(total_bytes))}
          </p>
          <Progress value={used_bytes / total_bytes} label={t.files.onPrinter} />
        </div>
      )}
      {!files.length && <Empty title={t.files.printerEmpty} />}
      <List>
        {files.map((file) => (
          <Row
            key={file.filename}
            name={file.filename}
            detail={`${format.bytes(file.size_bytes)}, ${format.dateTime(file.modified_at)}`}
            actions={
              <>
                {file.file_id && (
                  <ButtonLink href={href({ page: 'prepare', id: file.file_id })}>{t.files.prepare}</ButtonLink>
                )}
                <Button
                  look="ghost"
                  icon={TrashIcon}
                  aria-label={`${t.common.delete} ${file.filename}`}
                  onClick={() => setDeleting(file.filename)}
                />
              </>
            }
          />
        ))}
      </List>
      {deleting && (
        <Confirm
          title={t.files.deleteTitle(deleting)}
          text={t.files.deletePrinter}
          action={t.common.delete}
          onConfirm={() =>
            run(() => api.deleteFromPrinter(deleting), { onSuccess: () => void storage.refetch() })
          }
          onClose={() => setDeleting(undefined)}
        />
      )}
    </>
  )
}
