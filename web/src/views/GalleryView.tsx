import {
  Copy,
  FolderOpen,
  FolderPlus,
  Plus,
  ShareNetwork,
  UploadSimple,
  X,
} from '@phosphor-icons/react'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { api } from '@/api'
import { EmptyState } from '@/components/EmptyState'
import { Modal } from '@/components/Modal'
import { MediaTimeline, type TimelinePeriod } from '@/components/MediaTimeline'
import { UploadStatus } from '@/components/UploadStatus'
import { Surface, ToolbarActions, ToolbarCard, ToolbarRow, ViewShell } from '@/components/Workspace'
import { CollectionSidebar } from '@/components/gallery/CollectionSidebar'
import {
  CreateCollectionModal,
  MediaPreviewModal,
  TrashModal,
} from '@/components/gallery/GalleryModals'
import { MediaGrid } from '@/components/gallery/MediaGrid'
import { MusicLibrary } from '@/components/gallery/MusicLibrary'
import { Button } from '@/components/ui/button'
import { Field, FieldLabel } from '@/components/ui/field'
import { Input } from '@/components/ui/input'
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Spinner } from '@/components/ui/spinner'
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Skeleton } from '@/components/ui/skeleton'
import { t } from '@/i18n'
import { mediaPage, type MediaPage } from '@/lib/gallery/api'
import { MEDIA_CONFIG, type MediaKind } from '@/lib/gallery/config'
import { isAcceptedMediaFile } from '@/lib/gallery/media'
import { useServerEvents } from '@/lib/server-events'
import { uploadDropHandlers } from '@/lib/upload-drop'
import { useFileUploader } from '@/lib/use-file-uploader'
import { useMediaGrid } from '@/lib/use-media-grid'
import { cn } from '@/lib/utils'
import type { AccessLink, AssetReferences, Collection, MediaAsset } from '@/types'
import { errorMessage, uploadSuccessMessage } from '@/utils'

interface GalleryViewProps {
  ownerId: string
  notify: (message: string, tone?: 'success' | 'error') => void
  kind: MediaKind
}

type GalleryFilter = 'all' | 'favorite' | 'archived'

function toDateTimeLocal(iso: string | null) {
  if (!iso) return ''
  const date = new Date(iso)
  if (Number.isNaN(date.getTime())) return ''
  const pad = (value: number) => String(value).padStart(2, '0')
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`
}

export function GalleryView({ ownerId, notify, kind }: GalleryViewProps) {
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
  const [creating, setCreating] = useState(false)
  const [mediaFilter, setMediaFilter] = useState<GalleryFilter>('all')
  const [editingCollection, setEditingCollection] = useState<Collection | null>(null)
  const [deletingCollection, setDeletingCollection] = useState<Collection | null>(null)
  const [sharingCollection, setSharingCollection] = useState<Collection | null>(null)
  const [sharePassword, setSharePassword] = useState('')
  const [shareHours, setShareHours] = useState('24')
  const [createdShareLink, setCreatedShareLink] = useState<AccessLink | null>(null)
  const [shareBusy, setShareBusy] = useState(false)
  const [captureTarget, setCaptureTarget] = useState<MediaAsset | null>(null)
  const [captureValue, setCaptureValue] = useState('')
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
  const audioRef = useRef<HTMLAudioElement>(null)
  const loadedScope = useRef<string | null>(null)
  const loadedWindow = useRef<{ count: number; lastId?: string }>({ count: 0 })
  const pageRequest = useRef(0)
  const refreshing = useRef(false)
  const refreshPending = useRef(false)
  const grid = useRef<HTMLDivElement>(null)
  const scope = JSON.stringify([kind, activeCollection, period?.from, period?.to, mediaFilter])
  const pageFilter = mediaFilter === 'archived'
    ? { archived: true }
    : mediaFilter === 'favorite'
      ? { favorite: true }
      : undefined
  const virtual = useMediaGrid(grid, loading || kind === 'music' ? 0 : media.length, scope)
  const moreButton = useRef<HTMLButtonElement>(null)
  const loadNext = useRef(loadMore)
  loadNext.current = loadMore
  const uploader = useFileUploader({
    ownerId,
    parentId: null,
    validateFile: (file) => (
      isAcceptedMediaFile(file, kind, config.mimePrefix) ? null : config.invalidType
    ),
    onUploaded: (file, result) => {
      if (!result) {
        notify(t('gallery.skipped', [file.name]))
        return
      }
      notify(uploadSuccessMessage(result, `${result.node.name} ${config.uploadDone}`))
    },
    onError: (file, cause) => {
      notify(`${file.name} ${errorMessage(cause)}`, 'error')
    },
    onFinished: () => setReload((value) => value + 1),
  })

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
    setMediaFilter('all')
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
      let page = await mediaPage(kind, period, undefined, pageFilter)
      const items = [...page.items]
      const ids = new Set(items.map((item) => item.id))
      while (active && page.next_cursor && items.length < target) {
        page = await mediaPage(kind, period, page.next_cursor, pageFilter)
        for (const item of page.items) {
          if (!ids.has(item.id)) items.push(item)
          ids.add(item.id)
        }
      }
      if (active && page.next_cursor && lastId && !ids.has(lastId)) {
        page = await mediaPage(kind, period, page.next_cursor, pageFilter)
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

  async function saveCollection() {
    if (!collectionName.trim()) return
    try {
      if (editingCollection) {
        await api.patch<Collection>(`/collections/${editingCollection.id}`, {
          name: collectionName.trim(),
          description: description.trim(),
        })
        setEditingCollection(null)
        setCollectionName('')
        setDescription('')
        setReload((value) => value + 1)
        notify(t('gallery.collectionUpdated'))
        return
      }
      const collection = await api.post<Collection>('/collections', {
        name: collectionName.trim(),
        description: description.trim(),
      })
      setCreating(false)
      setCollectionName('')
      setDescription('')
      selectCollection(collection.id)
      setReload((value) => value + 1)
      notify(t('gallery.collectionCreated'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  function openEditCollection(collection: Collection) {
    setEditingCollection(collection)
    setCollectionName(collection.name)
    setDescription(collection.description)
  }

  function closeCollectionModal() {
    setCreating(false)
    setEditingCollection(null)
    setCollectionName('')
    setDescription('')
  }

  function openCollectionShare(collection: Collection) {
    setSharingCollection(collection)
    setSharePassword('')
    setShareHours('24')
    setCreatedShareLink(null)
  }

  function closeCollectionShare() {
    setSharingCollection(null)
    setSharePassword('')
    setShareHours('24')
    setCreatedShareLink(null)
  }

  async function createCollectionShare() {
    if (!sharingCollection) return
    setShareBusy(true)
    try {
      const link = await api.post<AccessLink>('/shares', {
        collection_id: sharingCollection.id,
        password: sharePassword || null,
        expires_at: shareHours === 'never'
          ? null
          : new Date(Date.now() + Number(shareHours) * 3600_000).toISOString(),
        max_views: null,
        max_downloads: null,
        permissions: ['preview', 'download'],
      })
      setCreatedShareLink(link)
      notify(t('files.shareLinkCreated'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setShareBusy(false)
    }
  }

  async function deleteCollection() {
    if (!deletingCollection) return
    try {
      await api.delete(`/collections/${deletingCollection.id}`)
      if (activeCollection === deletingCollection.id) setActiveCollection(null)
      setDeletingCollection(null)
      setReload((value) => value + 1)
      notify(t('gallery.collectionDeleted'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function setCollectionCover(asset: MediaAsset) {
    if (!activeCollection) return
    try {
      await api.patch<Collection>(`/collections/${activeCollection}`, {
        cover_asset_id: asset.id,
      })
      setReload((value) => value + 1)
      notify(t('gallery.updated'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function toggleFavorite(asset: MediaAsset) {
    try {
      await api.patch(`/media/${encodeURIComponent(asset.id)}`, {
        favorite: !asset.favorite,
      })
      const nextFavorite = !asset.favorite
      setMedia((current) => (
        mediaFilter === 'favorite' && !nextFavorite
          ? current.filter((item) => item.id !== asset.id)
          : current.map((item) => (
              item.id === asset.id ? { ...item, favorite: nextFavorite } : item
            ))
      ))
      setPreview((current) => (
        current?.id === asset.id ? { ...current, favorite: nextFavorite } : current
      ))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function toggleArchive(asset: MediaAsset) {
    try {
      await api.patch(`/media/${encodeURIComponent(asset.id)}`, {
        archived: !asset.archived,
      })
      setReload((value) => value + 1)
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  function openCaptureTime(asset: MediaAsset) {
    setCaptureTarget(asset)
    setCaptureValue(toDateTimeLocal(asset.capture_time ?? asset.created_at))
  }

  async function saveCaptureTime(reset: boolean) {
    if (!captureTarget) return
    try {
      if (!reset && Number.isNaN(new Date(captureValue).getTime())) {
        notify(t('gallery.captureTimeDescription'), 'error')
        return
      }
      const body = reset
        ? { reset_capture_time: true }
        : { capture_time: new Date(captureValue).toISOString() }
      await api.patch(`/media/${encodeURIComponent(captureTarget.id)}`, body)
      setCaptureTarget(null)
      setReload((value) => value + 1)
      notify(t('gallery.captureTimeUpdated'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function addSelected(collectionId: string) {
    const ids = [...selected]
    if (!ids.length) {
      notify(t('gallery.selectPhotosBeforeAddingThemToACollection'), 'error')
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
    notify(t('gallery.addedItemsToTheCollection', [ids.length]))
  }

  async function removeItem(assetId: string) {
    if (!activeCollection) return
    try {
      await api.delete(`/collections/${activeCollection}/assets/${encodeURIComponent(assetId)}`)
      setReload((value) => value + 1)
      notify(t('gallery.removedFromTheCollectionOriginalFilesAreUnchanged'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function loadMore() {
    if (!nextCursor || loadingMore || refreshing.current) return
    const request = ++pageRequest.current
    setLoadingMore(true)
    try {
      const result = await mediaPage(kind, period, nextCursor, pageFilter)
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
        notify(result?.message ?? t('gallery.failedToMoveToTrash'), 'error')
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
      notify(t('gallery.movedToTrash'))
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

  function toggleTrashSelection(nodeId: string, checked: boolean) {
    setTrashSelection((previous) => {
      const next = new Set(previous)
      if (checked) next.add(nodeId)
      else next.delete(nodeId)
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

  const activeCollectionItem = collections.find((item) => item.id === activeCollection)
  const activeName = activeCollectionItem?.name
  const showAside = config.supportsCollections && kind === 'photo'
  const uploadDrop = uploadDropHandlers((files) => void uploader.uploadFiles(files))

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
                <span className="hidden sm:inline">{t('files.selected', [selected.size])}</span>
              </Button>
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button variant="outline" size="sm">
                    <FolderPlus data-icon="inline-start" />
                    {[' ', t('gallery.addToCollection'), ' ']}</Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-48">
                  <DropdownMenuLabel>{t('gallery.chooseCollection')}</DropdownMenuLabel>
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
                      <DropdownMenuItem disabled>{t('gallery.noCollectionsYet')}</DropdownMenuItem>
                    )}
                  </DropdownMenuGroup>
                </DropdownMenuContent>
              </DropdownMenu>
            </>
          )}
          {showAside && (
            <Button variant="ghost" size="sm" onClick={() => setCreating(true)}>
              <Plus data-icon="inline-start" />
              <span className="hidden md:inline">{t('gallery.newCollection')}</span>
            </Button>
          )}
          <Button size="sm" onClick={() => uploader.openPicker()} {...uploadDrop}>
            <UploadSimple data-icon="inline-start" />
            <span className="hidden sm:inline">{config.uploadLabel}</span>
          </Button>
          <input
            ref={uploader.inputRef}
            type="file"
            accept={config.accept}
            multiple
            hidden
            onChange={(event) => uploader.acceptFiles(event.target.files)}
          />
        </ToolbarActions>
      </ToolbarRow>

      <Surface>
        <UploadStatus
          uploader={uploader}
          uploadLabel={(name) => `${config.uploadBusy} ${name}`}
        />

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
          <MusicLibrary
            media={media}
            emptyTitle={config.emptyTitle}
            emptyDescription={config.emptyDescription}
            emptyAction={(
              <Button size="sm" onClick={() => uploader.openPicker()} {...uploadDrop}>
                <UploadSimple data-icon="inline-start" />
                {config.uploadLabel}
              </Button>
            )}
            playing={playing}
            isPlaying={isPlaying}
            currentTime={currentTime}
            duration={duration}
            audioRef={audioRef}
            onPlay={playTrack}
            onTogglePlay={() => setIsPlaying((value) => !value)}
            onSeek={(seconds) => setCurrentTime(seconds)}
            onLoadedMetadata={(seconds) => setDuration(seconds || 0)}
            onTimeUpdate={(seconds) => setCurrentTime(seconds)}
            onEnded={() => {
              setIsPlaying(false)
              setCurrentTime(0)
            }}
            onPreview={setPreview}
            onOpenTrash={(asset) => void openTrash(asset)}
          />
        ) : (
          <div
            className={cn(
              'grid min-h-0 flex-1 grid-cols-1',
              showAside && 'md:grid-cols-[220px_minmax(0,1fr)]',
            )}
          >
            {showAside && (
              <CollectionSidebar
                collections={collections}
                activeCollection={activeCollection}
                onSelect={selectCollection}
                onEdit={openEditCollection}
                onShare={openCollectionShare}
                onDelete={(collection) => setDeletingCollection(collection)}
              />
            )}

            <div className="flex min-h-0 min-w-0 flex-1 flex-col">
              <div className="flex h-11 shrink-0 items-center justify-between border-b border-border px-4">
                <h2 className="truncate text-sm font-medium">
                  {showAside ? (activeName ?? t('gallery.allPhotos')) : t('gallery.all', [config.title])}
                </h2>
                <div className="flex shrink-0 items-center gap-2">
                  {activeCollectionItem && (
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => openCollectionShare(activeCollectionItem)}
                    >
                      <ShareNetwork data-icon="inline-start" />
                      <span className="hidden sm:inline">{t('gallery.shareCollection')}</span>
                    </Button>
                  )}
                  {!activeCollection && (
                    <ToggleGroup
                      type="single"
                      variant="outline"
                      size="sm"
                      value={mediaFilter}
                      onValueChange={(value) => {
                        if (value) setMediaFilter(value as GalleryFilter)
                      }}
                    >
                      <ToggleGroupItem value="all">{t('gallery.allItems')}</ToggleGroupItem>
                      <ToggleGroupItem value="favorite">{t('gallery.favorites')}</ToggleGroupItem>
                      <ToggleGroupItem value="archived">{t('gallery.archived')}</ToggleGroupItem>
                    </ToggleGroup>
                  )}
                  {!activeCollection && mediaFilter === 'all' && (
                    <MediaTimeline kind={kind} value={period} onChange={setPeriod} revision={reload} />
                  )}
                  <span className="hidden text-xs tabular-nums text-muted-foreground sm:inline">
                    {t('files.items', [hasMore ? `${media.length}+` : media.length])}</span>
                </div>
              </div>

              <div ref={grid} className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto p-3 sm:p-4 [overflow-anchor:none]">
                {media.length === 0 ? (
                  <EmptyState
                    icon={showAside && activeCollection ? FolderOpen : KindIcon}
                    title={
                      showAside && activeCollection
                        ? t('gallery.thisCollectionIsEmpty')
                        : mediaFilter === 'favorite'
                          ? t('gallery.noFavoritesYet')
                          : mediaFilter === 'archived'
                            ? t('gallery.noArchivedItems')
                            : config.emptyTitle
                    }
                    description={
                      showAside && activeCollection
                        ? t('gallery.selectItemsInAllPhotosThenUseAddToCollectionToOrganizeThemHere')
                        : mediaFilter === 'favorite'
                          ? t('gallery.favoritesEmptyDescription')
                          : mediaFilter === 'archived'
                            ? t('gallery.archivedEmptyDescription')
                            : config.emptyDescription
                    }
                    action={showAside && activeCollection ? (
                      <Button variant="outline" size="sm" onClick={() => selectCollection(null)}>
                        {[' ', t('gallery.viewAllPhotos'), ' ']}</Button>
                    ) : (
                      <Button size="sm" onClick={() => uploader.openPicker()} {...uploadDrop}>
                        <UploadSimple data-icon="inline-start" />
                        {config.uploadLabel}
                      </Button>
                    )}
                  />
                ) : (
                  <MediaGrid
                    media={media}
                    kind={kind}
                    showAside={showAside}
                    activeCollection={activeCollection}
                    selected={selected}
                    virtual={virtual}
                    moreButton={moreButton}
                    hasMore={!activeCollection && hasMore}
                    loadingMore={loadingMore}
                    onToggleSelected={toggleSelected}
                    onPreview={setPreview}
                    onOpenTrash={(asset) => void openTrash(asset)}
                    onRemoveItem={(assetId) => void removeItem(assetId)}
                    onToggleFavorite={(asset) => void toggleFavorite(asset)}
                    onToggleArchive={(asset) => void toggleArchive(asset)}
                    onEditCaptureTime={openCaptureTime}
                    onSetCover={(asset) => void setCollectionCover(asset)}
                    onLoadMore={() => void loadMore()}
                  />
                )}
              </div>
            </div>
          </div>
        )}
      </Surface>

      <Modal
        open={Boolean(sharingCollection)}
        title={createdShareLink
          ? t('files.shareLinkReady')
          : t('gallery.shareCollection')}
        description={createdShareLink
          ? t('files.theLinkPasswordIsNeverIncludedInTheUrlVisitorsReceiveShortLived')
          : sharingCollection?.name}
        onClose={closeCollectionShare}
        footer={createdShareLink ? (
          <Button onClick={closeCollectionShare}>{t('files.done')}</Button>
        ) : (
          <>
            <Button variant="ghost" onClick={closeCollectionShare}>
              {t('files.cancel')}
            </Button>
            <Button onClick={() => void createCollectionShare()} disabled={shareBusy}>
              {shareBusy && <Spinner data-icon="inline-start" />}
              {t('files.createLink')}
            </Button>
          </>
        )}
      >
        {createdShareLink ? (
          <Field>
            <FieldLabel htmlFor="collection-share-url">{t('files.accessLink')}</FieldLabel>
            <div className="flex items-center gap-2">
              <Input
                id="collection-share-url"
                readOnly
                value={`${window.location.origin}/s/${createdShareLink.token}`}
                className="font-mono text-xs"
              />
              <Button
                variant="outline"
                onClick={() => {
                  void navigator.clipboard.writeText(
                    `${window.location.origin}/s/${createdShareLink.token}`,
                  )
                  notify(t('files.linkCopied'))
                }}
              >
                <Copy data-icon="inline-start" />
                {t('files.copy')}
              </Button>
            </div>
          </Field>
        ) : (
          <div className="flex flex-col gap-4">
            <Field>
              <FieldLabel htmlFor="collection-share-password">
                {t('files.accessPasswordOptional')}
              </FieldLabel>
              <Input
                id="collection-share-password"
                type="password"
                value={sharePassword}
                onChange={(event) => setSharePassword(event.target.value)}
                placeholder={t('files.leaveBlankForNoPassword')}
              />
            </Field>
            <Field>
              <FieldLabel htmlFor="collection-share-duration">{t('files.expires')}</FieldLabel>
              <Select value={shareHours} onValueChange={setShareHours}>
                <SelectTrigger id="collection-share-duration" className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectGroup>
                    <SelectItem value="1">{t('files.n1Hour')}</SelectItem>
                    <SelectItem value="24">{t('files.n24Hours')}</SelectItem>
                    <SelectItem value="168">{t('files.n7Days')}</SelectItem>
                    <SelectItem value="never">{t('files.doesNotExpire')}</SelectItem>
                  </SelectGroup>
                </SelectContent>
              </Select>
            </Field>
          </div>
        )}
      </Modal>

      <CreateCollectionModal
        open={creating || Boolean(editingCollection)}
        name={collectionName}
        description={description}
        onNameChange={setCollectionName}
        onDescriptionChange={setDescription}
        onClose={closeCollectionModal}
        onCreate={() => void saveCollection()}
        title={editingCollection ? t('gallery.editCollection') : undefined}
        submitLabel={editingCollection ? t('files.save') : undefined}
      />

      <MediaPreviewModal
        preview={preview}
        onClose={() => setPreview(null)}
        onToggleFavorite={(asset) => void toggleFavorite(asset)}
        onToggleArchive={(asset) => void toggleArchive(asset)}
        onEditCaptureTime={openCaptureTime}
      />

      <Modal
        open={Boolean(deletingCollection)}
        title={t('gallery.deleteCollectionConfirmTitle')}
        description={t('gallery.deleteCollectionConfirmDescription')}
        onClose={() => setDeletingCollection(null)}
        footer={(
          <>
            <Button variant="ghost" onClick={() => setDeletingCollection(null)}>
              {t('gallery.cancel')}
            </Button>
            <Button variant="destructive" onClick={() => void deleteCollection()}>
              {t('gallery.deleteCollection')}
            </Button>
          </>
        )}
      >
        <p className="truncate text-sm font-medium">{deletingCollection?.name}</p>
      </Modal>

      <Modal
        open={Boolean(captureTarget)}
        title={t('gallery.editCaptureTime')}
        description={t('gallery.captureTimeDescription')}
        onClose={() => setCaptureTarget(null)}
        footer={(
          <>
            <Button
              variant="ghost"
              onClick={() => void saveCaptureTime(true)}
            >
              {t('gallery.resetToParsed')}
            </Button>
            <Button variant="ghost" onClick={() => setCaptureTarget(null)}>
              {t('gallery.cancel')}
            </Button>
            <Button onClick={() => void saveCaptureTime(false)} disabled={!captureValue}>
              {t('files.save')}
            </Button>
          </>
        )}
      >
        <Field>
          <FieldLabel htmlFor="capture-time">{t('gallery.captureTime')}</FieldLabel>
          <Input
            id="capture-time"
            type="datetime-local"
            value={captureValue}
            onChange={(event) => setCaptureValue(event.target.value)}
          />
        </Field>
      </Modal>

      <TrashModal
        target={trashDialog}
        selection={trashSelection}
        busy={trashBusy}
        onToggle={toggleTrashSelection}
        onClose={() => setTrashDialog(null)}
        onConfirm={() => void confirmTrash()}
      />
    </ViewShell>
  )
}
