import { t } from '@/i18n'
import type { ReactNode, RefObject } from 'react'
import {
  DownloadSimple,
  Info,
  MusicNotes,
  Pause,
  Play,
  Trash,
} from '@phosphor-icons/react'
import { EmptyState } from '@/components/EmptyState'
import { IconAction } from '@/components/IconAction'
import { Button } from '@/components/ui/button'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuGroup,
  ContextMenuItem,
  ContextMenuLabel,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from '@/components/ui/context-menu'
import { formatTime } from '@/lib/gallery/media'
import { cn } from '@/lib/utils'
import type { MediaAsset } from '@/types'
import { formatBytes, formatDate } from '@/utils'

interface MusicLibraryProps {
  media: MediaAsset[]
  emptyTitle: string
  emptyDescription: string
  emptyAction: ReactNode
  playing: MediaAsset | null
  isPlaying: boolean
  currentTime: number
  duration: number
  audioRef: RefObject<HTMLAudioElement | null>
  onPlay: (asset: MediaAsset) => void
  onTogglePlay: () => void
  onSeek: (seconds: number) => void
  onLoadedMetadata: (duration: number) => void
  onTimeUpdate: (seconds: number) => void
  onEnded: () => void
  onPreview: (asset: MediaAsset) => void
  onOpenTrash: (asset: MediaAsset) => void
}

export function MusicLibrary({
  media,
  emptyTitle,
  emptyDescription,
  emptyAction,
  playing,
  isPlaying,
  currentTime,
  duration,
  audioRef,
  onPlay,
  onTogglePlay,
  onSeek,
  onLoadedMetadata,
  onTimeUpdate,
  onEnded,
  onPreview,
  onOpenTrash,
}: MusicLibraryProps) {
  return (
    <>
      <div className="flex h-11 shrink-0 items-center justify-between border-b border-border px-4">
        <h2 className="truncate text-sm font-medium">{t('gallery.allMusic')}</h2>
        <span className="shrink-0 text-xs text-muted-foreground">{t('gallery.tracks', [media.length])}</span>
      </div>
      <div className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto">
        {media.length === 0 ? (
          <EmptyState
            icon={MusicNotes}
            title={emptyTitle}
            description={emptyDescription}
            action={emptyAction}
          />
        ) : (
          <div className="flex flex-col gap-1.5 p-3 sm:p-4">
            {media.map((asset) => {
              const activeTrack = playing?.id === asset.id
              const playingNow = activeTrack && isPlaying
              const trackTitle = asset.metadata?.title ?? asset.name
              const trackArtist = asset.metadata?.artist
              return (
                <ContextMenu key={asset.id}>
                  <ContextMenuTrigger asChild>
                    <article
                      className={cn(
                        'group flex items-center gap-3 rounded-xl border p-2.5 transition-colors',
                        activeTrack
                          ? 'border-primary/30 bg-accent/50'
                          : 'border-border bg-card hover:bg-muted/40',
                      )}
                    >
                      <button
                        type="button"
                        className={cn(
                          'grid size-10 shrink-0 place-items-center rounded-xl transition-colors',
                          activeTrack
                            ? 'bg-primary text-primary-foreground'
                            : 'bg-accent text-accent-foreground hover:bg-primary hover:text-primary-foreground',
                        )}
                        aria-label={playingNow ? t('gallery.pause', [asset.name]) : t('gallery.play', [asset.name])}
                        onClick={() => onPlay(asset)}
                      >
                        {playingNow ? (
                          <Pause weight="fill" size={17} />
                        ) : (
                          <Play weight="fill" size={17} />
                        )}
                      </button>
                      <div className="min-w-0 flex-1">
                        <p className="truncate text-sm font-medium" title={trackTitle}>
                          {trackTitle}
                        </p>
                        <p className="mt-0.5 truncate text-[11px] text-muted-foreground">
                          {trackArtist ? `${trackArtist} · ` : ''}
                          {formatBytes(asset.size_bytes)}
                        </p>
                      </div>
                      <span className="hidden shrink-0 text-xs text-muted-foreground sm:block">
                        {formatDate(asset.capture_time ?? asset.created_at).split(' ')[0]}
                      </span>
                      <IconAction
                        label={playingNow ? t('gallery.pause2') : t('gallery.play2')}
                        onClick={() => onPlay(asset)}
                      >
                        {playingNow ? <Pause /> : <Play />}
                      </IconAction>
                      <IconAction
                        label={t('gallery.viewDetails')}
                        onClick={() => onPreview(asset)}
                      >
                        <Info />
                      </IconAction>
                    </article>
                  </ContextMenuTrigger>
                  <ContextMenuContent className="w-44">
                    <ContextMenuLabel className="max-w-56 truncate">{asset.name}</ContextMenuLabel>
                    <ContextMenuSeparator />
                    <ContextMenuGroup>
                      <ContextMenuItem onSelect={() => onPlay(asset)}>
                        {playingNow ? (
                          <Pause data-icon="inline-start" />
                        ) : (
                          <Play data-icon="inline-start" />
                        )}
                        {playingNow ? t('gallery.pause2') : t('gallery.play2')}
                      </ContextMenuItem>
                      <ContextMenuItem onSelect={() => onPreview(asset)}>
                        <Info data-icon="inline-start" />
                        {[' ', t('gallery.viewDetails'), ' ']}</ContextMenuItem>
                      <ContextMenuItem asChild>
                        <a href={`/api/v1/nodes/${asset.primary_file_id}/content`}>
                          <DownloadSimple data-icon="inline-start" />
                          {[' ', t('gallery.download'), ' ']}</a>
                      </ContextMenuItem>
                    </ContextMenuGroup>
                    <ContextMenuSeparator />
                    <ContextMenuItem
                      variant="destructive"
                      onSelect={() => void onOpenTrash(asset)}
                    >
                      <Trash data-icon="inline-start" />
                      {[' ', t('gallery.moveToTrash'), ' ']}</ContextMenuItem>
                  </ContextMenuContent>
                </ContextMenu>
              )
            })}
          </div>
        )}
      </div>
      {playing && (
        <div className="flex shrink-0 items-center gap-3 border-t border-border bg-muted/30 px-3 py-2.5 sm:px-4">
          <audio
            key={playing.id}
            ref={audioRef}
            src={`/api/v1/nodes/${playing.primary_file_id}/content`}
            onLoadedMetadata={(event) => onLoadedMetadata(event.currentTarget.duration || 0)}
            onTimeUpdate={(event) => onTimeUpdate(event.currentTarget.currentTime)}
            onEnded={onEnded}
          />
          <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-primary text-primary-foreground">
            <MusicNotes weight="fill" size={18} />
          </span>
          <div className="hidden min-w-0 shrink-0 sm:block sm:w-40">
            <p className="truncate text-xs font-medium" title={playing.name}>{playing.name}</p>
            <p className="text-[11px] tabular-nums text-muted-foreground">
              {formatTime(currentTime)} / {formatTime(duration)}
            </p>
          </div>
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={isPlaying ? t('gallery.pause2') : t('gallery.play2')}
            onClick={() => onTogglePlay()}
          >
            {isPlaying ? <Pause weight="fill" /> : <Play weight="fill" />}
          </Button>
          <input
            type="range"
            min={0}
            max={duration || 0}
            step={0.1}
            value={Math.min(currentTime, duration || 0)}
            aria-label={t('gallery.playbackProgress')}
            className="h-1 min-w-0 flex-1 accent-primary"
            onChange={(event) => {
                    const next = Number(event.target.value)
                    if (audioRef.current) audioRef.current.currentTime = next
                    onSeek(next)
                  }}
          />
          <span className="shrink-0 text-[11px] tabular-nums text-muted-foreground sm:hidden">
            {formatTime(currentTime)}
          </span>
        </div>
      )}
    </>
  )
}
