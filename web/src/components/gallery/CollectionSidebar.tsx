import { t } from '@/i18n'
import {
  DotsThree,
  FolderOpen,
  Images,
  PencilSimple,
  ShareNetwork,
  Trash,
} from '@phosphor-icons/react'
import { useState } from 'react'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { cn } from '@/lib/utils'
import type { Collection } from '@/types'

interface CollectionSidebarProps {
  collections: Collection[]
  activeCollection: string | null
  onSelect: (id: string | null) => void
  onEdit: (collection: Collection) => void
  onShare: (collection: Collection) => void
  onDelete: (collection: Collection) => void
}

function CollectionCover({ collection }: { collection: Collection }) {
  const [profile, setProfile] = useState<'thumb_sm' | 'thumb_md' | null>('thumb_sm')
  if (collection.cover_node_id && profile) {
    return (
      <img
        key={profile}
        src={`/api/v1/nodes/${collection.cover_node_id}/derivatives/${profile}`}
        alt=""
        loading="lazy"
        className="size-8 shrink-0 rounded-lg object-cover"
        onError={() => setProfile(profile === 'thumb_sm' ? 'thumb_md' : null)}
      />
    )
  }
  return (
    <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-muted text-file-folder">
      <FolderOpen weight="fill" size={16} />
    </span>
  )
}

export function CollectionSidebar({
  collections,
  activeCollection,
  onSelect,
  onEdit,
  onShare,
  onDelete,
}: CollectionSidebarProps) {
  return (
    <aside className="scrollbar-subtle flex shrink-0 gap-1 overflow-x-auto border-b border-border p-2 md:max-h-none md:flex-col md:overflow-y-auto md:border-b-0 md:border-r md:p-3">
      <div className="hidden px-2 pb-1.5 text-[11px] font-medium text-muted-foreground md:block">
        {[' ', t('gallery.myCollections'), ' ']}</div>
      <button
        type="button"
        className={cn(
          'flex h-10 shrink-0 items-center gap-2 rounded-lg px-2.5 text-left text-sm transition-colors md:w-full',
          activeCollection === null
            ? 'bg-accent font-medium text-accent-foreground'
            : 'hover:bg-muted',
        )}
        onClick={() => onSelect(null)}
      >
        <Images
          weight={activeCollection === null ? 'fill' : 'regular'}
          size={18}
          className="shrink-0"
        />
        <span>{t('gallery.allPhotos')}</span>
      </button>
      {collections.map((collection) => {
        const active = activeCollection === collection.id
        return (
          <div
            key={collection.id}
            className={cn(
              'group flex h-10 shrink-0 items-center gap-1 rounded-lg transition-colors md:h-auto md:w-full',
              active
                ? 'bg-accent font-medium text-accent-foreground'
                : 'hover:bg-muted',
            )}
          >
            <button
              type="button"
              className="flex min-w-0 flex-1 items-center gap-2 py-2 pl-2.5 text-left"
              onClick={() => onSelect(collection.id)}
            >
              <CollectionCover
                key={collection.cover_node_id ?? 'empty'}
                collection={collection}
              />
              <span className="flex min-w-0 flex-col">
                <span className="truncate text-sm">{collection.name}</span>
                <span className="text-[11px] font-normal text-muted-foreground">
                  {t('files.items', [collection.item_count])}</span>
              </span>
            </button>
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <button
                  type="button"
                  aria-label={t('gallery.editCollection')}
                  className="mr-1 grid size-7 shrink-0 place-items-center rounded-md text-muted-foreground opacity-0 transition-opacity hover:bg-background/70 hover:text-foreground focus-visible:opacity-100 group-hover:opacity-100 data-[state=open]:opacity-100"
                >
                  <DotsThree weight="bold" size={16} />
                </button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end" className="w-40">
                <DropdownMenuItem onSelect={() => onEdit(collection)}>
                  <PencilSimple data-icon="inline-start" />
                  {t('gallery.editCollection')}
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => onShare(collection)}>
                  <ShareNetwork data-icon="inline-start" />
                  {t('gallery.shareCollection')}
                </DropdownMenuItem>
                <DropdownMenuItem variant="destructive" onSelect={() => onDelete(collection)}>
                  <Trash data-icon="inline-start" />
                  {t('gallery.deleteCollection')}
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        )
      })}
    </aside>
  )
}
