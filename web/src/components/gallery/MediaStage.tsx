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
import { PhotoPreview } from '@/components/gallery/PhotoPreview'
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

import { mediaContainerType, mediaStageFacts } from '@/lib/gallery/media-details'

export function MediaStage({ asset }: { asset: MediaAsset }) {
  const KindIcon =
    asset.asset_kind === 'video'
      ? FilmStrip
      : asset.asset_kind === 'music'
        ? MusicNotes
        : Images
  const facts = mediaStageFacts(asset)

  return (
    <div className="relative flex min-h-0 min-w-0 flex-col overflow-hidden rounded-2xl border border-white/60 bg-white/45 shadow-[0_18px_50px_-24px_rgba(15,23,42,0.35)] ring-1 ring-inset ring-white/50 backdrop-blur-2xl dark:border-white/10 dark:bg-slate-900/35 dark:ring-white/5">
      <div className="pointer-events-none absolute inset-0 overflow-hidden rounded-2xl">
        <div className="absolute -left-16 -top-20 size-56 rounded-full bg-primary/20 blur-3xl" />
        <div className="absolute -bottom-24 -right-10 size-64 rounded-full bg-cyan-300/25 blur-3xl dark:bg-cyan-500/10" />
        <div className="absolute inset-0 bg-gradient-to-br from-white/55 via-white/10 to-white/35 dark:from-white/5 dark:via-transparent dark:to-white/5" />
        <div className="absolute inset-0 bg-[linear-gradient(125deg,rgba(255,255,255,0.45),transparent_32%,rgba(255,255,255,0.16)_68%,transparent)] dark:bg-[linear-gradient(125deg,rgba(255,255,255,0.08),transparent_32%,rgba(255,255,255,0.03)_68%,transparent)]" />
      </div>
      <div className="relative z-10 flex shrink-0 items-center justify-between gap-3 px-3 py-2">
        <div className="flex min-w-0 items-center gap-2">
          <span className="grid size-6 shrink-0 place-items-center rounded-lg border border-white/60 bg-white/45 text-foreground/70 shadow-sm backdrop-blur dark:border-white/10 dark:bg-white/5">
            <KindIcon size={13} />
          </span>
          <span className="truncate text-[11px] font-medium tracking-wide text-foreground/70">
            {mediaContainerType(asset)}
          </span>
        </div>
        {facts.length > 0 && (
          <span className="shrink-0 truncate rounded-full border border-white/55 bg-white/35 px-2 py-0.5 text-[10px] tabular-nums text-muted-foreground backdrop-blur dark:border-white/10 dark:bg-white/5">
            {facts.join(' · ')}
          </span>
        )}
      </div>
      <div className="relative z-10 flex min-h-0 flex-1 items-center justify-center overflow-hidden p-1.5 pt-0">
        {asset.asset_kind === 'video' ? (
          <VideoPreview key={asset.id} asset={asset} />
        ) : asset.asset_kind === 'music' ? (
          <MusicPreview asset={asset} />
        ) : (
          <PhotoPreview asset={asset} />
        )}
      </div>
    </div>
  )
}

function VideoPreview({ asset }: { asset: MediaAsset }) {
  const stageRef = useRef<HTMLDivElement>(null)
  const knownWidth = asset.metadata?.width ?? asset.width
  const knownHeight = asset.metadata?.height ?? asset.height
  const [sourceSize, setSourceSize] = useState<{ width: number; height: number } | null>(
    knownWidth && knownHeight ? { width: knownWidth, height: knownHeight } : null,
  )
  const [frame, setFrame] = useState<{ width: number; height: number } | null>(null)

  useLayoutEffect(() => {
    const stage = stageRef.current
    if (!stage || !sourceSize) {
      setFrame(null)
      return
    }
    const update = () => {
      const availableWidth = stage.clientWidth
      const availableHeight = stage.clientHeight
      if (!availableWidth || !availableHeight) return
      const scale = Math.min(
        availableWidth / sourceSize.width,
        availableHeight / sourceSize.height,
      )
      const next = {
        width: Math.max(1, Math.round(sourceSize.width * scale)),
        height: Math.max(1, Math.round(sourceSize.height * scale)),
      }
      setFrame((current) =>
        current && current.width === next.width && current.height === next.height
          ? current
          : next,
      )
    }
    update()
    const observer = new ResizeObserver(update)
    observer.observe(stage)
    return () => observer.disconnect()
  }, [sourceSize, asset.id])

  return (
    <div
      ref={stageRef}
      className="flex size-full min-h-0 min-w-0 items-center justify-center"
    >
      <div
        className={cn('overflow-hidden rounded-xl shadow-2xl', !frame && 'size-full')}
        style={frame ?? undefined}
      >
        <PlyrMedia
          src={`/api/v1/nodes/${asset.primary_file_id}/content`}
          title={asset.name}
          autoPlay
          className="size-full"
          onLoadedMetadata={(width, height) => {
            setSourceSize((current) =>
              current && current.width === width && current.height === height
                ? current
                : { width, height },
            )
          }}
        />
      </div>
    </div>
  )
}

function MusicPreview({ asset }: { asset: MediaAsset }) {
  const title = asset.metadata?.title ?? asset.name
  const subtitle = [asset.metadata?.artist, asset.metadata?.album]
    .filter(Boolean)
    .join(' · ')

  return (
    <div className="flex size-full min-h-0 flex-col items-center justify-center gap-4 px-4 py-2 text-center">
      <div className="relative grid size-28 shrink-0 place-items-center overflow-hidden rounded-2xl border border-white/60 bg-gradient-to-br from-primary/85 via-sky-400/55 to-indigo-500/70 shadow-[0_24px_50px_-20px_rgba(6,102,235,0.65)] ring-1 ring-inset ring-white/40 sm:size-36 dark:border-white/15">
        <div className="absolute inset-0 bg-[radial-gradient(circle_at_25%_15%,rgba(255,255,255,0.55),transparent_45%)]" />
        <div className="absolute -bottom-10 -right-8 size-28 rounded-full bg-white/20 blur-2xl" />
        <MusicNotes weight="fill" size={48} className="relative text-white" />
      </div>
      <div className="min-w-0 max-w-md">
        <p className="truncate text-sm font-semibold text-foreground">{title}</p>
        <p className="mt-0.5 truncate text-xs text-muted-foreground">
          {subtitle || asset.mime_type}
        </p>
      </div>
      <PlyrMedia
        key={asset.id}
        kind="audio"
        src={`/api/v1/nodes/${asset.primary_file_id}/content`}
        title={title}
        className="w-full max-w-lg"
      />
    </div>
  )
}

