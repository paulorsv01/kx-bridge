import { useMutation, useQuery } from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import { explain } from '../components/errors'
import { useToast } from '../components/toasts'
import { t } from '../text'
import { ApiError, api, request } from './client'
import { keys } from './live'

export const usePrinter = () => useQuery({ queryKey: keys.printer, queryFn: api.printer })

/**
 * Runs one call to the bridge and says so when it fails. The new state arrives
 * by the stream, never from here.
 */
export function useAction() {
  const toast = useToast()
  const { mutate, isPending } = useMutation({
    mutationFn: (action: () => Promise<unknown>) => action(),
    onError: (error) =>
      toast(
        error instanceof ApiError
          ? explain(error.problem.code, error.message)
          : { text: t.common.unreachable, id: 'unreachable' },
      ),
  })
  return { run: mutate, busy: isPending }
}

/** An image behind the token, which `<img>` cannot send. */
export function useImage(path: string | null): string | undefined {
  const { data } = useQuery({
    queryKey: ['image', path],
    queryFn: () => request('GET', path!).then((response) => response.blob()),
    enabled: path !== null,
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  })
  const [url, setUrl] = useState<string>()
  useEffect(() => {
    if (!data) return
    const made = URL.createObjectURL(data)
    setUrl(made)
    return () => {
      setUrl(undefined)
      URL.revokeObjectURL(made)
    }
  }, [data])
  return url
}
