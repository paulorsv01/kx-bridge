/** A page that takes files: dropped anywhere on it or picked. */
import { useQueryClient } from '@tanstack/react-query'
import { type ReactNode, useRef, useState } from 'react'
import { api } from '../api/client'
import { useAction } from '../api/hooks'
import { keys } from '../api/live'
import { go } from '../route'
import { t } from '../text'
import { Progress } from './ui'

export function UploadArea({ children }: { children: (pick: () => void, uploading: boolean) => ReactNode }) {
  const client = useQueryClient()
  const { run } = useAction()
  const [uploading, setUploading] = useState<string>()
  const [dragging, setDragging] = useState(false)
  const picker = useRef<HTMLInputElement>(null)

  const upload = (files: FileList | null) => {
    const list = Array.from(files ?? [])
    if (!list.length) return
    run(async () => {
      try {
        for (const file of list) {
          setUploading(file.name)
          const stored = await api.upload(file)
          if (list.length === 1) go({ page: 'prepare', id: stored.id })
        }
      } finally {
        setUploading(undefined)
        void client.invalidateQueries({ queryKey: keys.files })
      }
    })
  }

  return (
    <div
      className="flex min-w-0 flex-1 flex-col gap-6 md:min-h-0"
      onDragOver={(event) => {
        event.preventDefault()
        setDragging(true)
      }}
      onDragLeave={(event) => event.currentTarget.contains(event.relatedTarget as Node | null) || setDragging(false)}
      onDrop={(event) => {
        event.preventDefault()
        setDragging(false)
        upload(event.dataTransfer.files)
      }}
    >
      <input
        ref={picker}
        type="file"
        name="file"
        aria-label={t.files.upload}
        multiple
        hidden
        accept=".3mf,.stl,.gcode"
        onChange={(event) => {
          upload(event.target.files)
          event.target.value = ''
        }}
      />
      {children(() => picker.current?.click(), !!uploading)}
      {uploading && (
        <div
          role="status"
          className="fixed inset-x-4 bottom-4 z-10 mx-auto flex max-w-sm flex-col gap-3 rounded-lg bg-sheet p-4 shadow-xl inset-ring inset-ring-line max-md:bottom-[calc(--spacing(18)+env(safe-area-inset-bottom))] dark:shadow-none"
        >
          <p className="text-base wrap-anywhere sm:text-sm">{t.files.uploading(uploading)}</p>
          <Progress value={null} label={t.files.uploading(uploading)} />
        </div>
      )}
      {dragging && (
        <div className="pointer-events-none fixed inset-3 z-10 flex items-center justify-center rounded-lg bg-ground/95 outline-3 outline-ink outline-dashed">
          <p className="type-display">{t.files.drop}</p>
        </div>
      )}
    </div>
  )
}
