import { useEffect, useRef } from 'react'
import { api, ApiError } from '@/api'

export interface ServerEvent {
  seq: number
  kind: string
  aggregate_id: string
  payload: Record<string, unknown>
  created_at: string
}

const INVALIDATION_EVENT = 'rdrive:invalidate'
const RECONNECTED_EVENT = 'rdrive:reconnected'

export function connectServerEvents(ownerId: string): () => void {
  let source: EventSource
  let retry: number | undefined
  let closed = false
  let interrupted = false
  let delay = 3000

  async function reconnect() {
    try {
      const session = await api.get<{ kind: string; user?: { id: string } }>('/auth/me')
      if (!closed && session.kind === 'user' && session.user?.id === ownerId) open()
    } catch (cause) {
      if (closed || (cause instanceof ApiError && cause.status === 401)) return
      delay = Math.min(delay * 2, 30000)
      retry = window.setTimeout(reconnect, delay)
    }
  }

  function open() {
    source = new EventSource('/api/v1/events', { withCredentials: true })
    source.onerror = () => {
      if (closed) return
      source.close()
      interrupted = true
      retry = window.setTimeout(reconnect, delay)
      delay = Math.min(delay * 2, 30000)
    }
    source.onopen = () => {
      delay = 3000
      if (!interrupted) return
      interrupted = false
      window.dispatchEvent(new Event(RECONNECTED_EVENT))
    }
    source.onmessage = invalidate
  }

  function invalidate(message: MessageEvent) {
    try {
      const event = JSON.parse(message.data) as ServerEvent
      window.dispatchEvent(
        new CustomEvent<ServerEvent>(INVALIDATION_EVENT, { detail: event }),
      )
    } catch {
      // Ignore malformed frames and keep the connection alive.
    }
  }
  open()
  return () => {
    closed = true
    window.clearTimeout(retry)
    source.close()
  }
}

export function useServerEvents(
  kinds: string[],
  handler: () => void,
  debounceMs = 180,
  accepts?: (event: ServerEvent) => boolean,
) {
  const handlerRef = useRef(handler)
  handlerRef.current = handler
  const acceptsRef = useRef(accepts)
  acceptsRef.current = accepts
  const kindsKey = kinds.join('|')

  useEffect(() => {
    let timer: number | undefined
    const refresh = () => {
      window.clearTimeout(timer)
      timer = window.setTimeout(() => handlerRef.current(), debounceMs)
    }
    const listener = (raw: Event) => {
      const event = (raw as CustomEvent<ServerEvent>).detail
      if (!event) return
      const allowed = kindsKey.split('|')
      if (allowed.length > 0 && allowed[0] && !allowed.includes(event.kind)) return
      if (acceptsRef.current && !acceptsRef.current(event)) return
      refresh()
    }
    window.addEventListener(RECONNECTED_EVENT, refresh)
    window.addEventListener(INVALIDATION_EVENT, listener)
    return () => {
      window.clearTimeout(timer)
      window.removeEventListener(RECONNECTED_EVENT, refresh)
      window.removeEventListener(INVALIDATION_EVENT, listener)
    }
  }, [debounceMs, kindsKey])
}
