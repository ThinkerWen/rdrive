import { t } from '@/i18n'
import type { RefObject } from 'react'
import {
  Archive,
  CheckSquare,
  DownloadSimple,
  Eye,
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
import { ScrollTimeline } from '@/components/gallery/ScrollTimeline'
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
import { hasThumbnail, imageSource, thumbnailSrcSet } from '@/lib/gallery/media'
import { cn } from '@/lib/utils'
import type { MediaAsset } from '@/types'
import { formatBytes, formatDate } from '@/utils'

import { useMasonry } from '@/lib/use-masonry'

interface MediaGridProps {
  kind: MediaKind
  showAside: boolean
  activeCollection: string | null
  selected: Set<string>
  media: MediaAsset[]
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
  kind,
  showAside,
  activeCollection,
  selected,
  media,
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
  const virtual = useMasonry(media)
  return (
    <>
      <ScrollTimeline
        anchor={virtual.rows}
        tiles={virtual.tiles}
        contentHeight={virtual.height}
      />
      <div
        ref={virtual.rows}
        style={{ height: virtual.height }}
        className="relative"
      >
        {virtual.visible.map(({ asset, ...position }) => {
        const isSelected = selected.has(asset.id)
        return (
          <ContextMenu key={asset.id}>
            <ContextMenuTrigger asChild>
              <article
                data-asset-id={asset.id}
                style={position}
                className={cn('group absolute overflow-hidden bg-muted', isSelected && 'ring-2 ring-primary')}
              >
                <div className="relative size-full">
                  {kind === 'video' ? (
                    <>
                      {hasThumbnail(asset) ? (
                        <img
                          src={imageSource(asset, 'thumb')}
                          srcSet={thumbnailSrcSet(asset)}
                          alt={asset.name}
                          loading="lazy"
                          decoding="async"
                          draggable={false}
                          className="size-full cursor-pointer object-contain transition-transform duration-500 ease-out group-hover:scale-[1.04]"
                          onLoad={({ currentTarget }) => virtual.measure(asset.id, currentTarget.naturalWidth, currentTarget.naturalHeight)}
                          onClick={() => onPreview(asset)}
                        />
                      ) : (
                        <video
                          src={`/api/v1/nodes/${asset.primary_file_id}/content`}
                          className="size-full cursor-pointer object-contain transition-transform duration-500 ease-out group-hover:scale-[1.04]"
                          playsInline
                          onLoadedMetadata={({ currentTarget }) => virtual.measure(asset.id, currentTarget.videoWidth, currentTarget.videoHeight)}
                          preload="metadata"
                          muted
                          onClick={() => onPreview(asset)}
                        />
                      )}
                      <span className="pointer-events-none absolute bottom-2 left-2">
                        <span className="grid size-7 place-items-center rounded-full bg-background/85 text-foreground shadow-sm backdrop-blur-sm">
                          <Play weight="fill" size={13} />
                        </span>
                      </span>
                    </>
                  ) : (
                    <PhotoCardMedia
                      asset={asset}
                      onSize={(width, height) => virtual.measure(asset.id, width, height)}
                      onOpen={() => onPreview(asset)}
                    />
                  )}
                  {showAside && (
                    <div className={cn('absolute left-2 top-2 transition-opacity', !isSelected && 'opacity-0 [@media(hover:none)]:opacity-100 group-hover:opacity-100 group-focus-within:opacity-100')}>
                      <Checkbox
                        checked={isSelected}
                        onCheckedChange={(checked) => onToggleSelected(asset.id, checked === true)}
                        aria-label={isSelected ? t('gallery.clearSelected', [asset.name]) : t('gallery.select', [asset.name])}
                        className="rounded-full border-border bg-background/85 shadow-sm data-checked:border-primary"
                      />
                    </div>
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
                <div className="pointer-events-none absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/75 to-transparent px-3 pb-2 pt-6 text-white opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100">
                  <div className="min-w-0 pl-7 pr-6">
                    <p className="truncate text-xs font-medium" title={asset.name}>
                      {asset.name}
                    </p>
                    <p className="mt-0.5 truncate text-[11px] text-white/80">
                      {formatBytes(asset.size_bytes)} ·{' '}
                      {formatDate(asset.capture_time ?? asset.created_at).split(' ')[0]}
                    </p>
                  </div>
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
