import {
  ArrowLeft,
  CaretRight,
  CheckCircle,
  Copy,
  DotsThree,
  DownloadSimple,
  Eye,
  FolderOpen,
  FolderPlus,
  ListBullets,
  MagnifyingGlass,
  PencilSimple,
  ShareFat,
  SquaresFour,
  Trash,
  UploadSimple,
  WarningCircle,
} from '@phosphor-icons/react'
import { useEffect, useRef, useState } from 'react'
import { api, ApiError, uploadFile } from '@/api'
import { DocumentPreview } from '@/components/DocumentPreview'
import { EmptyState } from '@/components/EmptyState'
import { NodeFileIcon } from '@/components/FileIcon'
import { IconAction } from '@/components/IconAction'
import { Modal } from '@/components/Modal'
import {
  UploadConflictDialog,
  useUploadConflictResolver,
} from '@/components/UploadConflictDialog'
import { Surface, ToolbarActions, ToolbarCard, ToolbarRow, ViewShell } from '@/components/Workspace'
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert'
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
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field'
import { Input } from '@/components/ui/input'
import { Progress } from '@/components/ui/progress'
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Skeleton } from '@/components/ui/skeleton'
import { Spinner } from '@/components/ui/spinner'
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group'
import { inferDocumentFormat, isTextPreviewable } from '@/lib/document-preview'
import { uploadDropHandlers } from '@/lib/upload-drop'
import { useServerEvents } from '@/lib/server-events'
import { cn } from '@/lib/utils'
import { t } from '@/i18n'
import type { AccessLink, Node } from '@/types'
import {
  errorMessage,
  formatBytes,
  formatDate,
  relativeTime,
  uploadSuccessMessage,
} from '@/utils'

interface FilesViewProps {
  folderId: string | null
  onNavigateFolder: (id: string | null, replace?: boolean) => void
  notify: (message: string, tone?: 'success' | 'error') => void
}

interface Crumb {
  id: string | null
  name: string
}

type FilesViewMode = 'list' | 'grid'
type FilesSort = 'name' | 'updated_at' | 'size'

const FILES_VIEW_MODE_KEY = 'rdrive-files-view-mode'

function readFilesViewMode(): FilesViewMode {
  if (typeof window === 'undefined') return 'list'
  try {
    return window.localStorage.getItem(FILES_VIEW_MODE_KEY) === 'grid' ? 'grid' : 'list'
  } catch {
    return 'list'
  }
}

const rootCrumb: Crumb = { id: null, name: '我的空间' }

export function FilesView({ folderId, onNavigateFolder, notify }: FilesViewProps) {
  const [crumbs, setCrumbs] = useState<Crumb[]>([rootCrumb])
  const [items, setItems] = useState<Node[]>([])
  const [loading, setLoading] = useState(true)
  const [search, setSearch] = useState('')
  const [viewMode, setViewMode] = useState<FilesViewMode>(readFilesViewMode)
  const [sort, setSort] = useState<FilesSort>('name')
  const [nextCursor, setNextCursor] = useState<string | null>(null)
  const [hasMore, setHasMore] = useState(false)
  const [loadingMore, setLoadingMore] = useState(false)
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [uploading, setUploading] = useState('')
  const [uploadProgress, setUploadProgress] = useState(0)
  const [newFolderOpen, setNewFolderOpen] = useState(false)
  const [newFolderName, setNewFolderName] = useState('')
  const [renameTarget, setRenameTarget] = useState<Node | null>(null)
  const [renameValue, setRenameValue] = useState('')
  const [shareTarget, setShareTarget] = useState<Node | null>(null)
  const [sharePassword, setSharePassword] = useState('')
  const [shareHours, setShareHours] = useState('24')
  const [shareLimit, setShareLimit] = useState('')
  const [createdLink, setCreatedLink] = useState<AccessLink | null>(null)
  const [previewTarget, setPreviewTarget] = useState<Node | null>(null)
  const [previewContent, setPreviewContent] = useState('')
  const [previewLoading, setPreviewLoading] = useState(false)
  const [previewError, setPreviewError] = useState('')
  const [busy, setBusy] = useState(false)
  const [reload, setReload] = useState(0)
  const uploadInput = useRef<HTMLInputElement>(null)
  const previewRequest = useRef(0)
  const {
    pending: uploadConflict,
    resolveConflict,
    choose: chooseUploadConflict,
  } = useUploadConflictResolver()
  const current = crumbs[crumbs.length - 1]

  useServerEvents(['node'], (event) => {
    if (event.payload.space === 'private') return
    setReload((value) => value + 1)
  })

  useEffect(() => {
    if (current.id === folderId) return
    let cancelled = false
    const existing = crumbs.findIndex((crumb) => crumb.id === folderId)
    setSearch('')
    setItems([])
    setSelected(new Set())
    setLoading(true)
    if (existing !== -1) {
      setCrumbs(crumbs.slice(0, existing + 1))
      return
    }
    async function restoreCrumbs() {
      try {
        const path: Crumb[] = []
        const visited = new Set<string>()
        let id = folderId
        while (id && !cancelled) {
          if (visited.has(id)) throw new Error('文件夹路径无效')
          visited.add(id)
          const node = await api.get<Node>(`/nodes/${encodeURIComponent(id)}`)
          if (node.kind !== 'folder') throw new Error('该路径不是文件夹')
          path.push({ id: node.id, name: node.name })
          id = node.parent_id
        }
        if (!cancelled) setCrumbs([rootCrumb, ...path.reverse()])
      } catch (cause) {
        if (!cancelled) {
          notify(errorMessage(cause), 'error')
          onNavigateFolder(null, true)
        }
      }
    }
    void restoreCrumbs()
    return () => { cancelled = true }
  }, [folderId, current.id, crumbs, notify, onNavigateFolder])

  useEffect(() => {
    if (current.id !== folderId) return
    let active = true
    const timer = window.setTimeout(async () => {
      setLoading(true)
      try {
        const query = new URLSearchParams()
        if (current.id) query.set('parent_id', current.id)
        if (search.trim()) query.set('q', search.trim())
        query.set('sort', sort)
        query.set('limit', '100')
        const result = await api.get<{
          items: Node[]
          next_cursor?: string | null
          has_more?: boolean
        }>(`/nodes?${query}`)
        if (active) {
          setItems(result.items)
          setNextCursor(result.next_cursor ?? null)
          setHasMore(Boolean(result.has_more))
          setSelected(new Set())
        }
      } catch (cause) {
        if (active) notify(errorMessage(cause), 'error')
      } finally {
        if (active) setLoading(false)
      }
    }, search ? 220 : 0)
    return () => {
      active = false
      window.clearTimeout(timer)
    }
  }, [current.id, folderId, search, reload, sort])

  async function loadMore() {
    if (!nextCursor || loadingMore) return
    setLoadingMore(true)
    try {
      const query = new URLSearchParams()
      if (current.id) query.set('parent_id', current.id)
      if (search.trim()) query.set('q', search.trim())
      query.set('sort', sort)
      query.set('limit', '100')
      query.set('cursor', nextCursor)
      const result = await api.get<{
        items: Node[]
        next_cursor?: string | null
        has_more?: boolean
      }>(`/nodes?${query}`)
      setItems((previous) => {
        const ids = new Set(previous.map((node) => node.id))
        return [...previous, ...result.items.filter((node) => !ids.has(node.id))]
      })
      setNextCursor(result.next_cursor ?? null)
      setHasMore(Boolean(result.has_more))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setLoadingMore(false)
    }
  }

  function openFolder(node: Node) {
    setSearch('')
    setItems([])
    setSelected(new Set())
    setLoading(true)
    if (node.parent_id === current.id) {
      setCrumbs([...crumbs, { id: node.id, name: node.name }])
    }
    onNavigateFolder(node.id)
  }

  function changeViewMode(value: string) {
    if (value !== 'list' && value !== 'grid') return
    setViewMode(value)
    try {
      window.localStorage.setItem(FILES_VIEW_MODE_KEY, value)
    } catch {
      // Storage can be disabled in private or embedded browser contexts.
    }
  }

  function openNode(node: Node) {
    if (node.kind === 'folder') {
      openFolder(node)
    } else if (isTextPreviewable(node.name, node.mime_type)) {
      void openPreview(node)
    }
  }

  async function openPreview(node: Node) {
    if (!isTextPreviewable(node.name, node.mime_type)) return
    if (node.size_bytes > 512 * 1024) {
      notify('文本文件超过 512 KB，请下载后查看', 'error')
      return
    }
    const requestId = previewRequest.current + 1
    previewRequest.current = requestId
    setPreviewTarget(node)
    setPreviewContent('')
    setPreviewError('')
    setPreviewLoading(true)
    try {
      const response = await fetch(`/api/v1/nodes/${node.id}/content`, {
        credentials: 'include',
      })
      if (!response.ok) {
        const payload = await response.json().catch(() => null)
        throw new ApiError(
          payload?.error?.message ?? '无法读取文件内容',
          payload?.error?.code,
          response.status,
        )
      }
      const text = await response.text()
      if (previewRequest.current === requestId) setPreviewContent(text)
    } catch (cause) {
      if (previewRequest.current === requestId) setPreviewError(errorMessage(cause))
    } finally {
      if (previewRequest.current === requestId) setPreviewLoading(false)
    }
  }

  function closePreview() {
    previewRequest.current += 1
    setPreviewTarget(null)
    setPreviewContent('')
    setPreviewError('')
    setPreviewLoading(false)
  }

  function beginRename(node: Node) {
    setRenameTarget(node)
    setRenameValue(node.name)
  }

  function beginShare(node: Node) {
    setShareTarget(node)
    setCreatedLink(null)
  }

  function jumpTo(index: number) {
    onNavigateFolder(crumbs[index].id)
  }

  function toggleSelected(id: string, checked: boolean) {
    setSelected((previous) => {
      const next = new Set(previous)
      if (checked) next.add(id)
      else next.delete(id)
      return next
    })
  }

  async function createFolder() {
    if (!newFolderName.trim()) return
    setBusy(true)
    try {
      await api.post<Node>('/nodes/folders', {
        parent_id: current.id,
        name: newFolderName.trim(),
      })
      setNewFolderOpen(false)
      setNewFolderName('')
      setReload((value) => value + 1)
      notify('文件夹已创建')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(false)
    }
  }

  async function rename() {
    if (!renameTarget || !renameValue.trim()) return
    setBusy(true)
    try {
      await api.patch<Node>(`/nodes/${renameTarget.id}`, { name: renameValue.trim() })
      setRenameTarget(null)
      setReload((value) => value + 1)
      notify('名称已更新')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(false)
    }
  }

  async function removeSelected() {
    if (!selected.size) return
    const ids = [...selected]
    setBusy(true)
    try {
      await api.post('/nodes/batch/trash', { ids })
      setReload((value) => value + 1)
      notify(`已将 ${ids.length} 个项目移入回收站`)
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(false)
    }
  }

  async function moveToTrash(node: Node) {
    try {
      await api.delete(`/nodes/${node.id}`)
      setReload((value) => value + 1)
      notify('已移入回收站')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function handleFiles(files: FileList | null) {
    if (!files?.length) return
    for (const file of Array.from(files)) {
      setUploading(file.name)
      setUploadProgress(0)
      try {
        const result = await uploadFile(file, current.id, setUploadProgress, {
          onConflict: resolveConflict,
        })
        if (!result) {
          notify(`${file.name} 已跳过`)
        } else {
          notify(uploadSuccessMessage(result, `${result.node.name} 上传完成`))
        }
      } catch (cause) {
        notify(`${file.name}：${errorMessage(cause)}`, 'error')
      }
    }
    setUploading('')
    if (uploadInput.current) uploadInput.current.value = ''
    setReload((value) => value + 1)
  }

  async function createShare() {
    if (!shareTarget) return
    setBusy(true)
    try {
      const expires_at = shareHours === 'never'
        ? null
        : new Date(Date.now() + Number(shareHours) * 3600_000).toISOString()
      const link = await api.post<AccessLink>('/shares', {
        node_id: shareTarget.id,
        password: sharePassword || null,
        expires_at,
        max_views: null,
        max_downloads: shareLimit ? Number(shareLimit) : null,
        permissions: ['preview', 'download'],
      })
      setCreatedLink(link)
      notify('分享链接已创建')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(false)
    }
  }

  function closeShare() {
    setShareTarget(null)
    setCreatedLink(null)
    setSharePassword('')
    setShareLimit('')
    setShareHours('24')
  }

  function dropdownMenuItems(node: Node) {
    return (
      <>
        {node.kind === 'file' && isTextPreviewable(node.name, node.mime_type) && (
          <DropdownMenuItem onSelect={() => void openPreview(node)}>
            <Eye data-icon="inline-start" />
            预览
          </DropdownMenuItem>
        )}
        {node.kind === 'file' && (
          <>
            <DropdownMenuItem asChild>
              <a href={`/api/v1/nodes/${node.id}/content`}>
                <DownloadSimple data-icon="inline-start" />
                下载
              </a>
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={() => beginShare(node)}>
              <ShareFat data-icon="inline-start" />
              分享
            </DropdownMenuItem>
          </>
        )}
        <DropdownMenuItem onSelect={() => beginRename(node)}>
          <PencilSimple data-icon="inline-start" />
          重命名
        </DropdownMenuItem>
        <DropdownMenuItem variant="destructive" onSelect={() => void moveToTrash(node)}>
          <Trash data-icon="inline-start" />
          移入回收站
        </DropdownMenuItem>
      </>
    )
  }

  function contextMenuItems(node: Node) {
    return (
      <>
        <ContextMenuLabel className="max-w-56 truncate">{node.name}</ContextMenuLabel>
        <ContextMenuSeparator />
        <ContextMenuGroup>
          {node.kind === 'folder' ? (
            <ContextMenuItem onSelect={() => openFolder(node)}>
              <FolderOpen data-icon="inline-start" />
              打开
            </ContextMenuItem>
          ) : (
            <>
              {isTextPreviewable(node.name, node.mime_type) && (
                <ContextMenuItem onSelect={() => void openPreview(node)}>
                  <Eye data-icon="inline-start" />
                  预览
                </ContextMenuItem>
              )}
              <ContextMenuItem asChild>
                <a href={`/api/v1/nodes/${node.id}/content`}>
                  <DownloadSimple data-icon="inline-start" />
                  下载
                </a>
              </ContextMenuItem>
              <ContextMenuItem onSelect={() => beginShare(node)}>
                <ShareFat data-icon="inline-start" />
                分享
              </ContextMenuItem>
            </>
          )}
          <ContextMenuItem onSelect={() => beginRename(node)}>
            <PencilSimple data-icon="inline-start" />
            重命名
          </ContextMenuItem>
        </ContextMenuGroup>
        <ContextMenuSeparator />
        <ContextMenuItem variant="destructive" onSelect={() => void moveToTrash(node)}>
          <Trash data-icon="inline-start" />
          移入回收站
        </ContextMenuItem>
      </>
    )
  }

  const allSelected = items.length > 0 && selected.size === items.length
  const someSelected = selected.size > 0 && selected.size < items.length
  const uploadDrop = uploadDropHandlers((files) => void handleFiles(files))
  const sharedUrl = createdLink ? `${window.location.origin}/s/${createdLink.token}` : ''
  const previewFormat = previewTarget
    ? inferDocumentFormat({
        name: previewTarget.name,
        mimeType: previewTarget.mime_type,
      })
    : null

  if (current.id !== folderId) {
    return (
      <ViewShell>
        <div className="grid flex-1 place-items-center" role="status" aria-label="正在打开文件夹">
          <Spinner className="text-primary" />
        </div>
      </ViewShell>
    )
  }

  return (
    <ViewShell>
      <ToolbarRow>
        <ToolbarCard>
          {crumbs.length > 1 && (
            <IconAction label="返回上一级" onClick={() => jumpTo(crumbs.length - 2)}>
              <ArrowLeft />
            </IconAction>
          )}
          <div className="scrollbar-subtle flex min-w-0 flex-1 items-center overflow-x-auto">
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
                  onClick={() => jumpTo(index)}
                >
                  {crumb.id === null ? t('我的空间') : crumb.name}
                </button>
              </div>
            ))}
          </div>
        </ToolbarCard>

        <ToolbarActions>
          {selected.size > 0 && (
            <Button
              variant="destructive"
              size="sm"
              onClick={() => void removeSelected()}
              disabled={busy}
            >
              <Trash data-icon="inline-start" />
              <span className="hidden sm:inline">删除 {selected.size} 项</span>
            </Button>
          )}
          <div className="relative flex items-center">
            <MagnifyingGlass
              size={15}
              className="pointer-events-none absolute left-2.5 text-muted-foreground"
            />
            <Input
              value={search}
              onChange={(event) => setSearch(event.target.value)}
              placeholder="搜索当前空间"
              aria-label="搜索当前空间"
              className="h-8 w-28 border-0 bg-secondary pl-8 shadow-none focus-visible:ring-1 sm:w-40 md:w-52"
            />
          </div>
          <Select value={sort} onValueChange={(value) => setSort(value as FilesSort)}>
            <SelectTrigger
              className="hidden h-8 w-[104px] shadow-none sm:flex"
              aria-label="排序方式"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem value="name">按名称</SelectItem>
                <SelectItem value="updated_at">按时间</SelectItem>
                <SelectItem value="size">按大小</SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>
          <ToggleGroup
            type="single"
            value={viewMode}
            onValueChange={changeViewMode}
            variant="outline"
            size="sm"
            spacing={0}
            className="h-8 shrink-0"
            aria-label="文件排列方式"
          >
            <ToggleGroupItem value="list" aria-label="列表视图" title="列表视图">
              <ListBullets />
            </ToggleGroupItem>
            <ToggleGroupItem value="grid" aria-label="网格视图" title="网格视图">
              <SquaresFour />
            </ToggleGroupItem>
          </ToggleGroup>
          <Button variant="ghost" size="sm" onClick={() => setNewFolderOpen(true)}>
            <FolderPlus data-icon="inline-start" />
            <span className="hidden md:inline">新建文件夹</span>
          </Button>
          <Button size="sm" onClick={() => uploadInput.current?.click()} {...uploadDrop}>
            <UploadSimple data-icon="inline-start" />
            <span className="hidden sm:inline">上传文件</span>
          </Button>
          <input
            ref={uploadInput}
            type="file"
            multiple
            hidden
            onChange={(event) => void handleFiles(event.target.files)}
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
                : `正在上传 ${uploading}`}
            </span>
            <Progress value={uploadProgress} className="hidden w-40 sm:flex" />
            <span className="text-xs tabular-nums text-muted-foreground">{uploadProgress}%</span>
          </div>
        )}

        {viewMode === 'list' ? (
          <div className="flex h-9 shrink-0 items-center gap-3 border-b border-border bg-muted/35 px-4 text-[11px] font-medium text-muted-foreground">
            <div className="flex w-4 justify-center">
              <Checkbox
                checked={allSelected ? true : someSelected ? 'indeterminate' : false}
                onCheckedChange={(checked) => {
                  setSelected(checked === true ? new Set(items.map((item) => item.id)) : new Set())
                }}
                aria-label="选择全部"
              />
            </div>
            <div className="flex-1">名称</div>
            <div className="hidden w-20 text-right sm:block">大小</div>
            <div className="hidden w-36 md:block">更新时间</div>
            <div className="w-24 text-right">操作</div>
          </div>
        ) : (
          <div className="flex h-10 shrink-0 items-center gap-2 px-5 pt-2 text-[11px] font-medium text-muted-foreground">
            <Checkbox
              checked={allSelected ? true : someSelected ? 'indeterminate' : false}
              onCheckedChange={(checked) => {
                setSelected(checked === true ? new Set(items.map((item) => item.id)) : new Set())
              }}
              aria-label="选择全部"
            />
            <span>选择全部</span>
            <span className="ml-auto">
              {selected.size > 0 ? `已选 ${selected.size} 项` : `${items.length} 个项目`}
            </span>
          </div>
        )}

        <div className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto">
          {loading ? (
            viewMode === 'grid' ? (
              <div className="grid grid-cols-2 gap-x-4 gap-y-6 px-4 pb-6 pt-2 md:grid-cols-3 md:px-5 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
                {Array.from({ length: 12 }, (_, index) => (
                  <div
                    key={index}
                    className="flex h-44 flex-col items-center justify-center gap-3 rounded-2xl p-3"
                  >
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
                    <Skeleton className="size-4 rounded-[4px]" />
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
          ) : items.length === 0 ? (
            <EmptyState
              icon={current.id ? FolderOpen : FolderPlus}
              title={
                search
                  ? '没有匹配结果'
                  : current.id ? '这个文件夹还是空的' : '空间从第一个文件开始'
              }
              description={
                search
                  ? '换一个关键词，或返回上一级继续浏览。'
                  : '上传文件或新建文件夹，内容会进入统一的版本与同步模型。'
              }
              action={!search && (
                <Button size="sm" onClick={() => uploadInput.current?.click()} {...uploadDrop}>
                  <UploadSimple data-icon="inline-start" />
                  选择文件
                </Button>
              )}
            />
          ) : viewMode === 'list' ? (
            <div className="flex flex-col">
              {items.map((node) => {
                const isSelected = selected.has(node.id)
                return (
                  <ContextMenu key={node.id}>
                    <ContextMenuTrigger asChild>
                      <div
                        className={cn(
                          'group flex min-h-14 shrink-0 items-center gap-3 border-b border-border/70 px-4 transition-colors',
                          isSelected ? 'bg-accent/70' : 'hover:bg-muted/55',
                        )}
                        onDoubleClick={() => node.kind === 'folder' && openFolder(node)}
                      >
                        <div className="flex w-4 justify-center">
                          <Checkbox
                            checked={isSelected}
                            onCheckedChange={(checked) => toggleSelected(node.id, checked === true)}
                            aria-label={`选择 ${node.name}`}
                          />
                        </div>
                        <div className="flex min-w-0 flex-1 items-center gap-3">
                          <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-muted/70 transition-colors group-hover:bg-card">
                            <NodeFileIcon node={node} size={22} />
                          </span>
                          <div className="min-w-0 flex-1">
                            <button
                              type="button"
                              className="block max-w-full truncate text-left text-sm font-medium transition-colors hover:text-primary"
                              title={node.name}
                              onClick={() => openNode(node)}
                            >
                              {node.name}
                            </button>
                            <span className="block truncate text-[11px] text-muted-foreground">
                              {node.kind === 'folder' ? '文件夹' : node.mime_type}
                            </span>
                          </div>
                        </div>
                        <span className="hidden w-20 truncate text-right text-xs text-muted-foreground sm:block">
                          {node.kind === 'folder' ? '—' : formatBytes(node.size_bytes)}
                        </span>
                        <span className="hidden w-36 truncate text-xs text-muted-foreground md:block">
                          {formatDate(node.updated_at)}
                        </span>
                        <div className="flex w-24 shrink-0 items-center justify-end gap-0.5">
                          {node.kind === 'file' && (
                            <>
                              <IconAction label="下载" className="hidden sm:inline-flex" asChild>
                                <a href={`/api/v1/nodes/${node.id}/content`}>
                                  <DownloadSimple />
                                </a>
                              </IconAction>
                              <IconAction
                                label="分享"
                                className="hidden sm:inline-flex"
                                onClick={() => beginShare(node)}
                              >
                                <ShareFat />
                              </IconAction>
                            </>
                          )}
                          <DropdownMenu>
                            <DropdownMenuTrigger asChild>
                              <Button variant="ghost" size="icon-sm" aria-label={`${node.name} 的更多操作`}>
                                <DotsThree />
                              </Button>
                            </DropdownMenuTrigger>
                            <DropdownMenuContent align="end" className="w-36">
                              <DropdownMenuGroup>
                                {dropdownMenuItems(node)}
                              </DropdownMenuGroup>
                            </DropdownMenuContent>
                          </DropdownMenu>
                        </div>
                      </div>
                    </ContextMenuTrigger>
                    <ContextMenuContent className="w-44">
                      {contextMenuItems(node)}
                    </ContextMenuContent>
                  </ContextMenu>
                )
              })}
            </div>
          ) : (
            <div className="grid grid-cols-2 gap-x-4 gap-y-6 px-4 pb-6 pt-2 md:grid-cols-3 md:px-5 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
              {items.map((node) => {
                const isSelected = selected.has(node.id)
                return (
                  <ContextMenu key={node.id}>
                    <ContextMenuTrigger asChild>
                      <div
                        className={cn(
                          'group relative h-44 overflow-hidden rounded-2xl transition-colors',
                          isSelected
                            ? 'bg-accent/65'
                            : 'bg-transparent hover:bg-muted/45',
                        )}
                      >
                        <div
                          className={cn(
                            'absolute left-3 top-3 z-10 group-hover:opacity-100 group-focus-within:opacity-100',
                            isSelected ? 'opacity-100' : 'opacity-0',
                          )}
                          onClick={(event) => event.stopPropagation()}
                        >
                          <Checkbox
                            checked={isSelected}
                            onCheckedChange={(checked) => toggleSelected(node.id, checked === true)}
                            aria-label={`选择 ${node.name}`}
                          />
                        </div>
                        <button
                          type="button"
                          className="flex h-full w-full flex-col items-center justify-center gap-2.5 rounded-2xl px-4 pb-9 pt-6 text-center outline-none focus-visible:ring-2 focus-visible:ring-ring/50"
                          title={node.name}
                          onClick={() => openNode(node)}
                        >
                          <span className="grid size-14 shrink-0 place-items-center rounded-2xl bg-muted/60 transition-all group-hover:scale-[1.04] group-hover:bg-card">
                            <NodeFileIcon node={node} size={34} />
                          </span>
                          <span className="line-clamp-2 max-w-full break-all text-sm font-medium leading-5 text-foreground">
                            {node.name}
                          </span>
                        </button>
                        <div className="pointer-events-none absolute inset-x-4 bottom-3 flex items-center justify-between gap-2 text-[10px] text-muted-foreground opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 sm:text-[11px]">
                          <span className="truncate">
                            {node.kind === 'folder' ? '文件夹' : formatBytes(node.size_bytes)}
                          </span>
                          <span className="shrink-0">{relativeTime(node.updated_at)}</span>
                        </div>
                      </div>
                    </ContextMenuTrigger>
                    <ContextMenuContent className="w-44">
                      {contextMenuItems(node)}
                    </ContextMenuContent>
                  </ContextMenu>
                )
              })}
            </div>
          )}
          {hasMore && (
            <div className="flex justify-center py-4">
              <Button
                variant="outline"
                size="sm"
                disabled={loadingMore}
                onClick={() => void loadMore()}
              >
                {loadingMore ? '加载中…' : '加载更多'}
              </Button>
            </div>
          )}
        </div>

        <footer className="flex h-9 shrink-0 items-center justify-between border-t border-border px-4 text-[11px] text-muted-foreground">
          <span>{items.length} 个项目</span>
          <span className="hidden items-center gap-1.5 sm:flex">
            <CheckCircle weight="fill" className="text-success" />
            版本化对象 · 可恢复删除
          </span>
        </footer>
      </Surface>

      <Modal
        open={newFolderOpen}
        title="新建文件夹"
        description="文件夹属于当前命名空间的逻辑节点。"
        onClose={() => setNewFolderOpen(false)}
        footer={(
          <>
            <Button variant="ghost" onClick={() => setNewFolderOpen(false)}>
              取消
            </Button>
            <Button
              onClick={() => void createFolder()}
              disabled={busy || !newFolderName.trim()}
            >
              创建
            </Button>
          </>
        )}
      >
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor="new-folder-name">名称</FieldLabel>
            <Input
              id="new-folder-name"
              value={newFolderName}
              onChange={(event) => setNewFolderName(event.target.value)}
              placeholder="例如 项目资料"
              autoFocus
              onKeyDown={(event) => event.key === 'Enter' && void createFolder()}
            />
          </Field>
        </FieldGroup>
      </Modal>

      <Modal
        open={Boolean(renameTarget)}
        title="重命名"
        onClose={() => setRenameTarget(null)}
        footer={(
          <>
            <Button variant="ghost" onClick={() => setRenameTarget(null)}>
              取消
            </Button>
            <Button onClick={() => void rename()} disabled={busy || !renameValue.trim()}>
              保存
            </Button>
          </>
        )}
      >
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor="rename-value">新名称</FieldLabel>
            <Input
              id="rename-value"
              value={renameValue}
              onChange={(event) => setRenameValue(event.target.value)}
              onKeyDown={(event) => event.key === 'Enter' && void rename()}
              autoFocus
            />
          </Field>
        </FieldGroup>
      </Modal>

      <Modal
        open={Boolean(shareTarget)}
        title={createdLink ? '分享链接已就绪' : `分享 ${shareTarget?.name ?? ''}`}
        description={
          createdLink
            ? '链接密码不会出现在 URL 中；访问者解锁后会获得短期授权。'
            : '按需设置密码、有效期与下载上限。'
        }
        onClose={closeShare}
        footer={createdLink ? (
          <Button onClick={closeShare}>完成</Button>
        ) : (
          <>
            <Button variant="ghost" onClick={closeShare}>
              取消
            </Button>
            <Button onClick={() => void createShare()} disabled={busy}>
              {busy && <Spinner data-icon="inline-start" />}
              创建链接
            </Button>
          </>
        )}
      >
        {createdLink ? (
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor="share-url">访问链接</FieldLabel>
              <div className="flex items-center gap-2">
                <Input id="share-url" readOnly value={sharedUrl} className="font-mono text-xs" />
                <Button
                  variant="outline"
                  onClick={() => {
                    void navigator.clipboard.writeText(sharedUrl)
                    notify('链接已复制')
                  }}
                >
                  <Copy data-icon="inline-start" />
                  复制
                </Button>
              </div>
            </Field>
          </FieldGroup>
        ) : (
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor="share-password">访问密码（可选）</FieldLabel>
              <Input
                id="share-password"
                type="password"
                value={sharePassword}
                onChange={(event) => setSharePassword(event.target.value)}
                placeholder="留空则无需密码"
              />
            </Field>
            <div className="grid grid-cols-2 gap-3">
              <Field>
                <FieldLabel htmlFor="share-duration">有效期</FieldLabel>
                <Select value={shareHours} onValueChange={setShareHours}>
                  <SelectTrigger id="share-duration" className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectGroup>
                      <SelectItem value="1">1 小时</SelectItem>
                      <SelectItem value="24">24 小时</SelectItem>
                      <SelectItem value="168">7 天</SelectItem>
                      <SelectItem value="never">长期有效</SelectItem>
                    </SelectGroup>
                  </SelectContent>
                </Select>
              </Field>
              <Field>
                <FieldLabel htmlFor="share-limit">下载次数上限</FieldLabel>
                <Input
                  id="share-limit"
                  type="number"
                  min="1"
                  value={shareLimit}
                  onChange={(event) => setShareLimit(event.target.value)}
                  placeholder="不限"
                />
              </Field>
            </div>
          </FieldGroup>
        )}
      </Modal>

      <Modal
        open={Boolean(previewTarget)}
        title={previewTarget?.name ?? '文件预览'}
        description={
          previewFormat && previewTarget
            ? `${previewFormat.label} · ${formatBytes(previewTarget.size_bytes)}`
            : undefined
        }
        onClose={closePreview}
        contentClassName="sm:max-w-4xl"
        footer={<Button onClick={closePreview}>关闭</Button>}
      >
        <div className="h-[62vh] min-h-72 w-full min-w-0 overflow-hidden rounded-xl border border-border bg-card">
          {previewLoading ? (
            <div className="flex h-full items-center justify-center gap-2 text-sm text-muted-foreground">
              <Spinner />
              正在读取文件…
            </div>
          ) : previewError ? (
            <div className="grid h-full place-items-center p-4">
              <Alert variant="destructive" className="max-w-md">
                <WarningCircle />
                <AlertTitle>无法预览</AlertTitle>
                <AlertDescription>{previewError}</AlertDescription>
              </Alert>
            </div>
          ) : previewTarget ? (
            <DocumentPreview
              content={previewContent}
              name={previewTarget.name}
              mimeType={previewTarget.mime_type}
              className="h-full"
            />
          ) : null}
        </div>
      </Modal>

      <UploadConflictDialog pending={uploadConflict} onChoose={chooseUploadConflict} />
    </ViewShell>
  )
}
