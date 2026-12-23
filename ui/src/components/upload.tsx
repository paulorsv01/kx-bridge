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
      className="flex min-h-[calc(100dvh-10rem)] flex-col gap-6"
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
      {uploading && (
        <div role="status" className="flex flex-col gap-2">
          <p className="truncate text-base sm:text-sm">{t.files.uploading(uploading)}</p>
          <Progress value={null} label={t.files.uploading(uploading)} />
        </div>
      )}
      {children(() => picker.current?.click(), !!uploading)}
      {dragging && (
        <div className="pointer-events-none fixed inset-3 z-10 flex items-center justify-center rounded-lg bg-ground/85 outline-3 outline-ink outline-dashed">
          <p className="type-display">{t.files.drop}</p>
        </div>
      )}
    </div>
  )
}
