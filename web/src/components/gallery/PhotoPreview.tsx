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

import { derivativeUrl, hasLiveMotion, hasProfile, imageSource, isBrowserImage, isPendingMedia } from '@/lib/gallery/media'

export function PhotoPreview({ asset }: { asset: MediaAsset }) {
  const stageRef = useRef<HTMLDivElement>(null)
  const videoRef = useRef<HTMLVideoElement>(null)
  const hoverTimer = useRef<number | null>(null)
  const touchTimer = useRef<number | null>(null)
  const [playing, setPlaying] = useState(false)
  const [muted, setMuted] = useState(true)
  const [imageFailed, setImageFailed] = useState(false)
  const [frame, setFrame] = useState<{ width: number; height: number } | null>(null)
  const live = hasLiveMotion(asset)
  const hasDerivative = hasProfile(asset, 'preview_web') || hasProfile(asset, 'thumb_md')
  const canShowImage = !imageFailed && (hasDerivative || isBrowserImage(asset))
  const frameWidth = asset.metadata?.width ?? asset.width
  const frameHeight = asset.metadata?.height ?? asset.height

  useLayoutEffect(() => {
    const stage = stageRef.current
    if (!stage || !frameWidth || !frameHeight) {
      setFrame(null)
      return
    }
    const update = () => {
      const availableWidth = stage.clientWidth
      const availableHeight = stage.clientHeight
      if (!availableWidth || !availableHeight) return
      const scale = Math.min(availableWidth / frameWidth, availableHeight / frameHeight)
      const next = {
        width: Math.max(1, Math.round(frameWidth * scale)),
        height: Math.max(1, Math.round(frameHeight * scale)),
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
  }, [frameWidth, frameHeight, asset.id])

  useEffect(() => {
    setImageFailed(false)
    setPlaying(false)
    setMuted(true)
    const video = videoRef.current
    if (video) {
      video.pause()
      video.currentTime = 0
    }
  }, [asset.id, asset.available_profiles])

  useEffect(() => () => {
    if (hoverTimer.current !== null) window.clearTimeout(hoverTimer.current)
    if (touchTimer.current !== null) window.clearTimeout(touchTimer.current)
  }, [])

  function clearHoverTimer() {
    if (hoverTimer.current !== null) {
      window.clearTimeout(hoverTimer.current)
      hoverTimer.current = null
    }
  }

  function clearTouchTimer() {
    if (touchTimer.current !== null) {
      window.clearTimeout(touchTimer.current)
      touchTimer.current = null
    }
  }

  function play() {
    const video = videoRef.current
    if (!video) return
    clearHoverTimer()
    clearTouchTimer()
    video.muted = muted
    video.currentTime = 0
    setPlaying(true)
    void video.play().catch(() => {
      if (!video.muted) {
        video.muted = true
        setMuted(true)
        video.currentTime = 0
        void video.play().catch(() => setPlaying(false))
      } else {
        setPlaying(false)
      }
    })
  }

  function stop() {
    clearHoverTimer()
    clearTouchTimer()
    const video = videoRef.current
    if (video) {
      video.pause()
      video.currentTime = 0
    }
    setPlaying(false)
  }

  function scheduleHoverPlay() {
    if (!live || playing) return
    clearHoverTimer()
    hoverTimer.current = window.setTimeout(() => {
      hoverTimer.current = null
      play()
    }, 1000)
  }

  function handlePointerDown(event: ReactPointerEvent<HTMLDivElement>) {
    if (event.pointerType === 'mouse' || !live) return
    clearTouchTimer()
    touchTimer.current = window.setTimeout(() => {
      touchTimer.current = null
      play()
    }, 350)
  }

  function handlePointerUp(event: ReactPointerEvent<HTMLDivElement>) {
    if (event.pointerType === 'mouse') return
    clearTouchTimer()
    if (playing) stop()
  }

  return (
    <div
      ref={stageRef}
      className="relative flex size-full min-h-0 items-center justify-center overflow-hidden"
      onPointerEnter={(event) => {
        if (event.pointerType === 'mouse') scheduleHoverPlay()
      }}
      onPointerLeave={(event) => {
        if (event.pointerType === 'mouse' && live) stop()
      }}
      onPointerDown={handlePointerDown}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerUp}
    >
      {canShowImage ? (
        <div
          className={cn(
            'relative overflow-hidden rounded-lg shadow-2xl',
            !frame && 'max-h-full max-w-full',
          )}
          style={frame ?? undefined}
        >
          <img
            src={imageSource(asset, 'preview')}
            alt={asset.name}
            draggable={false}
            className={cn(
              'block object-contain',
              frame ? 'size-full' : 'max-h-full max-w-full',
            )}
            onError={() => setImageFailed(true)}
          />
          {live && (
            <>
              <video
                key={asset.id}
                ref={videoRef}
                src={derivativeUrl(asset, 'motion_preview')}
                poster={imageSource(asset, 'preview')}
                muted={muted}
                playsInline
                preload="auto"
                className="pointer-events-none absolute inset-0 size-full object-cover"
                style={{
                  opacity: playing ? 1 : 0,
                  transform: playing ? 'scale(1)' : 'scale(1.02)',
                  transition: playing
                    ? 'opacity 380ms cubic-bezier(0.23, 1, 0.32, 1) 80ms, transform 380ms cubic-bezier(0.23, 1, 0.32, 1) 80ms'
                    : 'opacity 220ms cubic-bezier(0.25, 0.46, 0.45, 0.94), transform 220ms cubic-bezier(0.25, 0.46, 0.45, 0.94)',
                }}
                onEnded={() => {
                  setPlaying(false)
                  if (videoRef.current) videoRef.current.currentTime = 0
                }}
              />
              <div className="absolute left-3 top-3 z-20 flex items-center gap-1.5">
                <span
                  className={cn(
                    'pointer-events-none inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1.5 text-[11px] font-semibold tracking-wide shadow-sm backdrop-blur-md transition-all duration-300 ease-in-out',
                    playing
                      ? 'scale-[1.06] border-yellow-300/40 bg-black/60 text-yellow-300 shadow-[0_0_22px_-5px_rgba(253,224,71,0.65)]'
                      : 'border-white/15 bg-black/50 text-white',
                  )}
                >
                  <Broadcast weight="fill" size={13} />
                  LIVE
                  {asset.motion_duration_ms && (
                    <span
                      className={cn(
                        'font-normal',
                        playing ? 'text-yellow-300/80' : 'text-white/75',
                      )}
                    >
                      {(asset.motion_duration_ms / 1000).toFixed(1)}s
                    </span>
                  )}
                </span>
                <button
                  type="button"
                  aria-label={muted ? t('gallery.unmuteLivePhoto') : t('gallery.muteLivePhoto')}
                  className="grid size-8 place-items-center rounded-full border border-white/15 bg-black/45 text-white shadow-sm backdrop-blur-md transition-colors hover:bg-black/60"
                  onClick={(event) => {
                    event.stopPropagation()
                    setMuted((value) => !value)
                  }}
                  onPointerDown={(event) => event.stopPropagation()}
                  onPointerUp={(event) => event.stopPropagation()}
                >
                  {muted ? <SpeakerSimpleX size={14} /> : <SpeakerSimpleHigh size={14} />}
                </button>
              </div>
            </>
          )}
        </div>
      ) : (
        <div className="flex h-full min-h-52 flex-col items-center justify-center gap-2 text-sm text-muted-foreground">
          {isPendingMedia(asset) ? <Spinner className="text-primary" /> : <WarningCircle size={28} />}
          <span>
            {isPendingMedia(asset)
              ? t('gallery.generatingPlayablePreview')
              : asset.processing_status === 'unsupported'
                ? t('gallery.browserPreviewIsNotAvailableForThisFormat')
                : t('gallery.previewUnavailable')}
          </span>
          {asset.processing_error && (
            <span className="max-w-md px-6 text-center text-xs text-muted-foreground/80">
              {asset.processing_error}
            </span>
          )}
        </div>
      )}
    </div>
  )
}

