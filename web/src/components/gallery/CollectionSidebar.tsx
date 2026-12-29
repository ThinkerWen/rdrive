import { t } from '@/i18n'
import { FolderOpen, Images } from '@phosphor-icons/react'
import { cn } from '@/lib/utils'
import type { Collection } from '@/types'

interface CollectionSidebarProps {
  collections: Collection[]
  activeCollection: string | null
  onSelect: (id: string | null) => void
}

export function CollectionSidebar({ collections, activeCollection, onSelect }: CollectionSidebarProps) {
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
          <button
            type="button"
            key={collection.id}
            className={cn(
              'flex h-10 shrink-0 items-center gap-2 rounded-lg px-2.5 text-left transition-colors md:h-auto md:w-full md:py-2',
              active
                ? 'bg-accent font-medium text-accent-foreground'
                : 'hover:bg-muted',
            )}
            onClick={() => onSelect(collection.id)}
          >
            <FolderOpen
              weight="fill"
              size={18}
              className="shrink-0 text-file-folder"
            />
            <span className="flex min-w-0 flex-col">
              <span className="truncate text-sm">{collection.name}</span>
              <span className="text-[11px] font-normal text-muted-foreground">
                {t('files.items', [collection.item_count])}</span>
            </span>
          </button>
        )
      })}
    </aside>
  )
}
