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

import { derivativeUrl, hasLiveMotion, hasThumbnail, imageSource, isBrowserImage, isPendingMedia, thumbnailSrcSet } from '@/lib/gallery/media'

export function PhotoCardMedia({ asset, onOpen, onSize }: { onSize: (width: number, height: number) => void; asset: MediaAsset; onOpen: () => void }) {
  const videoRef = useRef<HTMLVideoElement>(null)
  const pressTimer = useRef<number | null>(null)
  const hoverTimer = useRef<number | null>(null)
  const suppressClick = useRef(false)
  const pressedMotion = useRef(false)
  const [motionVisible, setMotionVisible] = useState(false)
  const [imageFailed, setImageFailed] = useState(false)
  const live = hasLiveMotion(asset)
  const pending = isPendingMedia(asset)
  const hasDerivative = hasThumbnail(asset)
  const showImage = !imageFailed && (hasDerivative || isBrowserImage(asset))

  useEffect(() => {
    setImageFailed(false)
    const video = videoRef.current
    if (video) {
      video.pause()
      video.currentTime = 0
    }
    setMotionVisible(false)
  }, [asset.available_profiles, asset.processing_status])

  useEffect(() => () => {
    if (pressTimer.current !== null) window.clearTimeout(pressTimer.current)
    if (hoverTimer.current !== null) window.clearTimeout(hoverTimer.current)
  }, [])

  function clearPress() {
    if (pressTimer.current !== null) {
      window.clearTimeout(pressTimer.current)
      pressTimer.current = null
    }
  }

  function clearHover() {
    if (hoverTimer.current !== null) {
      window.clearTimeout(hoverTimer.current)
      hoverTimer.current = null
    }
  }

  function startMotion() {
    const video = videoRef.current
    if (!video) return
    clearHover()
    video.muted = true
    video.currentTime = 0
    setMotionVisible(true)
    void video.play().catch(() => setMotionVisible(false))
  }

  function stopMotion() {
    const video = videoRef.current
    if (!video) return
    video.pause()
    video.currentTime = 0
    setMotionVisible(false)
  }

  function handlePointerDown(event: ReactPointerEvent<HTMLDivElement>) {
    if (event.pointerType === 'mouse' || !live) return
    clearPress()
    pressTimer.current = window.setTimeout(() => {
      suppressClick.current = true
      pressedMotion.current = true
      startMotion()
    }, 260)
  }

  function handlePointerUp() {
    clearPress()
    if (pressedMotion.current || motionVisible) {
      pressedMotion.current = false
      stopMotion()
    }
  }

  function handlePointerCancel() {
    clearPress()
    pressedMotion.current = false
    suppressClick.current = false
    stopMotion()
  }

  function handleClick() {
    clearHover()
    if (suppressClick.current) {
      suppressClick.current = false
      return
    }
    onOpen()
  }

  function handleKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
    if (event.key === ' ' && live) {
      event.preventDefault()
      startMotion()
    }
    if (event.key === 'Enter') {
      event.preventDefault()
      onOpen()
    }
  }

  function handleKeyUp(event: ReactKeyboardEvent<HTMLDivElement>) {
    if (event.key === ' ' && live) stopMotion()
  }

  return (
    <div
      role="button"
      tabIndex={0}
      aria-label={live ? t('gallery.holdToPlayLivePhoto', [asset.name]) : t('gallery.view', [asset.name])}
      className="relative size-full cursor-pointer overflow-hidden outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-primary"
      onClick={handleClick}
      onPointerEnter={(event) => {
        if (event.pointerType !== 'mouse' || !live) return
        clearHover()
        hoverTimer.current = window.setTimeout(() => {
          hoverTimer.current = null
          startMotion()
        }, 1000)
      }}
      onPointerLeave={() => {
        clearHover()
        clearPress()
        stopMotion()
      }}
      onPointerDown={handlePointerDown}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerCancel}
      onKeyDown={handleKeyDown}
      onKeyUp={handleKeyUp}
    >
      <div className="pointer-events-none absolute inset-0 transition-transform duration-500 ease-out group-hover:scale-[1.04]">
        {showImage ? (
          <img
            onLoad={({ currentTarget }) => onSize(currentTarget.naturalWidth, currentTarget.naturalHeight)}
            src={imageSource(asset, 'thumb')}
            srcSet={thumbnailSrcSet(asset)}
            alt={asset.name}
            loading="lazy"
            decoding="async"
            draggable={false}
            className="size-full object-contain"
            onError={() => setImageFailed(true)}
          />
        ) : (
          <div className="grid size-full place-items-center bg-[radial-gradient(circle_at_30%_20%,var(--accent),transparent_65%)] text-muted-foreground">
            <div className="flex max-w-[80%] flex-col items-center gap-1.5 text-center">
              {pending ? <Spinner className="text-primary" /> : <WarningCircle size={24} />}
              <span className="text-[11px] leading-4">
                {pending
                  ? t('gallery.generatingPreview')
                  : asset.processing_status === 'unsupported'
                    ? t('gallery.previewIsNotSupportedForThisFormat')
                    : asset.processing_status === 'failed'
                      ? t('gallery.previewProcessingFailed')
                      : t('gallery.noPreview')}
              </span>
            </div>
          </div>
        )}
        {live && (
          <video
            ref={videoRef}
            src={derivativeUrl(asset, 'motion_preview')}
            poster={imageSource(asset, 'preview')}
            muted
            loop
            playsInline
            preload="none"
            className="pointer-events-none absolute inset-0 size-full object-contain"
            style={{
              opacity: motionVisible ? 1 : 0,
              transform: motionVisible ? 'scale(1)' : 'scale(1.02)',
              transition: motionVisible
                ? 'opacity 300ms cubic-bezier(0.23, 1, 0.32, 1) 50ms, transform 300ms cubic-bezier(0.23, 1, 0.32, 1) 50ms'
                : 'opacity 200ms cubic-bezier(0.25, 0.46, 0.45, 0.94), transform 200ms cubic-bezier(0.25, 0.46, 0.45, 0.94)',
            }}
          />
        )}
      </div>
      {pending && showImage && (
        <span className="pointer-events-none absolute right-2 top-2 inline-flex items-center gap-1 rounded-full bg-background/90 px-2 py-1 text-[10px] font-medium text-muted-foreground shadow-sm backdrop-blur">
          <Spinner className="size-3 text-primary" />
          {[' ', t('gallery.processing'), ' ']}</span>
      )}
      {live && (
        <span
          className={cn(
            'pointer-events-none absolute bottom-2 left-2 inline-flex items-center gap-1 rounded-full border px-2 py-1 text-[10px] font-semibold tracking-wide shadow-sm backdrop-blur-md transition-all duration-300 ease-in-out',
            motionVisible
              ? 'scale-[1.06] border-yellow-300/40 bg-black/60 text-yellow-300 shadow-[0_0_18px_-4px_rgba(253,224,71,0.55)]'
              : 'border-white/10 bg-black/65 text-white',
          )}
        >
          <Broadcast weight="fill" size={11} />
          LIVE
        </span>
      )}
      {!live && asset.processing_status === 'unsupported' && (
        <span className="pointer-events-none absolute bottom-2 left-2 rounded-full bg-background/90 px-2 py-1 text-[10px] font-medium text-muted-foreground shadow-sm">
          {[' ', t('gallery.originalFormat'), ' ']}</span>
      )}
    </div>
  )
}

