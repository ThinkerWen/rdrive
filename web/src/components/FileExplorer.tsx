import { t } from '@/i18n'
import {
  ArrowCounterClockwise,
  ArrowLeft,
  CaretRight,
  ClockCounterClockwise,
  DownloadSimple,
  DotsThree,
  Eye,
  FolderOpen,
  PencilSimple,
  ShareFat,
  Star,
  Trash,
} from '@phosphor-icons/react'
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react'
import { api } from '@/api'
import { UploadStatus } from '@/components/UploadStatus'
import { IconAction } from '@/components/IconAction'
import { NodeFileIcon } from '@/components/FileIcon'
import { Surface, ToolbarCard } from '@/components/Workspace'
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
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Skeleton } from '@/components/ui/skeleton'
import { useMediaGrid } from '@/lib/use-media-grid'
import { useFileUploader } from '@/lib/use-file-uploader'
import { cn } from '@/lib/utils'
import type { Node } from '@/types'
import { formatBytes, formatDate, relativeTime } from '@/utils'

type Page = { items: Node[]; next_cursor?: string | null; has_more?: boolean }
type ViewMode = 'list' | 'grid'

export interface Crumb {
  id: string | null
  name: string
}

export function useDirectory(source: '/nodes' | '/vault/nodes' | '/vault/trash' | null,
  parent: string | null, search: string, reload: number, onError: (cause: unknown) => void, sort?: string) {
  const query = new URLSearchParams({ limit: '100' })
  if (parent) query.set('parent_id', parent)
  if (search.trim()) query.set('q', search.trim())
  if (sort) query.set('sort', sort)
  const url = source === '/vault/trash' ? source : source && source + '?' + query
  const [page, setPage] = useState<Page>({ items: [] })
  const [loading, setLoading] = useState(true)
  const [loadingMore, setLoadingMore] = useState(false)
  const previous = useRef<string | null>(null)
  const depth = useRef(1)
  const generation = useRef(0)

  useLayoutEffect(() => {
    let active = true
    generation.current++
    setLoadingMore(Boolean(url))
    if (previous.current !== url) {
      previous.current = url
      depth.current = 1
      setPage({ items: [] })
      setLoading(true)
    }
    if (!url) {
      active = false
      setLoading(false)
      return
    }
    const timer = window.setTimeout(async () => {
      try {
        let result = await api.get<Page>(url)
        const nodes = new Map(result.items.map(node => [node.id, node]))
        let pages = 1
        while (active && pages < depth.current && result.has_more && result.next_cursor) {
          result = await api.get<Page>(url + '&cursor=' + encodeURIComponent(result.next_cursor))
          for (const node of result.items) nodes.set(node.id, node)
          pages++
        }
        if (active) {
          depth.current = pages
          setPage({ ...result, items: [...nodes.values()] })
        }
      } catch (cause) {
        if (active) onError(cause)
      } finally {
        if (active) {
          setLoading(false)
          setLoadingMore(false)
        }
      }
    }, search && source !== '/vault/trash' ? 220 : 0)
    return () => {
      active = false
      generation.current++
      window.clearTimeout(timer)
    }
  }, [url, reload])

  async function loadMore() {
    if (!url || !page.next_cursor || loadingMore) return
    const request = ++generation.current
    setLoadingMore(true)
    try {
      const result = await api.get<Page>(url + '&cursor=' + encodeURIComponent(page.next_cursor))
      if (request !== generation.current) return
      const nodes = new Map(page.items.map(node => [node.id, node]))
      for (const node of result.items) nodes.set(node.id, node)
      depth.current++
      setPage({ ...result, items: [...nodes.values()] })
    } catch (cause) {
      if (request === generation.current) onError(cause)
    } finally {
      if (request === generation.current) setLoadingMore(false)
    }
  }
  return {
    items: url ? page.items : [],
    loading: Boolean(url) && loading,
    loadingMore,
    hasMore: Boolean(url) && page.has_more && Boolean(page.next_cursor),
    loadMore,
  }
}

export function useFileViewMode(storageKey = 'rdrive-files-view-mode') {
  const [viewMode, setViewMode] = useState<ViewMode>(() => {
    try {
      return window.localStorage.getItem(storageKey) === 'grid' ? 'grid' : 'list'
    } catch {
      return 'list'
    }
  })
  function changeViewMode(value: string) {
    if (value !== 'list' && value !== 'grid') return
    setViewMode(value)
    try {
      window.localStorage.setItem(storageKey, value)
    } catch {
      // Storage can be disabled in private or embedded browser contexts.
    }
  }
  return [viewMode, changeViewMode] as const
}

const noSelection = new Set<string>()

export function useFileSelection(items: Node[], enabled = true) {
  const [raw, setRaw] = useState<Set<string>>(new Set())
  const ids = useMemo(() => new Set(items.map(node => node.id)), [items])
  useEffect(() => {
    setRaw(previous => {
      const next = enabled ? new Set([...previous].filter(id => ids.has(id))) : noSelection
      return next.size === previous.size ? previous : next
    })
  }, [ids, enabled])
  const selected = enabled ? new Set([...raw].filter(id => ids.has(id))) : noSelection
  return {
    selected,
    toggle(id: string, checked: boolean) {
      if (!enabled) return
      setRaw(previous => {
        const next = new Set(previous)
        if (checked) next.add(id)
        else next.delete(id)
        return next
      })
    },
    setAll(checked: boolean) {
      setRaw(checked && enabled ? new Set(ids) : new Set())
    },
    clear() {
      setRaw(previous => previous.size ? new Set() : previous)
    },
  }
}

export type FileSelection = ReturnType<typeof useFileSelection>

export function FileBreadcrumbs({ crumbs, onJump, rootLabel, rootIcon }: {
  crumbs: Crumb[]
  onJump: (index: number) => void
  rootLabel?: string
  rootIcon?: ReactNode
}) {
  return (
    <ToolbarCard>
      {crumbs.length > 1 && (
        <IconAction label={t('files.goUp')} onClick={() => onJump(crumbs.length - 2)}>
          <ArrowLeft />
        </IconAction>
      )}
      {crumbs.length === 1 && rootIcon}
      <nav className="scrollbar-subtle flex min-w-0 flex-1 items-center overflow-x-auto" aria-label={t('files.folderPath')}>
        {crumbs.map((crumb, index) => (
          <div key={crumb.id ?? 'root'} className="flex shrink-0 items-center">
            {index > 0 && <CaretRight size={12} className="mx-0.5 text-muted-foreground" />}
            <button
              type="button"
              className={cn(
                'h-8 rounded-lg px-2.5 text-sm transition-colors hover:bg-secondary',
                index === crumbs.length - 1
                  ? 'font-medium text-foreground'
                  : 'text-muted-foreground hover:text-foreground',
              )}
              onClick={() => onJump(index)}
            >
              {index === 0 ? rootLabel ?? crumb.name : crumb.name}
            </button>
          </div>
        ))}
      </nav>
    </ToolbarCard>
  )
}

interface FileActions {
  downloadBase?: '/nodes' | '/vault/nodes'
  canPreview?: (node: Node) => boolean
  onPreview?: (node: Node) => void
  onShare?: (node: Node) => void
  onFavorite?: (node: Node) => void
  onVersions?: (node: Node) => void
  onRename?: (node: Node) => void
  onTrash?: (node: Node) => void
  onRestore?: (node: Node) => void
  onPurge?: (node: Node) => void
}

interface MenuAction {
  label: string
  icon: ReactNode
  onSelect?: () => void
  href?: string
  destructive?: boolean
}

interface FileBrowserProps {
  directory: ReturnType<typeof useDirectory>
  uploader: ReturnType<typeof useFileUploader>
  selection: FileSelection
  viewMode: ViewMode
  onOpen?: (node: Node) => void
  actions: FileActions
  empty: ReactNode
  footerNote: ReactNode
  uploadLabel: (name: string) => string
}

function MenuItem({ action, context = false }: { action: MenuAction; context?: boolean }) {
  const content = <>{action.icon}{action.label}</>
  if (context) {
    return action.href ? (
      <ContextMenuItem asChild><a href={action.href}>{content}</a></ContextMenuItem>
    ) : (
      <ContextMenuItem variant={action.destructive ? 'destructive' : 'default'} onSelect={action.onSelect}>
        {content}
      </ContextMenuItem>
    )
  }
  return action.href ? (
    <DropdownMenuItem asChild><a href={action.href}>{content}</a></DropdownMenuItem>
  ) : (
    <DropdownMenuItem variant={action.destructive ? 'destructive' : 'default'} onSelect={action.onSelect}>
      {content}
    </DropdownMenuItem>
  )
}

function FileBrowserView({ directory, uploader, selection, viewMode, onOpen, actions,
  empty, footerNote, uploadLabel }: FileBrowserProps) {
  const viewport = useRef<HTMLDivElement>(null)
  const { items, hasMore, loadingMore, loadMore, loading } = directory
  const selectable = !actions.onRestore && !actions.onPurge
  const { rows, start, end, style } = useMediaGrid(
    viewport,
    loading ? 0 : items.length,
    viewMode,
    true,
  )
  const { selected } = selection
  const allSelected = selectable && items.length > 0 && selected.size === items.length
  const someSelected = selectable && selected.size > 0 && selected.size < items.length

  function actionsFor(node: Node): MenuAction[] {
    if (actions.onRestore || actions.onPurge) {
      return [
        ...(actions.onRestore ? [{ label: t('files.restore'), icon: <ArrowCounterClockwise data-icon="inline-start" />,
          onSelect: () => actions.onRestore?.(node) }] : []),
        ...(actions.onPurge ? [{ label: t('files.deletePermanently'), icon: <Trash data-icon="inline-start" />,
          destructive: true, onSelect: () => actions.onPurge?.(node) }] : []),
      ]
    }
    if (node.kind === 'folder') {
      return [
        ...(actions.onFavorite ? [{ label: t('files.addToFavorites'), icon: <Star data-icon="inline-start" />,
          onSelect: () => actions.onFavorite?.(node) }] : []),
        ...(actions.onRename ? [{ label: t('files.rename'), icon: <PencilSimple data-icon="inline-start" />,
          onSelect: () => actions.onRename?.(node) }] : []),
        ...(actions.onTrash ? [{ label: t('files.moveToTrash'), icon: <Trash data-icon="inline-start" />,
          destructive: true, onSelect: () => actions.onTrash?.(node) }] : []),
      ]
    }
    const result: MenuAction[] = []
    if (actions.onPreview && actions.canPreview?.(node)) {
      result.push({ label: t('files.preview'), icon: <Eye data-icon="inline-start" />,
        onSelect: () => actions.onPreview?.(node) })
    }
    if (actions.downloadBase) {
      result.push({ label: t('files.download'), icon: <DownloadSimple data-icon="inline-start" />,
        href: `/api/v1${actions.downloadBase}/${node.id}/content` })
    }
    if (actions.onShare) {
      result.push({ label: t('files.shareAction'), icon: <ShareFat data-icon="inline-start" />,
        onSelect: () => actions.onShare?.(node) })
    }
    if (actions.onFavorite) {
      result.push({ label: t('files.addToFavorites'), icon: <Star data-icon="inline-start" />,
        onSelect: () => actions.onFavorite?.(node) })
    }
    if (actions.onVersions) {
      result.push({ label: t('files.versions'), icon: <ClockCounterClockwise data-icon="inline-start" />,
        onSelect: () => actions.onVersions?.(node) })
    }
    if (actions.onRename) {
      result.push({ label: t('files.rename'), icon: <PencilSimple data-icon="inline-start" />,
        onSelect: () => actions.onRename?.(node) })
    }
    if (actions.onTrash) {
      result.push({ label: t('files.moveToTrash'), icon: <Trash data-icon="inline-start" />,
        destructive: true, onSelect: () => actions.onTrash?.(node) })
    }
    return result
  }

  function renderItem(node: Node) {
    const isSelected = selectable && selected.has(node.id)
    const menu = actionsFor(node)
    const open = () => onOpen?.(node)
    const hasMoreActions = selectable && menu.some(action => action.onSelect && !action.href)
    const content = viewMode === 'list' ? (
      <>
        {selectable && (
          <div className="flex w-4 justify-center">
            <Checkbox
              checked={isSelected}
              onCheckedChange={(checked) => selection.toggle(node.id, checked === true)}
              aria-label={t('files.select', [node.name])}
            />
          </div>
        )}
        <div className="flex min-w-0 flex-1 items-center gap-3">
          <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-muted/70 transition-colors group-hover:bg-card">
            <NodeFileIcon node={node} size={22} />
          </span>
          <div className="min-w-0 flex-1">
            {onOpen ? (
              <button
                type="button"
                className="block max-w-full truncate text-left text-sm font-medium transition-colors hover:text-primary"
                title={node.name}
                onClick={open}
              >
                {node.name}
              </button>
            ) : (
              <span className="block truncate text-sm font-medium" title={node.name}>{node.name}</span>
            )}
            <span className="block truncate text-[11px] text-muted-foreground">
              {node.kind === 'folder' ? t('files.folder') : node.mime_type}
            </span>
          </div>
        </div>
        <span className="hidden w-20 truncate text-right text-xs text-muted-foreground sm:block">
          {node.kind === 'folder' ? '—' : formatBytes(node.size_bytes)}
        </span>
        <span className="hidden w-36 truncate text-xs text-muted-foreground md:block">
          {formatDate(node.updated_at)}
        </span>
        <div className="flex w-28 shrink-0 items-center justify-end gap-0.5">
          {actions.onRestore && (
            <Button variant="outline" size="sm" onClick={() => actions.onRestore?.(node)}>
              <ArrowCounterClockwise data-icon="inline-start" />
              <span className="hidden sm:inline">{t('files.restore')}</span>
            </Button>
          )}
          {actions.onPurge && (
            <IconAction
              label={t('files.deletePermanently')}
              className="text-destructive hover:bg-destructive/10 hover:text-destructive"
              onClick={() => actions.onPurge?.(node)}
            >
              <Trash />
            </IconAction>
          )}
          {node.kind === 'file' && actions.downloadBase && (
            <IconAction label={t('files.download')} className="hidden sm:inline-flex" asChild>
              <a href={`/api/v1${actions.downloadBase}/${node.id}/content`}>
                <DownloadSimple />
              </a>
            </IconAction>
          )}
          {node.kind === 'file' && actions.onShare && (
            <IconAction label={t('files.shareAction')} className="hidden sm:inline-flex" onClick={() => actions.onShare?.(node)}>
              <ShareFat />
            </IconAction>
          )}
          {hasMoreActions && (
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button variant="ghost" size="icon-sm" aria-label={t('files.moreActionsFor', [node.name])}>
                  <DotsThree />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end" className="w-40">
                <DropdownMenuGroup>
                  {menu.map(action => <MenuItem key={action.label} action={action} />)}
                </DropdownMenuGroup>
              </DropdownMenuContent>
            </DropdownMenu>
          )}
        </div>
      </>
    ) : (
      <>
        {selectable && (
          <div
            className={cn(
              'absolute left-3 top-3 z-10 group-hover:opacity-100 group-focus-within:opacity-100',
              isSelected ? 'opacity-100' : 'opacity-0',
            )}
            onClick={(event) => event.stopPropagation()}
          >
            <Checkbox
              checked={isSelected}
              onCheckedChange={(checked) => selection.toggle(node.id, checked === true)}
              aria-label={t('files.select', [node.name])}
            />
          </div>
        )}
        <button
          type="button"
          className="flex h-full w-full flex-col items-center justify-center gap-2.5 rounded-2xl px-4 pb-9 pt-6 text-center outline-none focus-visible:ring-2 focus-visible:ring-ring/50"
          title={node.name}
          onClick={open}
        >
          <span className="grid size-14 shrink-0 place-items-center rounded-2xl bg-muted/60 transition-all group-hover:scale-[1.04] group-hover:bg-card">
            <NodeFileIcon node={node} size={34} />
          </span>
          <span className="line-clamp-2 max-w-full break-all text-sm font-medium leading-5 text-foreground">
            {node.name}
          </span>
        </button>
        <div className="pointer-events-none absolute inset-x-4 bottom-3 flex items-center justify-between gap-2 text-[10px] text-muted-foreground opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 sm:text-[11px]">
          <span className="truncate">{node.kind === 'folder' ? t('files.folder') : formatBytes(node.size_bytes)}</span>
          <span className="shrink-0">{relativeTime(node.updated_at)}</span>
        </div>
      </>
    )

    return (
      <ContextMenu key={node.id}>
        <ContextMenuTrigger asChild>
          <div
            className={cn(
              viewMode === 'grid'
                ? 'group relative h-44 overflow-hidden rounded-2xl transition-colors'
                : 'group flex min-h-14 shrink-0 items-center gap-3 border-b border-border/70 px-4 transition-colors',
              isSelected
                ? viewMode === 'grid' ? 'bg-accent/65' : 'bg-accent/70'
                : viewMode === 'grid' ? 'bg-transparent hover:bg-muted/45' : 'hover:bg-muted/55',
            )}
            onDoubleClick={() => node.kind === 'folder' && onOpen?.(node)}
          >
            {content}
          </div>
        </ContextMenuTrigger>
        <ContextMenuContent className="w-44">
          <ContextMenuLabel className="max-w-56 truncate">{node.name}</ContextMenuLabel>
          <ContextMenuSeparator />
          {node.kind === 'folder' && onOpen && selectable && (
            <ContextMenuGroup>
              <ContextMenuItem onSelect={() => onOpen(node)}>
                <FolderOpen data-icon="inline-start" />
                {[' ', t('files.open'), ' ']}</ContextMenuItem>
            </ContextMenuGroup>
          )}
          <ContextMenuGroup>
            {menu.map(action => <MenuItem key={action.label} action={action} context />)}
          </ContextMenuGroup>
        </ContextMenuContent>
      </ContextMenu>
    )
  }

  return (
    <Surface>
      <UploadStatus uploader={uploader} uploadLabel={uploadLabel} />
      <input
        ref={uploader.inputRef}
        type="file"
        multiple
        hidden
        onChange={(event) => uploader.acceptFiles(event.target.files)}
      />
      {viewMode === 'list' ? (
        <div className="flex h-9 shrink-0 items-center gap-3 border-b border-border bg-muted/35 px-4 text-[11px] font-medium text-muted-foreground">
          {selectable && (
            <div className="flex w-4 justify-center">
              <Checkbox
                checked={allSelected ? true : someSelected ? 'indeterminate' : false}
                onCheckedChange={(checked) => selection.setAll(checked === true)}
                aria-label={t('files.selectAll')}
              />
            </div>
          )}
          <div className="flex-1">{t('files.name')}</div>
          <div className="hidden w-20 text-right sm:block">{t('files.size')}</div>
          <div className="hidden w-36 md:block">{t('files.updated')}</div>
          <div className="w-28 text-right">{t('files.actions')}</div>
        </div>
      ) : (
        <div className="flex h-10 shrink-0 items-center gap-2 px-5 pt-2 text-[11px] font-medium text-muted-foreground">
          {selectable && (
            <>
              <Checkbox
                checked={allSelected ? true : someSelected ? 'indeterminate' : false}
                onCheckedChange={(checked) => selection.setAll(checked === true)}
                aria-label={t('files.selectAll')}
              />
              <span>{t('files.selectAll')}</span>
            </>
          )}
          <span className="ml-auto">
            {selected.size > 0 ? t('files.selected', [selected.size]) : t('files.items', [items.length])}
          </span>
        </div>
      )}

      {loading ? (
        viewMode === 'grid' ? (
          <div className="grid grid-cols-2 gap-x-4 gap-y-6 px-4 pb-6 pt-2 md:grid-cols-3 md:px-5 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
            {Array.from({ length: 12 }, (_, index) => (
              <div key={index} className="flex h-44 flex-col items-center justify-center gap-3 rounded-2xl p-3">
                <Skeleton className="size-14 rounded-2xl" />
                <Skeleton className="h-3.5 w-3/4" />
                <Skeleton className="h-2.5 w-1/2" />
              </div>
            ))}
          </div>
        ) : (
          <div className="flex flex-col">
            {[0, 1, 2, 3, 4].map((value) => (
              <div key={value} className="flex h-14 items-center gap-3 border-b border-border/70 px-4">
                {selectable && <Skeleton className="size-4 rounded-[4px]" />}
                <Skeleton className="size-9 rounded-lg" />
                <div className="flex flex-1 flex-col gap-1.5">
                  <Skeleton className="h-3.5 w-40 max-w-[45%]" />
                  <Skeleton className="h-2.5 w-24 max-w-[30%]" />
                </div>
                <Skeleton className="hidden h-3 w-14 sm:block" />
                <Skeleton className="hidden h-3 w-24 md:block" />
              </div>
            ))}
          </div>
        )
      ) : items.length === 0 ? empty : (
        <div ref={viewport} className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto">
          <div className={viewMode === 'grid' ? 'px-4 pb-6 pt-2 md:px-5' : undefined}>
            <div
              ref={rows}
              style={style}
              className={viewMode === 'grid'
                ? 'grid grid-cols-2 gap-x-4 gap-y-6 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6'
                : 'flex flex-col'}
            >
              {items.slice(start, end).map(renderItem)}
            </div>
          </div>
          {hasMore && (
            <div className="flex justify-center py-4">
              <Button variant="outline" size="sm" disabled={loadingMore} onClick={loadMore}>
                {loadingMore ? t('files.loading') : t('files.loadMore')}
              </Button>
            </div>
          )}
        </div>
      )}
      <footer className="flex h-9 shrink-0 items-center justify-between border-t border-border px-4 text-[11px] text-muted-foreground">
        <span>{t('files.items', [items.length])}</span>
        <span className="hidden items-center gap-1.5 sm:flex">{footerNote}</span>
      </footer>
    </Surface>
  )
}

export function FileBrowser(props: FileBrowserProps) {
  return <FileBrowserView {...props} />
}
