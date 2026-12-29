import { t } from '@/i18n'
import type { CSSProperties, RefObject } from 'react'
import {
  Archive,
  CheckSquare,
  DownloadSimple,
  Eye,
  FilmStrip,
  ImageSquare,
  PencilSimple,
  Play,
  Square,
  Star,
  Trash,
  X,
} from '@phosphor-icons/react'
import { IconAction } from '@/components/IconAction'
import { PhotoCardMedia } from '@/components/gallery/PhotoCardMedia'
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
import type { MediaKind } from '@/lib/gallery/config'
import { cn } from '@/lib/utils'
import type { MediaAsset } from '@/types'
import { formatBytes, formatDate } from '@/utils'

export interface MediaGridWindow {
  rows: RefObject<HTMLDivElement | null>
  style: CSSProperties
  start: number
  end: number
}

interface MediaGridProps {
  media: MediaAsset[]
  kind: MediaKind
  showAside: boolean
  activeCollection: string | null
  selected: Set<string>
  virtual: MediaGridWindow
  moreButton: RefObject<HTMLButtonElement | null>
  hasMore: boolean
  loadingMore: boolean
  onToggleSelected: (assetId: string, checked: boolean) => void
  onPreview: (asset: MediaAsset) => void
  onOpenTrash: (asset: MediaAsset) => void
  onRemoveItem: (assetId: string) => void
  onToggleFavorite: (asset: MediaAsset) => void
  onToggleArchive: (asset: MediaAsset) => void
  onEditCaptureTime: (asset: MediaAsset) => void
  onSetCover: (asset: MediaAsset) => void
  onLoadMore: () => void
}

export function MediaGrid({
  media,
  kind,
  showAside,
  activeCollection,
  selected,
  virtual,
  moreButton,
  hasMore,
  loadingMore,
  onToggleSelected,
  onPreview,
  onOpenTrash,
  onRemoveItem,
  onToggleFavorite,
  onToggleArchive,
  onEditCaptureTime,
  onSetCover,
  onLoadMore,
}: MediaGridProps) {
  return (
    <>
      <div
        ref={virtual.rows}
        style={virtual.style}
        className={cn(
          'grid gap-3',
          kind === 'video'
            ? 'grid-cols-1 sm:grid-cols-2 xl:grid-cols-3'
            : 'grid-cols-2 sm:grid-cols-3 xl:grid-cols-4 2xl:grid-cols-5',
        )}
      >
        {media.slice(virtual.start, virtual.end).map((asset) => {
        const isSelected = selected.has(asset.id)
        return (
          <ContextMenu key={asset.id}>
            <ContextMenuTrigger asChild>
              <article
                data-asset-id={asset.id}
                className={cn(
                  'group overflow-hidden rounded-xl border bg-card transition-all',
                  isSelected
                    ? 'border-primary ring-2 ring-primary/25'
                    : 'border-border hover:border-border hover:shadow-sm',
                )}
              >
                <div
                  className={cn(
                    'relative overflow-hidden bg-muted',
                    kind === 'video' ? 'aspect-video' : 'aspect-square',
                  )}
                >
                  {kind === 'video' ? (
                    <>
                      <video
                        src={`/api/v1/nodes/${asset.primary_file_id}/content`}
                        className="size-full cursor-pointer object-cover transition-transform duration-300 group-hover:scale-[1.02]"
                        preload="metadata"
                        muted
                        onClick={() => onPreview(asset)}
                      />
                      <span className="pointer-events-none absolute inset-0 grid place-items-center">
                        <span className="grid size-11 place-items-center rounded-full bg-background/85 text-foreground shadow-sm backdrop-blur-sm">
                          <Play weight="fill" size={18} />
                        </span>
                      </span>
                    </>
                  ) : (
                    <PhotoCardMedia
                      asset={asset}
                      onOpen={() => onPreview(asset)}
                    />
                  )}
                  {showAside && (
                    <div className="absolute left-2 top-2">
                      <Checkbox
                        checked={isSelected}
                        onCheckedChange={(checked) => onToggleSelected(asset.id, checked === true)}
                        aria-label={isSelected ? t('gallery.clearSelected', [asset.name]) : t('gallery.select', [asset.name])}
                        className="rounded-full border-border bg-background/85 shadow-sm data-checked:border-primary"
                      />
                    </div>
                  )}
                  {kind === 'video' && (
                    <span className="pointer-events-none absolute bottom-2 left-2 grid size-7 place-items-center rounded-full bg-background/85 text-foreground shadow-sm">
                      <FilmStrip weight="fill" size={14} />
                    </span>
                  )}
                  {showAside && activeCollection && (
                    <IconAction
                      label={t('gallery.removeFromCollection')}
                      className="absolute right-2 top-2 bg-background/85 shadow-sm backdrop-blur hover:bg-background"
                      onClick={() => void onRemoveItem(asset.id)}
                    >
                      <Trash />
                    </IconAction>
                  )}
                  {asset.favorite && (
                    <span className="pointer-events-none absolute bottom-2 right-2 grid size-6 place-items-center rounded-full bg-background/85 text-amber-500 shadow-sm backdrop-blur">
                      <Star weight="fill" size={12} />
                    </span>
                  )}
                </div>
                <div className="flex items-center gap-2 p-2.5">
                  <div className="min-w-0 flex-1">
                    <p className="truncate text-xs font-medium" title={asset.name}>
                      {asset.name}
                    </p>
                    <p className="mt-0.5 truncate text-[11px] text-muted-foreground">
                      {formatBytes(asset.size_bytes)} ·{' '}
                      {formatDate(asset.capture_time ?? asset.created_at).split(' ')[0]}
                    </p>
                  </div>
                  {kind === 'video' && (
                    <IconAction label={t('gallery.playVideo')} onClick={() => onPreview(asset)}>
                      <Play weight="fill" />
                    </IconAction>
                  )}
                </div>
              </article>
            </ContextMenuTrigger>
            <ContextMenuContent className="w-44">
              <ContextMenuLabel className="max-w-56 truncate">{asset.name}</ContextMenuLabel>
              <ContextMenuSeparator />
              <ContextMenuGroup>
                <ContextMenuItem onSelect={() => onPreview(asset)}>
                  {kind === 'video' ? (
                    <Play data-icon="inline-start" />
                  ) : (
                    <Eye data-icon="inline-start" />
                  )}
                  {kind === 'video' ? t('gallery.playVideo') : t('gallery.viewPhoto')}
                </ContextMenuItem>
                {showAside && (
                  <ContextMenuItem
                    onSelect={() => onToggleSelected(asset.id, !isSelected)}
                  >
                    {isSelected ? (
                      <Square data-icon="inline-start" />
                    ) : (
                      <CheckSquare data-icon="inline-start" />
                    )}
                    {isSelected ? t('gallery.clearSelection') : t('gallery.select2')}
                  </ContextMenuItem>
                )}
                <ContextMenuItem asChild>
                  <a href={`/api/v1/nodes/${asset.primary_file_id}/content`}>
                    <DownloadSimple data-icon="inline-start" />
                    {[' ', t('gallery.download'), ' ']}</a>
                </ContextMenuItem>
                <ContextMenuItem onSelect={() => onToggleFavorite(asset)}>
                  <Star data-icon="inline-start" weight={asset.favorite ? 'fill' : 'regular'} />
                  {asset.favorite ? t('gallery.unfavorite') : t('gallery.favorite')}
                </ContextMenuItem>
                <ContextMenuItem onSelect={() => onToggleArchive(asset)}>
                  <Archive data-icon="inline-start" />
                  {asset.archived ? t('gallery.unarchive') : t('gallery.archive')}
                </ContextMenuItem>
                <ContextMenuItem onSelect={() => onEditCaptureTime(asset)}>
                  <PencilSimple data-icon="inline-start" />
                  {t('gallery.editCaptureTime')}
                </ContextMenuItem>
                {showAside && activeCollection && (
                  <ContextMenuItem onSelect={() => onSetCover(asset)}>
                    <ImageSquare data-icon="inline-start" />
                    {t('gallery.setAsCover')}
                  </ContextMenuItem>
                )}
                {showAside && activeCollection && (
                  <ContextMenuItem onSelect={() => void onRemoveItem(asset.id)}>
                    <X data-icon="inline-start" />
                    {[' ', t('gallery.removeFromCollection'), ' ']}</ContextMenuItem>
                )}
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
      {!activeCollection && hasMore && (
        <div className="flex justify-center py-4">
          <Button
            variant="outline"
            size="sm"
            disabled={loadingMore}
            ref={moreButton}
            onClick={() => void onLoadMore()}
          >
            {loadingMore ? t('gallery.loading') : t('gallery.loadMore')}
          </Button>
        </div>
      )}
    </>
  )
}
