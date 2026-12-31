import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { MediaAsset } from '@/types'

const gap = 4
const targetColumnWidth = 240
const maxColumns = 8

function columnCount(width: number) {
  if (width < 240) return 1
  const fit = Math.round((width + gap) / (targetColumnWidth + gap))
  return Math.max(2, Math.min(maxColumns, fit))
}

function aspectRatio(asset: MediaAsset, measured: Map<string, number>) {
  const heightOverWidth = measured.get(asset.id) ?? (asset.width && asset.height
    ? asset.height / asset.width
    : asset.asset_kind === 'video' ? 9 / 16 : 1)
  return Math.min(10, Math.max(0.1, heightOverWidth))
}

export interface MasonryTile {
  asset: MediaAsset
  top: number
  left: number
  width: number
  height: number
}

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
    if (!width) return { tiles: [], height: 0, maxHeight: 0 }
    const columns = columnCount(width)
    const tileWidth = (width - gap * (columns - 1)) / columns
    const columnHeights = Array.from({ length: columns }, () => 0)
    const tiles = media.map(asset => {
      let column = 0
      for (let index = 1; index < columns; index++) {
        if (columnHeights[index] < columnHeights[column]) column = index
      }
      const height = Math.round(tileWidth * aspectRatio(asset, ratios))
      const tile = {
        asset,
        top: columnHeights[column],
        left: column * (tileWidth + gap),
        width: tileWidth,
        height,
      }
      columnHeights[column] += height + gap
      return tile
    })
    return {
      tiles,
      height: Math.max(0, Math.max(...columnHeights) - gap),
      maxHeight: tiles.reduce((highest, tile) => Math.max(highest, tile.height), 0),
    }
  }, [media, width, ratios])

  const visible = useMemo(() => {
    if (!width) return []
    let low = 0
    let high = layout.tiles.length
    const start = range.top - 640 - layout.maxHeight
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

  return { rows, tiles: layout.tiles, visible, height: layout.height, measure }
}
