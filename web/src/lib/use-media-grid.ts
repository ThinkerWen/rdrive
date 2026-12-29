import { useLayoutEffect, useRef, useState, type RefObject } from 'react'

const overscan = 3

export function useMediaGrid(viewport: RefObject<HTMLDivElement | null>, count: number, scope: string, files = false) {
  const rows = useRef<HTMLDivElement>(null)
  const [window, setWindow] = useState({ start: 0, end: 40, top: 0, bottom: 0 })

  useLayoutEffect(() => {
    const panel = viewport.current
    const grid = rows.current
    if (!panel || !grid || !count) return
    let frame = 0
    function measure() {
      if (!panel || !grid) return
      const card = grid.querySelector<HTMLElement>(files ? ':scope > div' : '[data-asset-id]')
      if (!card) return
      const style = getComputedStyle(grid)
      const columns = Math.max(1, style.gridTemplateColumns.split(' ').length)
      const stride = card.getBoundingClientRect().height + (parseFloat(style.rowGap) || 0)
      if (!stride || !panel.clientHeight) return
      const total = Math.ceil(count / columns)
      const first = Math.max(0, Math.min(total - 1, Math.floor(panel.scrollTop / stride)) - overscan)
      const last = Math.min(total, Math.ceil((panel.scrollTop + panel.clientHeight) / stride) + overscan)
      const start = first * columns
      const end = Math.min(count, last * columns)
      const top = first * stride
      const bottom = (total - last) * stride
      setWindow((old) => old.start === start && old.end === end && old.top === top && old.bottom === bottom
        ? old : { start, end, top, bottom })
    }
    function schedule() {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(measure)
    }
    measure()
    const observer = new ResizeObserver(schedule)
    observer.observe(panel)
    observer.observe(grid)
    panel.addEventListener('scroll', schedule, { passive: true })
    return () => {
      cancelAnimationFrame(frame)
      observer.disconnect()
      panel.removeEventListener('scroll', schedule)
    }
  }, [viewport, count, scope, files])

  if (window.start >= count) return { rows, start: 0, end: 40, style: {} }
  return { rows, start: window.start, end: window.end, style: { paddingTop: window.top, paddingBottom: window.bottom } }
}
