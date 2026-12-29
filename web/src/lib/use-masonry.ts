import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { MediaAsset } from '@/types'

const gap = 3

export function useMasonry(media: MediaAsset[]) {
  const rows = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(0)
  const [range, setRange] = useState({ top: 0, bottom: 1000 })
  const [ratios, setRatios] = useState(new Map<string, number>())

  function measure(id: string, w: number, h: number) {
    if (!w || !h || ratios.get(id) === h / w) return
    setRatios(previous => new Map(previous).set(id, h / w))
  }

  useLayoutEffect(() => {
    const grid = rows.current
    const panel = grid?.parentElement
    if (!panel || !grid) return
    function update() {
      if (!panel || !grid) return
      setWidth(grid.clientWidth)
      const top = Math.floor(panel.scrollTop / 320) * 320
      const bottom = top + panel.clientHeight + 960
      setRange(old => old.top === top && old.bottom === bottom ? old : { top, bottom })
    }
    update()
    const observer = new ResizeObserver(update)
    observer.observe(panel)
    observer.observe(grid)
    panel.addEventListener('scroll', update, { passive: true })
    return () => {
      observer.disconnect()
      panel.removeEventListener('scroll', update)
    }
  }, [])

  const layout = useMemo(() => {
    const target = Math.min(196, Math.max(120, width / 4))
    const tiles = []
    let top = 0
    let start = 0
    while (start < media.length) {
      const aspects: number[] = []
      let sum = 0
      let height = target
      for (let index = start; index < media.length; index++) {
        const asset = media[index]
        const ratio = ratios.get(asset.id) ?? (asset.width && asset.height
          ? asset.height / asset.width : asset.asset_kind === 'video' ? 9 / 16 : 1)
        const aspect = Math.max(0.25, Math.min(5, 1 / ratio))
        const next = (width - gap * aspects.length) / (sum + aspect)
        if (sum && height <= target * 1.35 && height - target < target - next) break
        aspects.push(aspect)
        sum += aspect
        height = next
        if (height <= target) break
      }
      if (start + aspects.length === media.length) height = Math.min(height, target)
      let left = 0
      for (const aspect of aspects) {
        const size = aspect * height
        tiles.push({ asset: media[start++], top, height, left, width: size })
        left += size + gap
      }
      top += height + gap
    }
    return { tiles, height: Math.max(0, top - gap) }
  }, [media, width, ratios])

  const visible = useMemo(() => {
    if (!width) return []
    let low = 0
    let high = layout.tiles.length
    const start = range.top - 640 - 196 * 1.35
    while (low < high) {
      const mid = (low + high) >>> 1
      if (layout.tiles[mid].top < start) low = mid + 1
      else high = mid
    }
    const result = []
    for (let index = low; index < layout.tiles.length; index++) {
      const tile = layout.tiles[index]
      if (tile.top > range.bottom) break
      if (tile.top + tile.height >= range.top - 640) result.push(tile)
    }
    return result
  }, [layout, range, width])

  return { rows, visible, height: layout.height, measure }
}
