import { t } from '@/i18n'
import { api, request } from '@/api'
import { EmptyState } from '@/components/EmptyState'
import { NodeFileIcon } from '@/components/FileIcon'
import { Surface, ToolbarRow, ViewShell } from '@/components/Workspace'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Spinner } from '@/components/ui/spinner'
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group'
import { useServerEvents } from '@/lib/server-events'
import {
  ClockCounterClockwise,
  MagnifyingGlass,
  Star,
} from '@phosphor-icons/react'
import { useEffect, useState } from 'react'
import type { LocatedNode } from '@/types'
import { errorMessage, formatBytes } from '@/utils'

interface NodeLibraryViewProps {
  mode: 'recent' | 'favorites' | 'search'
  onNavigateFolder: (id: string | null) => void
  notify: (message: string, tone?: 'success' | 'error') => void
}

export function NodeLibraryView({ mode, onNavigateFolder, notify }: NodeLibraryViewProps) {
  const [items, setItems] = useState<LocatedNode[]>([])
  const [loading, setLoading] = useState(true)
  const [loadingMore, setLoadingMore] = useState(false)
  const [nextCursor, setNextCursor] = useState<string | null>(null)
  const [reload, setReload] = useState(0)
  const [recentView, setRecentView] = useState<'accessed' | 'uploaded'>('accessed')
  const [query, setQuery] = useState('')
  const [debouncedQuery, setDebouncedQuery] = useState('')

  useServerEvents(['node'], () => setReload((value) => value + 1), 180)

  useEffect(() => {
    const timer = window.setTimeout(() => setDebouncedQuery(query.trim()), 180)
    return () => window.clearTimeout(timer)
  }, [query])

  function libraryUrl(cursor?: string) {
    const params = new URLSearchParams({ limit: '50' })
    if (cursor) params.set('cursor', cursor)
    if (mode === 'recent') params.set('view', recentView)
    if (mode === 'search') params.set('q', debouncedQuery)
    const path = mode === 'favorites'
      ? '/nodes/favorites'
      : mode === 'recent'
        ? '/nodes/recent'
        : '/nodes/search'
    return `${path}?${params.toString()}`
  }

  useEffect(() => {
    let cancelled = false
    async function load() {
      if (mode === 'search' && !debouncedQuery) {
        setItems([])
        setNextCursor(null)
        setLoading(false)
        return
      }
      setLoading(true)
      try {
        const result = await api.get<{ items: LocatedNode[]; next_cursor: string | null }>(
          libraryUrl(),
        )
        if (!cancelled) {
          setItems(result.items)
          setNextCursor(result.next_cursor)
        }
      } catch (cause) {
        if (!cancelled) notify(errorMessage(cause), 'error')
      } finally {
        if (!cancelled) setLoading(false)
      }
    }
    void load()
    return () => { cancelled = true }
  }, [debouncedQuery, mode, notify, recentView, reload])

  async function loadMore() {
    if (!nextCursor || loadingMore) return
    setLoadingMore(true)
    try {
      const result = await api.get<{ items: LocatedNode[]; next_cursor: string | null }>(
        libraryUrl(nextCursor),
      )
      setItems((current) => [...current, ...result.items])
      setNextCursor(result.next_cursor)
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setLoadingMore(false)
    }
  }

  function openNode(node: LocatedNode) {
    if (node.kind === 'folder') {
      onNavigateFolder(node.id)
    } else {
      window.location.href = `/api/v1/nodes/${encodeURIComponent(node.id)}/content`
    }
  }

  async function toggleFavorite(node: LocatedNode) {
    try {
      await request(`/nodes/${encodeURIComponent(node.id)}/favorite`, {
        method: node.favorited ? 'DELETE' : 'PUT',
      })
      if (mode === 'favorites') {
        setItems((current) => current.filter((item) => item.id !== node.id))
      } else {
        setItems((current) => current.map((item) => (
          item.id === node.id ? { ...item, favorited: !item.favorited } : item
        )))
      }
      notify(t(node.favorited ? 'files.removedFromFavorites' : 'files.addedToFavorites'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  return (
    <ViewShell>
      <ToolbarRow>
        {mode === 'recent' && (
          <ToggleGroup
            type="single"
            value={recentView}
            onValueChange={(value) => {
              if (value === 'accessed' || value === 'uploaded') setRecentView(value)
            }}
            variant="outline"
            size="sm"
            spacing={0}
          >
            <ToggleGroupItem value="accessed">{t('files.recentlyAccessed')}</ToggleGroupItem>
            <ToggleGroupItem value="uploaded">{t('files.recentlyUploaded')}</ToggleGroupItem>
          </ToggleGroup>
        )}
        {mode === 'search' && (
          <div className="relative w-full max-w-lg">
            <MagnifyingGlass className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder={t('files.searchMySpace')}
              aria-label={t('files.searchMySpace')}
              className="h-9 bg-card pl-9"
              autoFocus
            />
          </div>
        )}
      </ToolbarRow>

      <Surface>
        {loading ? (
          <div className="grid flex-1 place-items-center">
            <Spinner className="text-primary" />
          </div>
        ) : items.length === 0 ? (
          <EmptyState
            icon={mode === 'favorites' ? Star : mode === 'search' ? MagnifyingGlass : ClockCounterClockwise}
            title={t(mode === 'favorites'
              ? 'files.noFavoritesYet'
              : mode === 'search'
                ? 'files.noMatchingResults'
                : 'files.noRecentItems')}
            description={t(mode === 'search' && !debouncedQuery
              ? 'files.enterAKeywordToSearchAllFilesAndFolders'
              : 'files.itemsYouUseAppearHere')}
          />
        ) : (
          <div className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto">
            {items.map((node) => (
              <div
                key={node.id}
                className="group flex min-h-14 items-center gap-3 border-b border-border/60 px-4 py-2 transition-colors hover:bg-muted/35"
              >
                <div className="flex min-w-0 flex-1 items-center gap-3">
                  <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-muted/65 transition-colors group-hover:bg-card">
                    <NodeFileIcon node={node} size={21} />
                  </span>
                  <span className="flex min-w-0 flex-1 flex-col items-start">
                    <button
                      type="button"
                      className="block max-w-full truncate text-left text-sm font-medium hover:text-primary"
                      onClick={() => openNode(node)}
                    >
                      {node.name}
                    </button>
                    <button
                      type="button"
                      className="block max-w-full truncate text-xs text-muted-foreground hover:text-primary"
                      onClick={(event) => {
                        event.stopPropagation()
                        onNavigateFolder(node.parent_id)
                      }}
                    >
                      {node.path}
                    </button>
                  </span>
                  {node.kind === 'file' && (
                    <span className="hidden text-xs tabular-nums text-muted-foreground sm:block">
                      {formatBytes(node.size_bytes)}
                    </span>
                  )}
                </div>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  aria-label={t(node.favorited ? 'files.removeFromFavorites' : 'files.addToFavorites')}
                  onClick={() => void toggleFavorite(node)}
                >
                  <Star weight={node.favorited ? 'fill' : 'regular'} />
                </Button>
              </div>
            ))}
            {nextCursor && (
              <div className="flex justify-center px-4 py-4">
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={loadingMore}
                  onClick={() => void loadMore()}
                >
                  {loadingMore && <Spinner data-icon="inline-start" />}
                  {t('files.loadMore')}
                </Button>
              </div>
            )}
          </div>
        )}
      </Surface>
    </ViewShell>
  )
}
