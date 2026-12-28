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
import { api, uploadFile } from '@/api'
import { EmptyState } from '@/components/EmptyState'
import { IconAction } from '@/components/IconAction'
import { Modal } from '@/components/Modal'
import { MediaTimeline, type TimelinePeriod } from '@/components/MediaTimeline'
import { useMediaGrid } from '@/lib/use-media-grid'
import { OsmMap } from '@/components/OsmMap'
import { PlyrMedia } from '@/components/PlyrMedia'
import {
  UploadConflictDialog,
  useUploadConflictResolver,
} from '@/components/UploadConflictDialog'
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
import { Progress } from '@/components/ui/progress'
import { Skeleton } from '@/components/ui/skeleton'
import { Spinner } from '@/components/ui/spinner'
import { Textarea } from '@/components/ui/textarea'
import { uploadDropHandlers } from '@/lib/upload-drop'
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

export type MediaKind = 'photo' | 'video' | 'music'

interface MediaKindConfig {
  title: string
  subtitle: string
  icon: Icon
  accept: string
  mimePrefix: string
  uploadLabel: string
  uploadBusy: string
  uploadDone: string
  invalidType: string
  emptyTitle: string
  emptyDescription: string
  supportsCollections: boolean
}

const MEDIA_CONFIG: Record<MediaKind, MediaKindConfig> = {
  photo: {
    title: '相册',
    subtitle: '全部照片',
    icon: Images,
    accept: 'image/*,.heic,.heif',
    mimePrefix: 'image/',
    uploadLabel: '添加照片',
    uploadBusy: '正在导入',
    uploadDone: '已加入相册',
    invalidType: '不是图片文件',
    emptyTitle: '还没有照片',
    emptyDescription: '上传图片后，它们会自动成为可整理的媒体资产。',
    supportsCollections: true,
  },
  video: {
    title: '视频',
    subtitle: '全部视频',
    icon: FilmStrip,
    accept: 'video/*',
    mimePrefix: 'video/',
    uploadLabel: '添加视频',
    uploadBusy: '正在导入',
    uploadDone: '已加入视频',
    invalidType: '不是视频文件',
    emptyTitle: '还没有视频',
    emptyDescription: '上传视频后，点击卡片即可在这里直接播放。',
    supportsCollections: false,
  },
  music: {
    title: '音乐',
    subtitle: '全部音乐',
    icon: MusicNotes,
    accept: 'audio/*',
    mimePrefix: 'audio/',
    uploadLabel: '添加音乐',
    uploadBusy: '正在导入',
    uploadDone: '已加入音乐',
    invalidType: '不是音频文件',
    emptyTitle: '还没有音乐',
    emptyDescription: '上传音频文件后，可在此直接播放并管理你的音乐收藏。',
    supportsCollections: false,
  },
}

interface GalleryViewProps {
  notify: (message: string, tone?: 'success' | 'error') => void
  kind: MediaKind
}

interface MediaPage {
  items: MediaAsset[]
  next_cursor?: string | null
  has_more?: boolean
}

function mediaPage(kind: MediaKind, period: TimelinePeriod | null, cursor?: string | null) {
  const query = new URLSearchParams({ kind, limit: '100' })
  if (period) {
    query.set('from', period.from)
    query.set('to', period.to)
  }
  if (cursor) query.set('cursor', cursor)
  return api.get<MediaPage>(`/media?${query}`)
}

export function GalleryView({ notify, kind }: GalleryViewProps) {
  const baseConfig = MEDIA_CONFIG[kind]
  const config = {
    ...baseConfig,
    title: t(baseConfig.title),
    subtitle: t(baseConfig.subtitle),
    uploadLabel: t(baseConfig.uploadLabel),
    uploadBusy: t(baseConfig.uploadBusy),
    uploadDone: t(baseConfig.uploadDone),
    invalidType: t(baseConfig.invalidType),
    emptyTitle: t(baseConfig.emptyTitle),
    emptyDescription: t(baseConfig.emptyDescription),
  }
  const KindIcon = config.icon
  const [media, setMedia] = useState<MediaAsset[]>([])
  const [collections, setCollections] = useState<Collection[]>([])
  const [activeCollection, setActiveCollection] = useState<string | null>(null)
  const [period, setPeriod] = useState<TimelinePeriod | null>(null)
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [loading, setLoading] = useState(true)
  const [uploading, setUploading] = useState('')
  const [uploadProgress, setUploadProgress] = useState(0)
  const {
    pending: uploadConflict,
    resolveConflict,
    choose: chooseUploadConflict,
  } = useUploadConflictResolver()
  const [creating, setCreating] = useState(false)
  const [collectionName, setCollectionName] = useState('')
  const [description, setDescription] = useState('')
  const [reload, setReload] = useState(0)
  const [nextCursor, setNextCursor] = useState<string | null>(null)
  const [hasMore, setHasMore] = useState(false)
  const [loadingMore, setLoadingMore] = useState(false)
  const [trashDialog, setTrashDialog] = useState<{
    asset: MediaAsset
    references: AssetReferences
  } | null>(null)
  const [trashSelection, setTrashSelection] = useState<Set<string>>(new Set())
  const [trashBusy, setTrashBusy] = useState(false)
  const [preview, setPreview] = useState<MediaAsset | null>(null)
  const [playing, setPlaying] = useState<MediaAsset | null>(null)
  const [isPlaying, setIsPlaying] = useState(false)
  const [currentTime, setCurrentTime] = useState(0)
  const [duration, setDuration] = useState(0)
  const fileInput = useRef<HTMLInputElement>(null)
  const audioRef = useRef<HTMLAudioElement>(null)
  const loadedScope = useRef<string | null>(null)
  const loadedWindow = useRef<{ count: number; lastId?: string }>({ count: 0 })
  const pageRequest = useRef(0)
  const refreshing = useRef(false)
  const refreshPending = useRef(false)
  const grid = useRef<HTMLDivElement>(null)
  const scope = JSON.stringify([kind, activeCollection, period?.from, period?.to])
  const virtual = useMediaGrid(grid, loading || kind === 'music' ? 0 : media.length, scope)
  const moreButton = useRef<HTMLButtonElement>(null)
  const loadNext = useRef(loadMore)
  loadNext.current = loadMore

  useEffect(() => {
    if (!hasMore || loading || loadingMore || activeCollection || !moreButton.current || !grid.current) return
    const observer = new IntersectionObserver(([entry]) => {
      if (entry.isIntersecting) void loadNext.current()
    }, { root: grid.current, rootMargin: '0px 0px 320px' })
    observer.observe(moreButton.current)
    return () => observer.disconnect()
  }, [hasMore, loading, loadingMore, activeCollection, nextCursor])

  function selectCollection(id: string | null) {
    setPeriod(null)
    setActiveCollection(id)
  }
  const anchor = useRef<{ id: string; top: number } | null>(null)

  useServerEvents(
    ['node', 'media_asset', 'collection', 'collection_asset'],
    () => {
      if (refreshing.current || loadingMore) refreshPending.current = true
      else setReload((value) => value + 1)
    },
    180,
    (event) => {
      if (event.kind === 'node') {
        if (event.payload.space && event.payload.space !== 'default') return false
        return event.payload.kind !== 'folder' || event.payload.op !== 'insert'
      }
      if (event.kind === 'media_asset') return event.payload.asset_kind === kind
      return config.supportsCollections
    },
  )

  useLayoutEffect(() => {
    const previous = anchor.current
    anchor.current = null
    if (!previous || !grid.current) return
    const item = grid.current.querySelector<HTMLElement>(`[data-asset-id="${CSS.escape(previous.id)}"]`)
    if (item) grid.current.scrollTop += item.getBoundingClientRect().top - previous.top
  }, [media])

  useEffect(() => {
    let active = true
    const reset = loadedScope.current !== scope
    const { count, lastId } = reset ? { count: 0, lastId: undefined } : loadedWindow.current
    const target = Math.max(100, count)
    pageRequest.current++
    setLoadingMore(false)
    refreshing.current = true
    refreshPending.current = false
    if (reset) {
      if (grid.current) grid.current.scrollTop = 0
      setMedia([])
      setNextCursor(null)
      setHasMore(false)
      setLoading(true)
      setSelected(new Set())
    }
    async function refreshPages() {
      let page = await mediaPage(kind, period)
      const items = [...page.items]
      const ids = new Set(items.map((item) => item.id))
      while (active && page.next_cursor && items.length < target) {
        page = await mediaPage(kind, period, page.next_cursor)
        for (const item of page.items) {
          if (!ids.has(item.id)) items.push(item)
          ids.add(item.id)
        }
      }
      if (active && page.next_cursor && lastId && !ids.has(lastId)) {
        page = await mediaPage(kind, period, page.next_cursor)
        items.push(...page.items.filter((item) => !ids.has(item.id)))
      }
      return { ...page, items }
    }
    async function load() {
      try {
        const [mediaResult, collectionResult] = await Promise.all([
          config.supportsCollections && activeCollection
            ? api.get<MediaPage>(`/collections/${activeCollection}/items`)
            : refreshPages(),
          config.supportsCollections
            ? api.get<{ items: Collection[] }>('/collections')
            : Promise.resolve(null),
        ])
        if (!active) return
        if (!reset && grid.current && grid.current.scrollTop > 0) {
          const bounds = grid.current.getBoundingClientRect()
          const visible = Array.from(grid.current.querySelectorAll<HTMLElement>('[data-asset-id]'))
            .find((item) => {
              const rect = item.getBoundingClientRect()
              return rect.bottom > bounds.top && rect.right > bounds.left + bounds.width / 2
            })
          if (visible?.dataset.assetId) {
            anchor.current = { id: visible.dataset.assetId, top: visible.getBoundingClientRect().top }
          }
        }
        loadedScope.current = scope
        loadedWindow.current = {
          count: mediaResult.items.length,
          lastId: mediaResult.items.at(-1)?.id,
        }
        setMedia(mediaResult.items)
        setNextCursor(mediaResult.next_cursor ?? null)
        setHasMore(Boolean(mediaResult.has_more))
        if (collectionResult) setCollections(collectionResult.items)
        if (!mediaResult.has_more) {
          const present = new Set(mediaResult.items.map((item) => item.id))
          setSelected((current) => new Set([...current].filter((id) => present.has(id))))
        }
      } catch (cause) {
        if (active) notify(errorMessage(cause), 'error')
      } finally {
        if (active) {
          refreshing.current = false
          setLoading(false)
          if (refreshPending.current) setReload((value) => value + 1)
        }
      }
    }
    void load()
    return () => {
      active = false
    }
  }, [activeCollection, config.supportsCollections, kind, reload, period, scope])

  useEffect(() => {
    if (!preview) return
    const fresh = media.find((asset) => asset.id === preview.id)
    if (fresh && fresh !== preview) setPreview(fresh)
  }, [media, preview])

  useEffect(() => {
    const audio = audioRef.current
    if (!audio || !playing) return
    if (isPlaying) {
      void audio.play().catch(() => setIsPlaying(false))
    } else {
      audio.pause()
    }
  }, [isPlaying, playing])

  async function uploadMedia(files: FileList | null) {
    if (!files?.length) return
    for (const file of Array.from(files)) {
      if (!isAcceptedMediaFile(file, kind, config.mimePrefix)) {
        notify(`${file.name} ${config.invalidType}`, 'error')
        continue
      }
      setUploading(file.name)
      setUploadProgress(0)
      try {
        const result = await uploadFile(file, null, setUploadProgress, {
          onConflict: resolveConflict,
        })
        if (!result) {
          notify(`${file.name} 已跳过`)
        } else {
          notify(uploadSuccessMessage(result, `${result.node.name} ${config.uploadDone}`))
        }
      } catch (cause) {
        notify(errorMessage(cause), 'error')
      }
    }
    setUploading('')
    if (fileInput.current) fileInput.current.value = ''
    setReload((value) => value + 1)
  }

  async function createCollection() {
    if (!collectionName.trim()) return
    try {
      const collection = await api.post<Collection>('/collections', {
        name: collectionName.trim(),
        description: description.trim(),
      })
      setCreating(false)
      setCollectionName('')
      setDescription('')
      selectCollection(collection.id)
      setReload((value) => value + 1)
      notify('集合已创建')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function addSelected(collectionId: string) {
    const ids = [...selected]
    if (!ids.length) {
      notify('先选择要加入集合的照片', 'error')
      return
    }
    for (const assetId of ids) {
      try {
        await api.put(`/collections/${collectionId}/assets/${encodeURIComponent(assetId)}`)
      } catch (cause) {
        notify(errorMessage(cause), 'error')
      }
    }
    setSelected(new Set())
    setReload((value) => value + 1)
    notify(`已将 ${ids.length} 项加入集合`)
  }

  async function removeItem(assetId: string) {
    if (!activeCollection) return
    try {
      await api.delete(`/collections/${activeCollection}/assets/${encodeURIComponent(assetId)}`)
      setReload((value) => value + 1)
      notify('已从集合移除，原文件保持不变')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function loadMore() {
    if (!nextCursor || loadingMore || refreshing.current) return
    const request = ++pageRequest.current
    setLoadingMore(true)
    try {
      const result = await mediaPage(kind, period, nextCursor)
      if (request !== pageRequest.current) return
      loadedWindow.current = {
        count: loadedWindow.current.count + result.items.length,
        lastId: result.items.at(-1)?.id,
      }
      setMedia((current) => {
        const ids = new Set(current.map((asset) => asset.id))
        return [...current, ...result.items.filter((asset) => !ids.has(asset.id))]
      })
      setNextCursor(result.next_cursor ?? null)
      setHasMore(Boolean(result.has_more))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      if (request === pageRequest.current) {
        setLoadingMore(false)
        if (refreshPending.current) setReload((value) => value + 1)
      }
    }
  }

  async function openTrash(asset: MediaAsset) {
    try {
      const references = await api.get<AssetReferences>(`/media/${asset.id}/references`)
      setTrashDialog({ asset, references })
      setTrashSelection(new Set(references.references.map((item) => item.node_id)))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function confirmTrash() {
    if (!trashDialog || trashSelection.size === 0 || trashBusy) return
    setTrashBusy(true)
    try {
      const response = await api.post<{
        results: Array<{ asset_id: string; status: string; code?: string; message?: string }>
      }>('/media/batch/trash', {
        items: [
          {
            asset_id: trashDialog.asset.id,
            revision: trashDialog.references.revision,
            node_ids: [...trashSelection],
          },
        ],
      })
      const result = response.results[0]
      if (!result || result.status !== 'applied') {
        notify(result?.message ?? '移入回收站失败', 'error')
        return
      }
      if (playing?.id === trashDialog.asset.id) {
        setPlaying(null)
        setIsPlaying(false)
      }
      if (preview?.id === trashDialog.asset.id) setPreview(null)
      setTrashDialog(null)
      setTrashSelection(new Set())
      setReload((value) => value + 1)
      notify('已移入回收站')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setTrashBusy(false)
    }
  }

  function toggleSelected(assetId: string, checked: boolean) {
    setSelected((previous) => {
      const next = new Set(previous)
      if (checked) next.add(assetId)
      else next.delete(assetId)
      return next
    })
  }

  function playTrack(asset: MediaAsset) {
    if (playing?.id === asset.id) {
      setIsPlaying((value) => !value)
      return
    }
    setPlaying(asset)
    setIsPlaying(true)
    setCurrentTime(0)
    setDuration(0)
  }

  const activeName = collections.find((item) => item.id === activeCollection)?.name
  const showAside = config.supportsCollections && kind === 'photo'
  const uploadDrop = uploadDropHandlers((files) => void uploadMedia(files))

  return (
    <ViewShell>
      <ToolbarRow>
        <ToolbarCard>
          <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-accent text-accent-foreground">
            <KindIcon weight="fill" size={18} />
          </span>
          <div className="flex min-w-0 flex-1 items-baseline gap-2">
            <h1 className="shrink-0 text-sm font-semibold">{config.title}</h1>
            <span className="truncate text-xs text-muted-foreground">
              {showAside ? (activeName ?? config.subtitle) : config.subtitle}
            </span>
          </div>
          <span className="shrink-0 rounded-full bg-secondary px-2 py-0.5 text-[11px] text-muted-foreground">
            {media.length}
          </span>
        </ToolbarCard>

        <ToolbarActions className="max-w-full overflow-x-auto">
          {showAside && selected.size > 0 && (
            <>
              <Button variant="secondary" size="sm" onClick={() => setSelected(new Set())}>
                <X data-icon="inline-start" />
                <span className="hidden sm:inline">已选 {selected.size} 项</span>
              </Button>
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button variant="outline" size="sm">
                    <FolderPlus data-icon="inline-start" />
                    加入集合
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-48">
                  <DropdownMenuLabel>选择集合</DropdownMenuLabel>
                  <DropdownMenuGroup>
                    {collections.length > 0 ? collections.map((collection) => (
                      <DropdownMenuItem
                        key={collection.id}
                        onSelect={() => void addSelected(collection.id)}
                      >
                        <FolderOpen data-icon="inline-start" className="text-file-folder" />
                        <span className="truncate">{collection.name}</span>
                      </DropdownMenuItem>
                    )) : (
                      <DropdownMenuItem disabled>还没有集合</DropdownMenuItem>
                    )}
                  </DropdownMenuGroup>
                </DropdownMenuContent>
              </DropdownMenu>
            </>
          )}
          {showAside && (
            <Button variant="ghost" size="sm" onClick={() => setCreating(true)}>
              <Plus data-icon="inline-start" />
              <span className="hidden md:inline">新建集合</span>
            </Button>
          )}
          <Button size="sm" onClick={() => fileInput.current?.click()} {...uploadDrop}>
            <UploadSimple data-icon="inline-start" />
            <span className="hidden sm:inline">{config.uploadLabel}</span>
          </Button>
          <input
            ref={fileInput}
            type="file"
            accept={config.accept}
            multiple
            hidden
            onChange={(event) => void uploadMedia(event.target.files)}
          />
        </ToolbarActions>
      </ToolbarRow>

      <Surface>
        {uploading && (
          <div className="flex shrink-0 items-center gap-3 border-b border-border bg-accent/50 px-4 py-2.5">
            <Spinner className="text-primary" />
            <span className="min-w-0 flex-1 truncate text-xs">
              {uploadConflict
                ? `等待处理 ${uploadConflict.file.name} 的冲突`
                : `${config.uploadBusy} ${uploading}`}
            </span>
            <Progress value={uploadProgress} className="hidden w-40 sm:flex" />
            <span className="text-xs tabular-nums text-muted-foreground">{uploadProgress}%</span>
          </div>
        )}

        {loading ? (
          <div className="grid min-h-0 flex-1 grid-cols-1 md:grid-cols-[220px_minmax(0,1fr)]">
            {showAside && (
              <div className="hidden flex-col gap-2 border-r border-border p-3 md:flex">
                <Skeleton className="mb-1 h-3 w-16" />
                {[0, 1, 2].map((value) => <Skeleton key={value} className="h-10 w-full rounded-lg" />)}
              </div>
            )}
            <div className="grid grid-cols-2 content-start gap-3 p-4 sm:grid-cols-3 xl:grid-cols-4">
              {[0, 1, 2, 3, 4, 5].map((value) => (
                <div key={value} className="flex flex-col gap-2">
                  <Skeleton className={cn('w-full rounded-xl', kind === 'music' ? 'h-16' : 'aspect-square')} />
                  <Skeleton className="h-3 w-2/3" />
                  <Skeleton className="h-2.5 w-1/2" />
                </div>
              ))}
            </div>
          </div>
        ) : kind === 'music' ? (
          <>
            <div className="flex h-11 shrink-0 items-center justify-between border-b border-border px-4">
              <h2 className="truncate text-sm font-medium">全部音乐</h2>
              <span className="shrink-0 text-xs text-muted-foreground">{media.length} 首</span>
            </div>
            <div className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto">
              {media.length === 0 ? (
                <EmptyState
                  icon={MusicNotes}
                  title={config.emptyTitle}
                  description={config.emptyDescription}
                  action={(
                    <Button size="sm" onClick={() => fileInput.current?.click()} {...uploadDrop}>
                      <UploadSimple data-icon="inline-start" />
                      {config.uploadLabel}
                    </Button>
                  )}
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
                              aria-label={playingNow ? `暂停 ${asset.name}` : `播放 ${asset.name}`}
                              onClick={() => playTrack(asset)}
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
                              label={playingNow ? '暂停' : '播放'}
                              onClick={() => playTrack(asset)}
                            >
                              {playingNow ? <Pause /> : <Play />}
                            </IconAction>
                            <IconAction
                              label="查看详情"
                              onClick={() => setPreview(asset)}
                            >
                              <Info />
                            </IconAction>
                          </article>
                        </ContextMenuTrigger>
                        <ContextMenuContent className="w-44">
                          <ContextMenuLabel className="max-w-56 truncate">{asset.name}</ContextMenuLabel>
                          <ContextMenuSeparator />
                          <ContextMenuGroup>
                            <ContextMenuItem onSelect={() => playTrack(asset)}>
                              {playingNow ? (
                                <Pause data-icon="inline-start" />
                              ) : (
                                <Play data-icon="inline-start" />
                              )}
                              {playingNow ? '暂停' : '播放'}
                            </ContextMenuItem>
                            <ContextMenuItem onSelect={() => setPreview(asset)}>
                              <Info data-icon="inline-start" />
                              查看详情
                            </ContextMenuItem>
                            <ContextMenuItem asChild>
                              <a href={`/api/v1/nodes/${asset.primary_file_id}/content`}>
                                <DownloadSimple data-icon="inline-start" />
                                下载
                              </a>
                            </ContextMenuItem>
                          </ContextMenuGroup>
                          <ContextMenuSeparator />
                          <ContextMenuItem
                            variant="destructive"
                            onSelect={() => void openTrash(asset)}
                          >
                            <Trash data-icon="inline-start" />
                            移入回收站
                          </ContextMenuItem>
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
                  onLoadedMetadata={(event) => setDuration(event.currentTarget.duration || 0)}
                  onTimeUpdate={(event) => setCurrentTime(event.currentTarget.currentTime)}
                  onEnded={() => {
                    setIsPlaying(false)
                    setCurrentTime(0)
                  }}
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
                  aria-label={isPlaying ? '暂停' : '播放'}
                  onClick={() => setIsPlaying((value) => !value)}
                >
                  {isPlaying ? <Pause weight="fill" /> : <Play weight="fill" />}
                </Button>
                <input
                  type="range"
                  min={0}
                  max={duration || 0}
                  step={0.1}
                  value={Math.min(currentTime, duration || 0)}
                  aria-label="播放进度"
                  className="h-1 min-w-0 flex-1 accent-primary"
                  onChange={(event) => {
                    const next = Number(event.target.value)
                    if (audioRef.current) audioRef.current.currentTime = next
                    setCurrentTime(next)
                  }}
                />
                <span className="shrink-0 text-[11px] tabular-nums text-muted-foreground sm:hidden">
                  {formatTime(currentTime)}
                </span>
              </div>
            )}
          </>
        ) : (
          <div
            className={cn(
              'grid min-h-0 flex-1 grid-cols-1',
              showAside && 'md:grid-cols-[220px_minmax(0,1fr)]',
            )}
          >
            {showAside && (
              <aside className="scrollbar-subtle flex shrink-0 gap-1 overflow-x-auto border-b border-border p-2 md:max-h-none md:flex-col md:overflow-y-auto md:border-b-0 md:border-r md:p-3">
                <div className="hidden px-2 pb-1.5 text-[11px] font-medium text-muted-foreground md:block">
                  我的集合
                </div>
                <button
                  type="button"
                  className={cn(
                    'flex h-10 shrink-0 items-center gap-2 rounded-lg px-2.5 text-left text-sm transition-colors md:w-full',
                    activeCollection === null
                      ? 'bg-accent font-medium text-accent-foreground'
                      : 'hover:bg-muted',
                  )}
                  onClick={() => selectCollection(null)}
                >
                  <Images
                    weight={activeCollection === null ? 'fill' : 'regular'}
                    size={18}
                    className="shrink-0"
                  />
                  <span>全部照片</span>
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
                      onClick={() => selectCollection(collection.id)}
                    >
                      <FolderOpen
                        weight="fill"
                        size={18}
                        className="shrink-0 text-file-folder"
                      />
                      <span className="flex min-w-0 flex-col">
                        <span className="truncate text-sm">{collection.name}</span>
                        <span className="text-[11px] font-normal text-muted-foreground">
                          {collection.item_count} 个项目
                        </span>
                      </span>
                    </button>
                  )
                })}
              </aside>
            )}

            <div className="flex min-h-0 min-w-0 flex-1 flex-col">
              <div className="flex h-11 shrink-0 items-center justify-between border-b border-border px-4">
                <h2 className="truncate text-sm font-medium">
                  {showAside ? (activeName ?? '全部照片') : `全部${config.title}`}
                </h2>
                <div className="flex shrink-0 items-center gap-2">
                  {!activeCollection && (
                    <MediaTimeline kind={kind} value={period} onChange={setPeriod} revision={reload} />
                  )}
                  <span className="hidden text-xs tabular-nums text-muted-foreground sm:inline">
                    {media.length}{hasMore ? '+' : ''} 个项目
                  </span>
                </div>
              </div>

              <div ref={grid} className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto p-3 sm:p-4 [overflow-anchor:none]">
                {media.length === 0 ? (
                  <EmptyState
                    icon={showAside && activeCollection ? FolderOpen : KindIcon}
                    title={showAside && activeCollection ? '这个集合还是空的' : config.emptyTitle}
                    description={
                      showAside && activeCollection
                        ? '在“全部照片”中选择项目，再通过“加入集合”整理到这里。'
                        : config.emptyDescription
                    }
                    action={showAside && activeCollection ? (
                      <Button variant="outline" size="sm" onClick={() => selectCollection(null)}>
                        查看全部照片
                      </Button>
                    ) : (
                      <Button size="sm" onClick={() => fileInput.current?.click()} {...uploadDrop}>
                        <UploadSimple data-icon="inline-start" />
                        {config.uploadLabel}
                      </Button>
                    )}
                  />
                ) : (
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
                                      onClick={() => setPreview(asset)}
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
                                    onOpen={() => setPreview(asset)}
                                  />
                                )}
                                {showAside && (
                                  <div className="absolute left-2 top-2">
                                    <Checkbox
                                      checked={isSelected}
                                      onCheckedChange={(checked) => toggleSelected(asset.id, checked === true)}
                                      aria-label={isSelected ? `取消选择 ${asset.name}` : `选择 ${asset.name}`}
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
                                    label="从集合移除"
                                    className="absolute right-2 top-2 bg-background/85 shadow-sm backdrop-blur hover:bg-background"
                                    onClick={() => void removeItem(asset.id)}
                                  >
                                    <Trash />
                                  </IconAction>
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
                                  <IconAction label="播放视频" onClick={() => setPreview(asset)}>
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
                              <ContextMenuItem onSelect={() => setPreview(asset)}>
                                {kind === 'video' ? (
                                  <Play data-icon="inline-start" />
                                ) : (
                                  <Eye data-icon="inline-start" />
                                )}
                                {kind === 'video' ? '播放视频' : '查看照片'}
                              </ContextMenuItem>
                              {showAside && (
                                <ContextMenuItem
                                  onSelect={() => toggleSelected(asset.id, !isSelected)}
                                >
                                  {isSelected ? (
                                    <Square data-icon="inline-start" />
                                  ) : (
                                    <CheckSquare data-icon="inline-start" />
                                  )}
                                  {isSelected ? '取消选择' : '选择'}
                                </ContextMenuItem>
                              )}
                              <ContextMenuItem asChild>
                                <a href={`/api/v1/nodes/${asset.primary_file_id}/content`}>
                                  <DownloadSimple data-icon="inline-start" />
                                  下载
                                </a>
                              </ContextMenuItem>
                              {showAside && activeCollection && (
                                <ContextMenuItem onSelect={() => void removeItem(asset.id)}>
                                  <X data-icon="inline-start" />
                                  从集合移除
                                </ContextMenuItem>
                              )}
                            </ContextMenuGroup>
                            <ContextMenuSeparator />
                            <ContextMenuItem
                              variant="destructive"
                              onSelect={() => void openTrash(asset)}
                            >
                              <Trash data-icon="inline-start" />
                              移入回收站
                            </ContextMenuItem>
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
                          onClick={() => void loadMore()}
                        >
                          {loadingMore ? '加载中…' : '加载更多'}
                        </Button>
                      </div>
                    )}
                  </>
                )}
              </div>
            </div>
          </div>
        )}
      </Surface>

      <Modal
        open={creating}
        title="新建集合"
        description="集合是媒体资产的组织视图，不拥有独立文件。"
        onClose={() => setCreating(false)}
        footer={(
          <>
            <Button variant="ghost" onClick={() => setCreating(false)}>
              取消
            </Button>
            <Button onClick={() => void createCollection()} disabled={!collectionName.trim()}>
              创建集合
            </Button>
          </>
        )}
      >
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor="collection-name">集合名称</FieldLabel>
            <Input
              id="collection-name"
              value={collectionName}
              onChange={(event) => setCollectionName(event.target.value)}
              placeholder="例如 2026 旅行"
              autoFocus
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="collection-description">描述（可选）</FieldLabel>
            <Textarea
              id="collection-description"
              rows={3}
              value={description}
              onChange={(event) => setDescription(event.target.value)}
              placeholder="记录这个集合的主题"
            />
          </Field>
        </FieldGroup>
      </Modal>

      <Modal
        open={Boolean(preview)}
        title={preview?.name ?? ''}
        description={
          preview
            ? mediaDescription(preview)
            : undefined
        }
        onClose={() => setPreview(null)}
        contentClassName="max-h-[92vh] overflow-hidden rounded-2xl sm:max-w-6xl"
        footer={preview && (
          <>
            {hasLiveMotion(preview) && (
              <Button variant="ghost" asChild>
                <a href={derivativeUrl(preview, 'motion_preview')}>
                  <Broadcast data-icon="inline-start" />
                  下载动态片段
                </a>
              </Button>
            )}
            <Button variant="outline" asChild>
              <a href={`/api/v1/nodes/${preview.primary_file_id}/content`}>
                <DownloadSimple data-icon="inline-start" />
                下载原文件
              </a>
            </Button>
          </>
        )}
      >
        {preview && (
          <div className="grid h-[min(68vh,700px)] min-h-[420px] grid-rows-[minmax(0,1fr)_minmax(0,44%)] gap-3 overflow-hidden lg:grid-cols-[minmax(0,1fr)_320px] lg:grid-rows-1">
            <MediaStage asset={preview} />
            <MediaMetadataPanel key={preview.primary_file_id} asset={preview} />
          </div>
        )}
      </Modal>

      <Modal
        open={Boolean(trashDialog)}
        title="移入回收站"
        description="选择要移除的文件位置。未选中的其他引用会继续保留在网盘中。"
        onClose={() => {
          if (!trashBusy) setTrashDialog(null)
        }}
        footer={(
          <>
            <Button
              variant="ghost"
              disabled={trashBusy}
              onClick={() => setTrashDialog(null)}
            >
              取消
            </Button>
            <Button
              variant="destructive"
              disabled={trashSelection.size === 0 || trashBusy}
              onClick={() => void confirmTrash()}
            >
              <Trash data-icon="inline-start" />
              移入回收站 ({trashSelection.size})
            </Button>
          </>
        )}
      >
        <div className="space-y-1.5">
          {trashDialog?.references.references.map((reference) => {
            const checked = trashSelection.has(reference.node_id)
            return (
              <label
                key={reference.node_id}
                className="flex cursor-pointer items-start gap-3 rounded-lg border border-border px-3 py-2.5 transition-colors hover:bg-muted/50"
              >
                <Checkbox
                  checked={checked}
                  onCheckedChange={(value) => {
                    setTrashSelection((previous) => {
                      const next = new Set(previous)
                      if (value === true) next.add(reference.node_id)
                      else next.delete(reference.node_id)
                      return next
                    })
                  }}
                />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-sm font-medium">{reference.path}</span>
                  <span className="mt-0.5 block text-xs text-muted-foreground">
                    {reference.role === 'motion' ? '实况动态片段' : '原文件'}
                  </span>
                </span>
              </label>
            )
          })}
        </div>
      </Modal>

      <UploadConflictDialog pending={uploadConflict} onChoose={chooseUploadConflict} />
    </ViewShell>
  )
}

function formatTime(seconds: number) {
  if (!Number.isFinite(seconds) || seconds < 0) return '0:00'
  const total = Math.floor(seconds)
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, '0')}`
}

const BROWSER_IMAGE_MIMES = new Set([
  'image/jpeg',
  'image/jpg',
  'image/png',
  'image/webp',
  'image/gif',
  'image/avif',
  'image/svg+xml',
])

function isAcceptedMediaFile(file: File, kind: MediaKind, prefix: string) {
  if (file.type.startsWith(prefix)) return true
  const name = file.name.toLowerCase()
  if (kind === 'photo') return name.endsWith('.heic') || name.endsWith('.heif')
  if (kind === 'video') return /\.(mov|mp4|m4v|webm|mkv)$/.test(name)
  return /\.(mp3|m4a|aac|flac|wav|ogg|opus)$/.test(name)
}

function derivativeUrl(asset: MediaAsset, profile: string) {
  return `/api/v1/nodes/${asset.primary_file_id}/derivatives/${profile}`
}

function hasProfile(asset: MediaAsset, profile: string) {
  return asset.available_profiles?.includes(profile) ?? false
}

function hasLiveMotion(asset: MediaAsset) {
  return Boolean(asset.subtype) && hasProfile(asset, 'motion_preview')
}

function isPendingMedia(asset: MediaAsset) {
  return asset.processing_status === 'pending' || asset.processing_status === 'processing'
}

function isBrowserImage(asset: MediaAsset) {
  return BROWSER_IMAGE_MIMES.has(asset.mime_type.toLowerCase())
}

function imageSource(asset: MediaAsset, variant: 'thumb' | 'preview') {
  if (variant === 'thumb') {
    if (hasProfile(asset, 'thumb_md')) return derivativeUrl(asset, 'thumb_md')
    if (hasProfile(asset, 'preview_web')) return derivativeUrl(asset, 'preview_web')
  } else if (hasProfile(asset, 'preview_web')) {
    return derivativeUrl(asset, 'preview_web')
  }
  return `/api/v1/nodes/${asset.primary_file_id}/content`
}

function mediaDescription(asset: MediaAsset) {
  const parts = [formatBytes(asset.size_bytes)]
  if (asset.width && asset.height) parts.push(`${asset.width} × ${asset.height}`)
  if (hasLiveMotion(asset) && asset.motion_duration_ms) {
    parts.push(`实况照片 · ${(asset.motion_duration_ms / 1000).toFixed(1)} 秒`)
  }
  parts.push(formatDate(asset.capture_time ?? asset.created_at))
  return parts.join(' · ')
}

function PhotoCardMedia({ asset, onOpen }: { asset: MediaAsset; onOpen: () => void }) {
  const videoRef = useRef<HTMLVideoElement>(null)
  const pressTimer = useRef<number | null>(null)
  const hoverTimer = useRef<number | null>(null)
  const suppressClick = useRef(false)
  const pressedMotion = useRef(false)
  const [motionVisible, setMotionVisible] = useState(false)
  const [imageFailed, setImageFailed] = useState(false)
  const live = hasLiveMotion(asset)
  const pending = isPendingMedia(asset)
  const hasDerivative = hasProfile(asset, 'thumb_md') || hasProfile(asset, 'preview_web')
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
      aria-label={live ? `${asset.name}，按住播放实况照片` : `查看 ${asset.name}`}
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
      {showImage ? (
        <img
          src={imageSource(asset, 'thumb')}
          alt={asset.name}
          loading="lazy"
          draggable={false}
          className="size-full object-cover transition-transform duration-300 group-hover:scale-[1.02]"
          onError={() => setImageFailed(true)}
        />
      ) : (
        <div className="grid size-full place-items-center bg-[radial-gradient(circle_at_30%_20%,var(--accent),transparent_65%)] text-muted-foreground">
          <div className="flex max-w-[80%] flex-col items-center gap-1.5 text-center">
            {pending ? <Spinner className="text-primary" /> : <WarningCircle size={24} />}
            <span className="text-[11px] leading-4">
              {pending
                ? '正在生成预览'
                : asset.processing_status === 'unsupported'
                  ? '当前格式暂不支持预览'
                  : asset.processing_status === 'failed'
                    ? '预览处理失败'
                    : '暂无预览'}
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
          className="pointer-events-none absolute inset-0 size-full object-cover"
          style={{
            opacity: motionVisible ? 1 : 0,
            transform: motionVisible ? 'scale(1)' : 'scale(1.02)',
            transition: motionVisible
              ? 'opacity 300ms cubic-bezier(0.23, 1, 0.32, 1) 50ms, transform 300ms cubic-bezier(0.23, 1, 0.32, 1) 50ms'
              : 'opacity 200ms cubic-bezier(0.25, 0.46, 0.45, 0.94), transform 200ms cubic-bezier(0.25, 0.46, 0.45, 0.94)',
          }}
        />
      )}
      {pending && showImage && (
        <span className="pointer-events-none absolute right-2 top-2 inline-flex items-center gap-1 rounded-full bg-background/90 px-2 py-1 text-[10px] font-medium text-muted-foreground shadow-sm backdrop-blur">
          <Spinner className="size-3 text-primary" />
          处理中
        </span>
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
          原始格式
        </span>
      )}
    </div>
  )
}

function PhotoPreview({ asset }: { asset: MediaAsset }) {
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
                  aria-label={muted ? '开启实况声音' : '静音实况'}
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
              ? '正在生成可播放预览…'
              : asset.processing_status === 'unsupported'
                ? '当前格式暂不支持浏览器预览'
                : '预览不可用'}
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

interface DetailRow {
  label: string
  value: string
}

function MediaStage({ asset }: { asset: MediaAsset }) {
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

function MediaMetadataPanel({ asset }: { asset: MediaAsset }) {
  const [view, setView] = useState<MediaMetadataView | null>(null)
  const [loading, setLoading] = useState(true)

  useEffect(() => {
    let active = true
    let timer: number | undefined
    setLoading(true)
    async function load() {
      try {
        const result = await api.get<MediaMetadataView>(
          `/nodes/${asset.primary_file_id}/metadata`,
        )
        if (!active) return
        setView(result)
        if (result.status === 'pending') {
          timer = window.setTimeout(() => void load(), 1200)
        }
      } catch {
        if (active) setView(null)
      } finally {
        if (active) setLoading(false)
      }
    }
    void load()
    return () => {
      active = false
      if (timer !== undefined) window.clearTimeout(timer)
    }
  }, [asset.primary_file_id, asset.metadata_status, asset.processing_status])

  const metadata = view?.metadata ?? undefined
  const status = view?.status ?? asset.metadata_status
  const fileRows = mediaFileRows(asset, metadata)
  const captureRows = metadata ? mediaCaptureRows(metadata) : []
  const musicRows = metadata ? mediaMusicRows(metadata) : []
  const technicalRows = metadata ? mediaTechnicalRows(metadata, asset.asset_kind) : []
  const attributionRows = metadata ? mediaAttributionRows(metadata) : []
  const latitude = metadata?.latitude
  const longitude = metadata?.longitude
  const gpsRows: DetailRow[] = []
  if (latitude !== undefined && longitude !== undefined) {
    gpsRows.push(
      { label: '纬度', value: latitude.toFixed(6) },
      { label: '经度', value: longitude.toFixed(6) },
    )
    if (metadata?.altitude_m !== undefined) {
      gpsRows.push({
        label: '海拔',
        value: `${formatDecimal(metadata.altitude_m, 2)} 米`,
      })
    }
    if (metadata?.gps_iso6709) {
      gpsRows.push({ label: 'ISO 6709', value: metadata.gps_iso6709 })
    }
  }

  return (
    <aside className="flex min-h-0 min-w-0 flex-col overflow-hidden rounded-2xl border border-border bg-card">
      <div className="flex shrink-0 items-center justify-between gap-2 border-b border-border px-3.5 py-3">
        <div className="flex items-center gap-1.5 text-sm font-semibold">
          <Info size={16} className="text-muted-foreground" />
          元数据
        </div>
        {status !== 'unsupported' && (
          <span
            className={cn(
              'rounded-full px-2 py-0.5 text-[10px] font-medium',
              status === 'ready'
                ? 'bg-accent text-accent-foreground'
                : 'bg-muted text-muted-foreground',
            )}
          >
            {status === 'ready' ? '已解析' : status === 'failed' ? '解析失败' : '解析中'}
          </span>
        )}
      </div>

      <div className="scrollbar-subtle min-h-0 flex-1 space-y-2 overflow-y-auto overscroll-contain p-3">
        <MetadataSection title="文件" rows={fileRows} defaultOpen />

        {loading && !view ? (
          <div className="flex items-center gap-2 rounded-xl bg-muted/50 px-3 py-2.5 text-xs text-muted-foreground">
            <Spinner className="size-3.5" />
            正在加载元数据…
          </div>
        ) : status === 'pending' ? (
          <div className="flex items-center gap-2 rounded-xl bg-muted/50 px-3 py-2.5 text-xs text-muted-foreground">
            <Spinner className="size-3.5" />
            正在解析元数据…
          </div>
        ) : status === 'failed' ? (
          <div className="rounded-xl bg-muted/50 px-3 py-2.5 text-xs text-muted-foreground">
            {view?.error ?? '元数据解析失败'}
          </div>
        ) : status === 'unsupported' && !metadata ? (
          <div className="rounded-xl bg-muted/50 px-3 py-2.5 text-xs text-muted-foreground">
            该文件没有可解析的元数据
          </div>
        ) : null}

        <MetadataSection
          title="拍摄信息"
          rows={captureRows}
          defaultOpen={asset.asset_kind === 'photo'}
        />
        <MetadataSection
          title="音乐信息"
          rows={musicRows}
          defaultOpen={asset.asset_kind === 'music'}
        />
        {latitude !== undefined && longitude !== undefined && metadata && (
          <MetadataSection
            title="地理位置"
            rows={gpsRows}
            defaultOpen
            footer={
              <div className="space-y-2">
                <div className="overflow-hidden rounded-xl border border-border/70 bg-muted/40 shadow-inner">
                  <div className="h-40 w-full">
                    <OsmMap latitude={latitude} longitude={longitude} label={asset.name} />
                  </div>
                </div>
                <a
                  href={`https://www.openstreetmap.org/?mlat=${latitude}&mlon=${longitude}#map=15/${latitude}/${longitude}`}
                  target="_blank"
                  rel="noreferrer"
                  className="inline-flex text-[11px] font-medium text-primary underline-offset-4 hover:underline"
                >
                  在 OpenStreetMap 中查看大图
                </a>
              </div>
            }
          />
        )}
        <MetadataSection
          title="媒体参数"
          rows={technicalRows}
          defaultOpen={asset.asset_kind === 'video'}
        />
        <MetadataSection title="来源与版权" rows={attributionRows} />

        {metadata && (
          <details className="group overflow-hidden rounded-xl border border-border/70 bg-muted/20 open:bg-card">
            <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-3 py-2.5 text-[11px] font-semibold tracking-wide text-muted-foreground transition-colors hover:text-foreground [&::-webkit-details-marker]:hidden">
              <span>全部元数据</span>
              <span className="flex items-center gap-1.5 text-[10px] font-normal text-muted-foreground/60">
                JSON
                <CaretDown
                  size={12}
                  className="transition-transform duration-150 group-open:rotate-180"
                />
              </span>
            </summary>
            <pre className="scrollbar-subtle max-h-56 overflow-auto border-t border-border/50 p-3 text-[10px] leading-relaxed text-muted-foreground">
              {JSON.stringify(metadata, null, 2)}
            </pre>
          </details>
        )}

        {view?.extracted_at && (
          <p className="text-[10px] text-muted-foreground/80">
            解析于 {formatDate(view.extracted_at)}
          </p>
        )}
      </div>
    </aside>
  )
}

function MetadataSection({
  title,
  rows,
  defaultOpen = false,
  footer,
}: {
  title: string
  rows: DetailRow[]
  defaultOpen?: boolean
  footer?: ReactNode
}) {
  const [open, setOpen] = useState(defaultOpen)
  if (rows.length === 0) return null

  return (
    <details
      open={open}
      onToggle={(event) => setOpen(event.currentTarget.open)}
      className="group overflow-hidden rounded-xl border border-border/70 bg-muted/20 open:bg-card"
    >
      <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-3 py-2.5 text-[11px] font-semibold tracking-wide text-muted-foreground transition-colors hover:text-foreground [&::-webkit-details-marker]:hidden">
        <span>{title}</span>
        <span className="flex items-center gap-1.5">
          <span className="text-[10px] font-normal tabular-nums text-muted-foreground/60">
            {rows.length}
          </span>
          <CaretDown
            size={12}
            className="transition-transform duration-150 group-open:rotate-180"
          />
        </span>
      </summary>
      <dl className="space-y-2 border-t border-border/50 px-3 py-2.5">
        {rows.map((row) => (
          <div
            key={row.label}
            className="grid grid-cols-[72px_minmax(0,1fr)] items-start gap-3 text-xs"
          >
            <dt className="shrink-0 text-muted-foreground">{row.label}</dt>
            <dd className="min-w-0 break-words font-medium text-foreground/90">{row.value}</dd>
          </div>
        ))}
      </dl>
      {footer && <div className="border-t border-border/50 px-3 py-2">{footer}</div>}
    </details>
  )
}

function mediaStageFacts(asset: MediaAsset) {
  const facts: string[] = []
  const width = asset.metadata?.width ?? asset.width
  const height = asset.metadata?.height ?? asset.height
  if (width && height) facts.push(`${width} × ${height}`)
  const duration =
    asset.metadata?.duration_ms ??
    (hasLiveMotion(asset) ? asset.motion_duration_ms ?? undefined : undefined)
  if (duration) facts.push(formatDuration(duration))
  return facts
}

function mediaContainerType(asset: MediaAsset) {
  const subtype =
    asset.mime_type.split('/')[1]?.split('+')[0]?.split(';')[0]?.toLowerCase() ?? ''
  const labels: Record<string, string> = {
    jpeg: 'JPEG',
    jpg: 'JPEG',
    png: 'PNG',
    webp: 'WEBP',
    heic: 'HEIC',
    heif: 'HEIF',
    avif: 'AVIF',
    quicktime: 'MOV',
    mp4: 'MP4',
    webm: 'WEBM',
    'x-matroska': 'MKV',
    mpeg: 'MP3',
    wav: 'WAV',
    'x-wav': 'WAV',
    flac: 'FLAC',
    ogg: 'OGG',
  }
  const codec = labels[subtype] ?? subtype.toUpperCase()
  const kind =
    asset.asset_kind === 'photo'
      ? '图像'
      : asset.asset_kind === 'video'
        ? '视频'
        : '音频'
  return `${codec || asset.mime_type} ${kind}`
}

function mediaFileRows(asset: MediaAsset, metadata?: MediaMetadata): DetailRow[] {
  const rows: DetailRow[] = [
    { label: '大小', value: formatBytes(asset.size_bytes) },
    { label: '类型', value: asset.mime_type },
  ]
  const width = metadata?.width ?? asset.width ?? asset.metadata?.width
  const height = metadata?.height ?? asset.height ?? asset.metadata?.height
  if (width && height) rows.push({ label: '尺寸', value: `${width} × ${height}` })
  const duration =
    metadata?.duration_ms ??
    asset.metadata?.duration_ms ??
    (hasLiveMotion(asset) ? asset.motion_duration_ms ?? undefined : undefined)
  if (duration) rows.push({ label: '时长', value: formatDuration(duration) })
  const bitrate = metadata?.bitrate ?? asset.metadata?.bitrate
  if (bitrate) rows.push({ label: '码率', value: formatBitrate(bitrate) })
  const format = metadata?.format_long_name ?? metadata?.format ?? asset.metadata?.format
  if (format) rows.push({ label: '格式', value: format })
  rows.push({ label: '上传时间', value: formatDate(asset.created_at) })
  return rows
}

function mediaCaptureRows(metadata: MediaMetadata): DetailRow[] {
  const rows: DetailRow[] = []
  const capturedAt = metadata.captured_at_local
    ? `${metadata.captured_at_local}${metadata.timezone ? ` ${metadata.timezone}` : ''}`
    : metadata.captured_at
      ? formatDate(metadata.captured_at)
      : undefined
  if (capturedAt) rows.push({ label: '拍摄时间', value: capturedAt })
  const camera = [metadata.make, metadata.model].filter(Boolean).join(' ')
  if (camera) rows.push({ label: '相机', value: camera })
  const lens = [metadata.lens_make, metadata.lens_model].filter(Boolean).join(' ')
  if (lens) rows.push({ label: '镜头', value: lens })
  if (metadata.exposure_time_text) {
    rows.push({ label: '快门', value: metadata.exposure_time_text })
  }
  if (metadata.f_number !== undefined) {
    rows.push({ label: '光圈', value: `f/${formatDecimal(metadata.f_number, 1)}` })
  }
  if (metadata.iso !== undefined) rows.push({ label: 'ISO', value: String(metadata.iso) })
  if (metadata.focal_length_mm !== undefined) {
    rows.push({
      label: '焦距',
      value: `${formatDecimal(metadata.focal_length_mm, 1)} mm`,
    })
  }
  if (metadata.focal_length_35mm !== undefined) {
    rows.push({ label: '等效焦距', value: `${metadata.focal_length_35mm} mm` })
  }
  if (metadata.exposure_bias_ev !== undefined) {
    const value = metadata.exposure_bias_ev
    rows.push({
      label: '曝光补偿',
      value: `${value > 0 ? '+' : ''}${formatDecimal(value, 2)} EV`,
    })
  }
  if (metadata.exposure_program) rows.push({ label: '曝光模式', value: metadata.exposure_program })
  if (metadata.metering_mode) rows.push({ label: '测光', value: metadata.metering_mode })
  if (metadata.white_balance) rows.push({ label: '白平衡', value: metadata.white_balance })
  if (metadata.flash) rows.push({ label: '闪光灯', value: metadata.flash })
  return rows
}

function mediaAttributionRows(metadata: MediaMetadata): DetailRow[] {
  const rows: DetailRow[] = []
  if (metadata.creator) rows.push({ label: '创作者', value: metadata.creator })
  if (metadata.copyright) rows.push({ label: '版权', value: metadata.copyright })
  if (metadata.software) rows.push({ label: '软件', value: metadata.software })
  if (metadata.description) rows.push({ label: '描述', value: metadata.description })
  return rows
}

function mediaMusicRows(metadata: MediaMetadata): DetailRow[] {
  const rows: DetailRow[] = []
  if (metadata.title) rows.push({ label: '标题', value: metadata.title })
  if (metadata.artist) rows.push({ label: '艺术家', value: metadata.artist })
  if (metadata.album) rows.push({ label: '专辑', value: metadata.album })
  if (metadata.album_artist) rows.push({ label: '专辑艺术家', value: metadata.album_artist })
  if (metadata.composer) rows.push({ label: '作曲', value: metadata.composer })
  if (metadata.genre) rows.push({ label: '流派', value: metadata.genre })
  if (metadata.track_number !== undefined) {
    rows.push({ label: '音轨', value: String(metadata.track_number) })
  }
  if (metadata.disc_number !== undefined) {
    rows.push({ label: '碟片', value: String(metadata.disc_number) })
  }
  return rows
}

function mediaTechnicalRows(
  metadata: MediaMetadata,
  kind: MediaAsset['asset_kind'],
): DetailRow[] {
  const rows: DetailRow[] = []
  if (metadata.video_codec || metadata.video_codec_long) {
    const codec = [metadata.video_codec, metadata.profile].filter(Boolean).join(' · ')
    rows.push({
      label: kind === 'photo' ? '图像编码' : '视频编码',
      value: codec || metadata.video_codec_long || '',
    })
  }
  if (kind === 'video' && metadata.video_bitrate) {
    rows.push({ label: '视频码率', value: formatBitrate(metadata.video_bitrate) })
  }
  if (kind === 'video' && metadata.frame_rate !== undefined) {
    rows.push({ label: '帧率', value: `${formatDecimal(metadata.frame_rate, 2)} fps` })
  }
  if (metadata.audio_codec || metadata.audio_codec_long) {
    rows.push({
      label: '音频编码',
      value: metadata.audio_codec_long ?? metadata.audio_codec ?? '',
    })
  }
  if (metadata.audio_bitrate) {
    rows.push({ label: '音频码率', value: formatBitrate(metadata.audio_bitrate) })
  }
  if (metadata.sample_rate !== undefined) {
    rows.push({
      label: '采样率',
      value: `${formatDecimal(metadata.sample_rate / 1000, 1)} kHz`,
    })
  }
  if (metadata.channels !== undefined) {
    rows.push({
      label: '声道',
      value: `${metadata.channels}${metadata.channel_layout ? ` · ${metadata.channel_layout}` : ''}`,
    })
  }
  const color = [metadata.color_space, metadata.color_transfer, metadata.color_primaries]
    .filter(Boolean)
    .filter((value, index, values) => values.indexOf(value) === index)
    .join(' / ')
  if (color) rows.push({ label: '色彩', value: color })
  if (metadata.pixel_format) rows.push({ label: '像素格式', value: metadata.pixel_format })
  if (metadata.rotation) rows.push({ label: '旋转', value: `${metadata.rotation}°` })
  return rows.filter((row) => row.value)
}

function formatDuration(milliseconds: number) {
  const seconds = Math.max(0, milliseconds / 1000)
  if (seconds >= 60) return formatTime(seconds)
  return `${formatDecimal(seconds, 1)} 秒`
}

function formatBitrate(bitsPerSecond: number) {
  if (bitsPerSecond >= 1_000_000) {
    return `${formatDecimal(bitsPerSecond / 1_000_000, 2)} Mbps`
  }
  if (bitsPerSecond >= 1_000) {
    return `${formatDecimal(bitsPerSecond / 1_000, 1)} Kbps`
  }
  return `${bitsPerSecond} bps`
}

function formatDecimal(value: number, digits: number) {
  return value.toFixed(digits).replace(/\.?0+$/, '')
}
