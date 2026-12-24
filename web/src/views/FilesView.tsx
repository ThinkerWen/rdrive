import {
  ArrowLeft,
  CaretRight,
  CheckCircle,
  Copy,
  DotsThree,
  DownloadSimple,
  FolderOpen,
  FolderPlus,
  MagnifyingGlass,
  PencilSimple,
  ShareFat,
  Trash,
  UploadSimple,
} from '@phosphor-icons/react'
import { useEffect, useRef, useState } from 'react'
import { api, uploadFile } from '@/api'
import { EmptyState } from '@/components/EmptyState'
import { NodeFileIcon } from '@/components/FileIcon'
import { IconAction } from '@/components/IconAction'
import { Modal } from '@/components/Modal'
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
import { cn } from '@/lib/utils'
import type { AccessLink, Node } from '@/types'
import { errorMessage, formatBytes, formatDate, uploadSuccessMessage } from '@/utils'

interface FilesViewProps {
  notify: (message: string, tone?: 'success' | 'error') => void
}

interface Crumb {
  id: string | null
  name: string
}

export function FilesView({ notify }: FilesViewProps) {
  const [crumbs, setCrumbs] = useState<Crumb[]>([{ id: null, name: '我的空间' }])
  const [items, setItems] = useState<Node[]>([])
  const [loading, setLoading] = useState(true)
  const [search, setSearch] = useState('')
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
  const [busy, setBusy] = useState(false)
  const [reload, setReload] = useState(0)
  const uploadInput = useRef<HTMLInputElement>(null)
  const {
    pending: uploadConflict,
    resolveConflict,
    choose: chooseUploadConflict,
  } = useUploadConflictResolver()
  const current = crumbs[crumbs.length - 1]

  useEffect(() => {
    let active = true
    const timer = window.setTimeout(async () => {
      setLoading(true)
      try {
        const query = new URLSearchParams()
        if (current.id) query.set('parent_id', current.id)
        if (search.trim()) query.set('q', search.trim())
        const result = await api.get<{ items: Node[] }>(`/nodes?${query}`)
        if (active) {
          setItems(result.items)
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
  }, [current.id, search, reload])

  function openFolder(node: Node) {
    setSearch('')
    setCrumbs([...crumbs, { id: node.id, name: node.name }])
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
    setCrumbs(crumbs.slice(0, index + 1))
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

  const allSelected = items.length > 0 && selected.size === items.length
  const someSelected = selected.size > 0 && selected.size < items.length
  const sharedUrl = createdLink ? `${window.location.origin}/s/${createdLink.token}` : ''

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
                  {crumb.name}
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
          <Button variant="ghost" size="sm" onClick={() => setNewFolderOpen(true)}>
            <FolderPlus data-icon="inline-start" />
            <span className="hidden md:inline">新建文件夹</span>
          </Button>
          <Button size="sm" onClick={() => uploadInput.current?.click()}>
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

        <div className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto">
          {loading ? (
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
                <Button size="sm" onClick={() => uploadInput.current?.click()}>
                  <UploadSimple data-icon="inline-start" />
                  选择文件
                </Button>
              )}
            />
          ) : (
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
                              onClick={() => node.kind === 'folder' && openFolder(node)}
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
                                <DropdownMenuItem onSelect={() => beginRename(node)}>
                                  <PencilSimple data-icon="inline-start" />
                                  重命名
                                </DropdownMenuItem>
                                <DropdownMenuItem variant="destructive" onSelect={() => void moveToTrash(node)}>
                                  <Trash data-icon="inline-start" />
                                  移入回收站
                                </DropdownMenuItem>
                              </DropdownMenuGroup>
                            </DropdownMenuContent>
                          </DropdownMenu>
                        </div>
                      </div>
                    </ContextMenuTrigger>
                    <ContextMenuContent className="w-44">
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
                    </ContextMenuContent>
                  </ContextMenu>
                )
              })}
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

      <UploadConflictDialog pending={uploadConflict} onChoose={chooseUploadConflict} />
    </ViewShell>
  )
}
