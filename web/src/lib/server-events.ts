import { useEffect, useRef } from 'react'

export interface ServerEvent {
  seq: number
  kind: string
  aggregate_id: string
  payload: Record<string, unknown>
  created_at: string
}

const INVALIDATION_EVENT = 'rdrive:invalidate'

export function connectServerEvents(): () => void {
  const source = new EventSource('/api/v1/events', { withCredentials: true })
  source.onmessage = (message) => {
    try {
      const event = JSON.parse(message.data) as ServerEvent
      window.dispatchEvent(
        new CustomEvent<ServerEvent>(INVALIDATION_EVENT, { detail: event }),
      )
    } catch {
      // Ignore malformed frames and keep the connection alive.
    }
  }
  return () => source.close()
}

export function useServerEvents(
  kinds: string[],
  handler: (event: ServerEvent) => void,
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
    const listener = (raw: Event) => {
      const event = (raw as CustomEvent<ServerEvent>).detail
      if (!event) return
      const allowed = kindsKey.split('|')
      if (allowed.length > 0 && allowed[0] && !allowed.includes(event.kind)) return
      if (acceptsRef.current && !acceptsRef.current(event)) return
      window.clearTimeout(timer)
      timer = window.setTimeout(() => handlerRef.current(event), debounceMs)
    }
    window.addEventListener(INVALIDATION_EVENT, listener)
    return () => {
      window.clearTimeout(timer)
      window.removeEventListener(INVALIDATION_EVENT, listener)
    }
  }, [debounceMs, kindsKey])
}
