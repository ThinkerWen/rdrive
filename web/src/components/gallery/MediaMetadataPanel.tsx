import {
  Broadcast,
  CaretDown,
  CheckSquare,
  DownloadSimple,
  Eye,
  FilmStrip,
  FolderOpen,
  FolderPlus,
  Images,
  Info,
  MusicNotes,
  Pause,
  Play,
  Plus,
  SpeakerSimpleHigh,
  SpeakerSimpleX,
  Square,
  Trash,
  UploadSimple,
  WarningCircle,
  X,
} from '@phosphor-icons/react'
import type { Icon } from '@phosphor-icons/react'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type {
  KeyboardEvent as ReactKeyboardEvent,
  PointerEvent as ReactPointerEvent,
  ReactNode,
} from 'react'
import { api } from '@/api'
import { EmptyState } from '@/components/EmptyState'
import { IconAction } from '@/components/IconAction'
import { Modal } from '@/components/Modal'
import { MediaTimeline, type TimelinePeriod } from '@/components/MediaTimeline'
import { useMediaGrid } from '@/lib/use-media-grid'
import { OsmMap } from '@/components/OsmMap'
import { PlyrMedia } from '@/components/PlyrMedia'
import { UploadStatus } from '@/components/UploadStatus'
import { Surface, ToolbarActions, ToolbarCard, ToolbarRow, ViewShell } from '@/components/Workspace'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuGroup,
  ContextMenuItem,
  ContextMenuLabel,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from '@/components/ui/context-menu'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field'
import { Input } from '@/components/ui/input'
import { Skeleton } from '@/components/ui/skeleton'
import { Spinner } from '@/components/ui/spinner'
import { Textarea } from '@/components/ui/textarea'
import { uploadDropHandlers } from '@/lib/upload-drop'
import { useFileUploader } from '@/lib/use-file-uploader'
import { useServerEvents } from '@/lib/server-events'
import { cn } from '@/lib/utils'
import { t } from '@/i18n'
import type {
  AssetReferences,
  Collection,
  MediaAsset,
  MediaMetadata,
  MediaMetadataView,
} from '@/types'
import { errorMessage, formatBytes, formatDate, uploadSuccessMessage } from '@/utils'

import { formatDecimal } from '@/lib/gallery/media'
import { mediaCaptureRows, mediaAttributionRows, mediaFileRows, mediaMusicRows, mediaTechnicalRows } from '@/lib/gallery/media-details'
import type { DetailRow } from '@/lib/gallery/media-details'

export function MediaMetadataPanel({ asset }: { asset: MediaAsset }) {
  const [view, setView] = useState<MediaMetadataView | null>(null)
  const [loading, setLoading] = useState(true)

  useEffect(() => {
    let active = true
    let timer: number | undefined
    setLoading(true)
    async function load() {
      try {
        const result = await api.get<MediaMetadataView>(
          `/nodes/${asset.primary_file_id}/metadata`,
        )
        if (!active) return
        setView(result)
        if (result.status === 'pending') {
          timer = window.setTimeout(() => void load(), 1200)
        }
      } catch {
        if (active) setView(null)
      } finally {
        if (active) setLoading(false)
      }
    }
    void load()
    return () => {
      active = false
      if (timer !== undefined) window.clearTimeout(timer)
    }
  }, [asset.primary_file_id, asset.metadata_status, asset.processing_status])

  const metadata = view?.metadata ?? undefined
  const status = view?.status ?? asset.metadata_status
  const fileRows = mediaFileRows(asset, metadata)
  const captureRows = metadata ? mediaCaptureRows(metadata) : []
  const musicRows = metadata ? mediaMusicRows(metadata) : []
  const technicalRows = metadata ? mediaTechnicalRows(metadata, asset.asset_kind) : []
  const attributionRows = metadata ? mediaAttributionRows(metadata) : []
  const latitude = metadata?.latitude
  const longitude = metadata?.longitude
  const gpsRows: DetailRow[] = []
  if (latitude !== undefined && longitude !== undefined) {
    gpsRows.push(
      { label: t('gallery.latitude'), value: latitude.toFixed(6) },
      { label: t('gallery.longitude'), value: longitude.toFixed(6) },
    )
    if (metadata?.altitude_m !== undefined) {
      gpsRows.push({
        label: t('gallery.altitude'),
        value: t('gallery.m', [formatDecimal(metadata.altitude_m, 2)]),
      })
    }
    if (metadata?.gps_iso6709) {
      gpsRows.push({ label: 'ISO 6709', value: metadata.gps_iso6709 })
    }
  }

  return (
    <aside className="flex min-h-0 min-w-0 flex-col overflow-hidden rounded-2xl border border-border bg-card">
      <div className="flex shrink-0 items-center justify-between gap-2 border-b border-border px-3.5 py-3">
        <div className="flex items-center gap-1.5 text-sm font-semibold">
          <Info size={16} className="text-muted-foreground" />
          {[' ', t('gallery.metadata'), ' ']}</div>
        {status !== 'unsupported' && (
          <span
            className={cn(
              'rounded-full px-2 py-0.5 text-[10px] font-medium',
              status === 'ready'
                ? 'bg-accent text-accent-foreground'
                : 'bg-muted text-muted-foreground',
            )}
          >
            {status === 'ready' ? t('gallery.ready') : status === 'failed' ? t('gallery.failed') : t('gallery.reading')}
          </span>
        )}
      </div>

      <div className="scrollbar-subtle min-h-0 flex-1 space-y-2 overflow-y-auto overscroll-contain p-3">
        <MetadataSection title={t('gallery.file')} rows={fileRows} defaultOpen />

        {loading && !view ? (
          <div className="flex items-center gap-2 rounded-xl bg-muted/50 px-3 py-2.5 text-xs text-muted-foreground">
            <Spinner className="size-3.5" />
            {[' ', t('gallery.loadingMetadata'), ' ']}</div>
        ) : status === 'pending' ? (
          <div className="flex items-center gap-2 rounded-xl bg-muted/50 px-3 py-2.5 text-xs text-muted-foreground">
            <Spinner className="size-3.5" />
            {[' ', t('gallery.readingMetadata'), ' ']}</div>
        ) : status === 'failed' ? (
          <div className="rounded-xl bg-muted/50 px-3 py-2.5 text-xs text-muted-foreground">
            {view?.error ?? t('gallery.couldNotReadMetadata')}
          </div>
        ) : status === 'unsupported' && !metadata ? (
          <div className="rounded-xl bg-muted/50 px-3 py-2.5 text-xs text-muted-foreground">
            {[' ', t('gallery.noReadableMetadataWasFoundForThisFile'), ' ']}</div>
        ) : null}

        <MetadataSection
          title={t('gallery.captureDetails')}
          rows={captureRows}
          defaultOpen={asset.asset_kind === 'photo'}
        />
        <MetadataSection
          title={t('gallery.musicInformation')}
          rows={musicRows}
          defaultOpen={asset.asset_kind === 'music'}
        />
        {latitude !== undefined && longitude !== undefined && metadata && (
          <MetadataSection
            title={t('gallery.location')}
            rows={gpsRows}
            defaultOpen
            footer={
              <div className="space-y-2">
                <div className="overflow-hidden rounded-xl border border-border/70 bg-muted/40 shadow-inner">
                  <div className="h-40 w-full">
                    <OsmMap latitude={latitude} longitude={longitude} label={asset.name} />
                  </div>
                </div>
                <a
                  href={`https://www.openstreetmap.org/?mlat=${latitude}&mlon=${longitude}#map=15/${latitude}/${longitude}`}
                  target="_blank"
                  rel="noreferrer"
                  className="inline-flex text-[11px] font-medium text-primary underline-offset-4 hover:underline"
                >
                  {[' ', t('gallery.viewLargerMapOnOpenstreetmap'), ' ']}</a>
              </div>
            }
          />
        )}
        <MetadataSection
          title={t('gallery.mediaParameters')}
          rows={technicalRows}
          defaultOpen={asset.asset_kind === 'video'}
        />
        <MetadataSection title={t('gallery.sourceCopyright')} rows={attributionRows} />

        {metadata && (
          <details className="group overflow-hidden rounded-xl border border-border/70 bg-muted/20 open:bg-card">
            <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-3 py-2.5 text-[11px] font-semibold tracking-wide text-muted-foreground transition-colors hover:text-foreground [&::-webkit-details-marker]:hidden">
              <span>{t('gallery.allMetadata')}</span>
              <span className="flex items-center gap-1.5 text-[10px] font-normal text-muted-foreground/60">
                JSON
                <CaretDown
                  size={12}
                  className="transition-transform duration-150 group-open:rotate-180"
                />
              </span>
            </summary>
            <pre className="scrollbar-subtle max-h-56 overflow-auto border-t border-border/50 p-3 text-[10px] leading-relaxed text-muted-foreground">
              {JSON.stringify(metadata, null, 2)}
            </pre>
          </details>
        )}

        {view?.extracted_at && (
          <p className="text-[10px] text-muted-foreground/80">
            {[' ', t('gallery.readAt'), ' ']}{formatDate(view.extracted_at)}
          </p>
        )}
      </div>
    </aside>
  )
}

function MetadataSection({
  title,
  rows,
  defaultOpen = false,
  footer,
}: {
  title: string
  rows: DetailRow[]
  defaultOpen?: boolean
  footer?: ReactNode
}) {
  const [open, setOpen] = useState(defaultOpen)
  if (rows.length === 0) return null

  return (
    <details
      open={open}
      onToggle={(event) => setOpen(event.currentTarget.open)}
      className="group overflow-hidden rounded-xl border border-border/70 bg-muted/20 open:bg-card"
    >
      <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-3 py-2.5 text-[11px] font-semibold tracking-wide text-muted-foreground transition-colors hover:text-foreground [&::-webkit-details-marker]:hidden">
        <span>{title}</span>
        <span className="flex items-center gap-1.5">
          <span className="text-[10px] font-normal tabular-nums text-muted-foreground/60">
            {rows.length}
          </span>
          <CaretDown
            size={12}
            className="transition-transform duration-150 group-open:rotate-180"
          />
        </span>
      </summary>
      <dl className="space-y-2 border-t border-border/50 px-3 py-2.5">
        {rows.map((row) => (
          <div
            key={row.label}
            className="grid grid-cols-[72px_minmax(0,1fr)] items-start gap-3 text-xs"
          >
            <dt className="shrink-0 text-muted-foreground">{row.label}</dt>
            <dd className="min-w-0 break-words font-medium text-foreground/90">{row.value}</dd>
          </div>
        ))}
      </dl>
      {footer && <div className="border-t border-border/50 px-3 py-2">{footer}</div>}
    </details>
  )
}
