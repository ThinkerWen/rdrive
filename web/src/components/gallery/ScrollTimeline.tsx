import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { RefObject } from 'react'
import { useLocale } from '@/i18n'
import type { MasonryTile } from '@/lib/use-masonry'
import { cn } from '@/lib/utils'

interface DateNode {
  key: string
  label: string
  top: number
}

interface ScrollTimelineProps {
  anchor: RefObject<HTMLDivElement | null>
  tiles: MasonryTile[]
  contentHeight: number
}

const DAY = 24 * 60 * 60 * 1000
const dayGranularitySpan = 45 * DAY

function tileDate(tile: MasonryTile) {
  const date = new Date(tile.asset.capture_time ?? tile.asset.created_at)
  return Number.isNaN(date.getTime()) ? null : date
}

function dateKey(date: Date, byDay: boolean) {
  const month = String(date.getMonth() + 1).padStart(2, '0')
  if (!byDay) return `${date.getFullYear()}-${month}`
  return `${date.getFullYear()}-${month}-${String(date.getDate()).padStart(2, '0')}`
}

function buildNodes(tiles: MasonryTile[], locale: string): DateNode[] {
  const dates = tiles.map(tileDate)
  let oldest = Infinity
  let newest = -Infinity
  for (const date of dates) {
    if (!date) continue
    oldest = Math.min(oldest, date.getTime())
    newest = Math.max(newest, date.getTime())
  }
  if (!Number.isFinite(oldest) || !Number.isFinite(newest)) return []
  const byDay = newest - oldest <= dayGranularitySpan
  const format = new Intl.DateTimeFormat(locale, byDay
    ? { year: 'numeric', month: 'short', day: 'numeric' }
    : { year: 'numeric', month: 'long' })
  const seen = new Set<string>()
  const nodes: DateNode[] = []
  tiles.forEach((tile, index) => {
    const date = dates[index]
    if (!date) return
    const key = dateKey(date, byDay)
    if (seen.has(key)) return
    seen.add(key)
    nodes.push({ key, label: format.format(date), top: tile.top })
  })
  return nodes.sort((left, right) => left.top - right.top)
}

export function ScrollTimeline({ anchor, tiles, contentHeight }: ScrollTimelineProps) {
  const locale = useLocale()
  const [viewportHeight, setViewportHeight] = useState(0)
  const [indicator, setIndicator] = useState<string | null>(null)
  const hideTimer = useRef<number | null>(null)
  const nodes = useMemo(() => buildNodes(tiles, locale), [tiles, locale])
  const nodesRef = useRef(nodes)
  nodesRef.current = nodes

  function revealLabel(label: string) {
    setIndicator(label)
    if (hideTimer.current !== null) window.clearTimeout(hideTimer.current)
    hideTimer.current = window.setTimeout(() => {
      hideTimer.current = null
      setIndicator(null)
    }, 1200)
  }

  useLayoutEffect(() => {
    const panel = anchor.current?.parentElement
    if (!panel) return
    function update() {
      if (panel) setViewportHeight(panel.clientHeight)
    }
    update()
    const observer = new ResizeObserver(update)
    observer.observe(panel)
    return () => observer.disconnect()
  }, [anchor])

  useEffect(() => {
    const panel = anchor.current?.parentElement
    if (!panel) return
    const target: HTMLElement = panel
    let frame = 0
    function onScroll() {
      if (frame) return
      frame = window.requestAnimationFrame(() => {
        frame = 0
        const current = nodesRef.current
        if (!current.length) return
        let active = current[0]
        for (const node of current) {
          if (node.top > target.scrollTop + 24) break
          active = node
        }
        revealLabel(active.label)
      })
    }
    target.addEventListener('scroll', onScroll, { passive: true })
    return () => {
      target.removeEventListener('scroll', onScroll)
      if (frame) window.cancelAnimationFrame(frame)
      if (hideTimer.current !== null) {
        window.clearTimeout(hideTimer.current)
        hideTimer.current = null
      }
    }
  }, [anchor])

  const trackHeight = Math.max(0, viewportHeight - 24)
  const scrollable = viewportHeight > 0 && contentHeight > viewportHeight + 1
  const scrollRange = Math.max(1, contentHeight - viewportHeight)
  const ticks = useMemo(() => {
    if (!scrollable) return []
    const result: Array<DateNode & { y: number }> = []
    let lastY = -Infinity
    for (const node of nodes) {
      const y = Math.min(1, Math.max(0, node.top / scrollRange)) * trackHeight
      if (y - lastY < 7) continue
      lastY = y
      result.push({ ...node, y })
    }
    return result
  }, [nodes, scrollable, scrollRange, trackHeight])

  if (!scrollable || !ticks.length) return null

  function jump(node: DateNode) {
    const panel = anchor.current?.parentElement
    if (!panel) return
    revealLabel(node.label)
    panel.scrollTo({ top: Math.max(0, node.top), behavior: 'smooth' })
  }

  return (
    <div className="pointer-events-none sticky top-0 z-20 h-0 w-full">
      <div className="absolute inset-x-0 top-0" style={{ height: viewportHeight }}>
        <div
          className={cn(
            'pointer-events-none absolute right-8 top-1/2 -translate-y-1/2 whitespace-nowrap rounded-full border border-border/60 bg-background/85 px-3 py-1.5 text-xs font-medium tabular-nums text-foreground shadow-sm backdrop-blur-md transition-all duration-200 ease-out',
            indicator ? 'translate-x-0 opacity-100' : 'translate-x-1 opacity-0',
          )}
        >
          {indicator}
        </div>
        <div
          className="group/timeline pointer-events-auto absolute right-1.5 w-5"
          style={{ top: 12, height: trackHeight }}
        >
          {ticks.map((tick) => (
            <button
              key={tick.key}
              type="button"
              aria-label={tick.label}
              onClick={() => jump(tick)}
              onPointerEnter={() => revealLabel(tick.label)}
              style={{ top: tick.y }}
              className="absolute right-0 flex h-3 w-5 -translate-y-1/2 cursor-pointer items-center justify-end outline-none focus-visible:ring-2 focus-visible:ring-primary/50"
            >
              <span
                className={cn(
                  'block rounded-full transition-all duration-200',
                  indicator === tick.label
                    ? 'h-[3px] w-3.5 bg-primary'
                    : 'h-[2px] w-2 bg-foreground/20 group-hover/timeline:bg-foreground/45',
                )}
              />
            </button>
          ))}
        </div>
      </div>
    </div>
  )
}
