import {
  ArrowCounterClockwise,
  ArrowLeft,
  CaretRight,
  DotsThree,
  DownloadSimple,
  FolderOpen,
  FolderPlus,
  LockKey,
  LockSimple,
  MagnifyingGlass,
  PencilSimple,
  ShieldCheck,
  Trash,
  UploadSimple,
} from '@phosphor-icons/react'
import { useEffect, useRef, useState, type FormEvent } from 'react'
import { api, ApiError, uploadFile } from '@/api'
import { EmptyState } from '@/components/EmptyState'
import { NodeFileIcon } from '@/components/FileIcon'
import { IconAction } from '@/components/IconAction'
import { Modal } from '@/components/Modal'
import {
  UploadConflictDialog,
  useUploadConflictResolver,
} from '@/components/UploadConflictDialog'
import { Surface, ToolbarActions, ToolbarCard, ToolbarRow, ViewShell } from '@/components/Workspace'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog'
import { Button } from '@/components/ui/button'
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
import { Skeleton } from '@/components/ui/skeleton'
import { Spinner } from '@/components/ui/spinner'
import { uploadDropHandlers } from '@/lib/upload-drop'
import { useServerEvents } from '@/lib/server-events'
import { cn } from '@/lib/utils'
import type { Node, VaultStatus } from '@/types'
import { errorMessage, formatBytes, formatDate, uploadSuccessMessage } from '@/utils'

interface VaultViewProps {
  notify: (message: string, tone?: 'success' | 'error') => void
}

interface Crumb {
  id: string | null
  name: string
}

export function VaultView({ notify }: VaultViewProps) {
  const [status, setStatus] = useState<VaultStatus | null>(null)
  const [checking, setChecking] = useState(true)
  const [password, setPassword] = useState('')
  const [confirmPassword, setConfirmPassword] = useState('')
  const [submitting, setSubmitting] = useState(false)

  const [mode, setMode] = useState<'files' | 'trash'>('files')
  const [crumbs, setCrumbs] = useState<Crumb[]>([{ id: null, name: '私密空间' }])
  const [items, setItems] = useState<Node[]>([])
  const [trash, setTrash] = useState<Node[]>([])
  const [loading, setLoading] = useState(false)
  const [loaded, setLoaded] = useState(false)
  const [search, setSearch] = useState('')
  const [reload, setReload] = useState(0)
  const [uploading, setUploading] = useState('')
  const [uploadProgress, setUploadProgress] = useState(0)
  const [newFolderOpen, setNewFolderOpen] = useState(false)
  const [newFolderName, setNewFolderName] = useState('')
  const [renameTarget, setRenameTarget] = useState<Node | null>(null)
  const [renameValue, setRenameValue] = useState('')
  const [busy, setBusy] = useState(false)
  const [purgeTarget, setPurgeTarget] = useState<Node[] | null>(null)
  const [nextCursor, setNextCursor] = useState<string | null>(null)
  const [hasMore, setHasMore] = useState(false)
  const [loadingMore, setLoadingMore] = useState(false)

  useServerEvents(['node'], (event) => {
    if (event.payload.space !== 'private') return
    setReload((value) => value + 1)
  })
  const uploadInput = useRef<HTMLInputElement>(null)
  const {
    pending: uploadConflict,
    resolveConflict,
    choose: chooseUploadConflict,
  } = useUploadConflictResolver()
  const current = crumbs[crumbs.length - 1]

  useEffect(() => {
    let active = true
    api.get<VaultStatus>('/vault/status')
      .then((result) => {
        if (active) setStatus(result)
      })
      .catch((cause) => {
        if (active) notify(errorMessage(cause), 'error')
      })
      .finally(() => {
        if (active) setChecking(false)
      })
    return () => {
      active = false
    }
  }, [])

  useEffect(() => {
    if (!status?.unlocked) return
    let active = true
    const timer = window.setTimeout(async () => {
      setLoading(true)
      try {
        if (mode === 'trash') {
          const result = await api.get<{ items: Node[] }>('/vault/trash')
          if (active) setTrash(result.items)
        } else {
          const query = new URLSearchParams()
          if (current.id) query.set('parent_id', current.id)
          if (search.trim()) query.set('q', search.trim())
          query.set('limit', '100')
          const result = await api.get<{
            items: Node[]
            next_cursor?: string | null
            has_more?: boolean
          }>(`/vault/nodes?${query}`)
          if (active) {
            setItems(result.items)
            setNextCursor(result.next_cursor ?? null)
            setHasMore(Boolean(result.has_more))
          }
        }
      } catch (cause) {
        if (active) handleVaultError(cause)
      } finally {
        if (active) {
          setLoading(false)
          setLoaded(true)
        }
      }
    }, mode === 'files' && search ? 220 : 0)
    return () => {
      active = false
      window.clearTimeout(timer)
    }
  }, [status?.unlocked, mode, current.id, search, reload])

  async function loadMore() {
    if (!nextCursor || loadingMore) return
    setLoadingMore(true)
    try {
      const query = new URLSearchParams()
      if (current.id) query.set('parent_id', current.id)
      if (search.trim()) query.set('q', search.trim())
      query.set('limit', '100')
      query.set('cursor', nextCursor)
      const result = await api.get<{
        items: Node[]
        next_cursor?: string | null
        has_more?: boolean
      }>(`/vault/nodes?${query}`)
      setItems((previous) => {
        const ids = new Set(previous.map((node) => node.id))
        return [...previous, ...result.items.filter((node) => !ids.has(node.id))]
      })
      setNextCursor(result.next_cursor ?? null)
      setHasMore(Boolean(result.has_more))
    } catch (cause) {
      handleVaultError(cause)
    } finally {
      setLoadingMore(false)
    }
  }

  function handleVaultError(cause: unknown) {
    if (cause instanceof ApiError && cause.status === 401) {
      setStatus((previous) => (
        previous ? { ...previous, unlocked: false, expires_at: null } : previous
      ))
      setItems([])
      setTrash([])
      setLoaded(false)
      setMode('files')
      setCrumbs([{ id: null, name: '私密空间' }])
      setPassword('')
      notify('私密空间已锁定，请重新输入访问密码', 'error')
      return
    }
    notify(errorMessage(cause), 'error')
  }

  async function submitPassword(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (!status) return
    if (!status.configured && password !== confirmPassword) {
      notify('两次输入的密码不一致', 'error')
      return
    }
    if (password.length < 8) {
      notify('私密空间密码至少需要 8 个字符', 'error')
      return
    }
    setSubmitting(true)
    try {
      await api.post(status.configured ? '/vault/unlock' : '/vault/setup', { password })
      setStatus({ configured: true, unlocked: true, expires_at: null })
      setPassword('')
      setConfirmPassword('')
      setMode('files')
      setCrumbs([{ id: null, name: '私密空间' }])
      setItems([])
      setTrash([])
      setLoaded(false)
      setReload((value) => value + 1)
      notify(status.configured ? '私密空间已解锁' : '私密空间已创建')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setSubmitting(false)
    }
  }

  async function lock() {
    try {
      await api.post('/vault/lock')
    } catch {
      // The local state is cleared even if the grant already expired.
    }
    setStatus((previous) => (
      previous ? { ...previous, unlocked: false, expires_at: null } : previous
    ))
    setItems([])
    setTrash([])
    setLoaded(false)
    setMode('files')
    setCrumbs([{ id: null, name: '私密空间' }])
    setSearch('')
    setPassword('')
    notify('私密空间已锁定')
  }

  function openFolder(node: Node) {
    setSearch('')
    setCrumbs([...crumbs, { id: node.id, name: node.name }])
  }

  function jumpTo(index: number) {
    setCrumbs(crumbs.slice(0, index + 1))
  }

  function beginRename(node: Node) {
    setRenameTarget(node)
    setRenameValue(node.name)
  }

  async function createFolder() {
    if (!newFolderName.trim()) return
    setBusy(true)
    try {
      await api.post<Node>('/vault/nodes/folders', {
        parent_id: current.id,
        name: newFolderName.trim(),
      })
      setNewFolderOpen(false)
      setNewFolderName('')
      setReload((value) => value + 1)
      notify('文件夹已创建')
    } catch (cause) {
      handleVaultError(cause)
    } finally {
      setBusy(false)
    }
  }

  async function rename() {
    if (!renameTarget || !renameValue.trim()) return
    setBusy(true)
    try {
      await api.patch<Node>(`/vault/nodes/${renameTarget.id}`, { name: renameValue.trim() })
      setRenameTarget(null)
      setReload((value) => value + 1)
      notify('名称已更新')
    } catch (cause) {
      handleVaultError(cause)
    } finally {
      setBusy(false)
    }
  }

  async function moveToTrash(node: Node) {
    try {
      await api.delete(`/vault/nodes/${node.id}`)
      setReload((value) => value + 1)
      notify('已移入私密回收站')
    } catch (cause) {
      handleVaultError(cause)
    }
  }

  async function handleFiles(files: FileList | null) {
    if (!files?.length) return
    for (const file of Array.from(files)) {
      setUploading(file.name)
      setUploadProgress(0)
      try {
        const result = await uploadFile(file, current.id, setUploadProgress, {
          basePath: '/vault/uploads',
          onConflict: resolveConflict,
        })
        if (!result) {
          notify(`${file.name} 已跳过`)
        } else {
          notify(
            uploadSuccessMessage(
              result,
              `${result.node.name} 已存入私密空间`,
            ),
          )
        }
      } catch (cause) {
        handleVaultError(cause)
        break
      }
    }
    setUploading('')
    if (uploadInput.current) uploadInput.current.value = ''
    setReload((value) => value + 1)
  }

  async function restore(id: string) {
    try {
      await api.post('/vault/trash/restore', { ids: [id] })
      setReload((value) => value + 1)
      notify('已恢复到私密空间原位置')
    } catch (cause) {
      handleVaultError(cause)
    }
  }

  async function confirmPurge() {
    if (!purgeTarget?.length) return
    const ids = purgeTarget.map((node) => node.id)
    setBusy(true)
    try {
      await api.post('/vault/trash/purge', { ids })
      setPurgeTarget(null)
      setReload((value) => value + 1)
      notify(`已永久删除 ${ids.length} 个项目`)
    } catch (cause) {
      handleVaultError(cause)
    } finally {
      setBusy(false)
    }
  }

  if (checking) {
    return (
      <ViewShell>
        <Surface className="items-center justify-center">
          <span className="flex items-center gap-2 text-sm text-muted-foreground">
            <Spinner />
            正在检查私密空间…
          </span>
        </Surface>
      </ViewShell>
    )
  }

  if (!status || !status.unlocked) {
    const configured = status?.configured ?? false
    return (
      <ViewShell>
        <Surface className="items-center justify-center">
          <form
            className="flex w-full max-w-sm flex-col items-center gap-5 px-6 py-10 text-center"
            onSubmit={(event) => void submitPassword(event)}
          >
            <span className="grid size-14 place-items-center rounded-2xl bg-primary text-primary-foreground shadow-sm">
              <LockKey weight="fill" size={28} />
            </span>
            <div className="flex flex-col gap-1.5">
              <h1 className="text-lg font-semibold">
                {configured ? '解锁私密空间' : '创建私密空间'}
              </h1>
              <p className="text-sm leading-6 text-muted-foreground">
                {configured
                  ? '输入独立的私密空间密码以继续。此密码与登录密码分开保存。'
                  : '设置一个独立于登录密码的访问密码。私密文件不会出现在其他分类、搜索、分享、回收站和同步中。'}
              </p>
            </div>
            <FieldGroup className="w-full text-left">
              <Field>
                <FieldLabel htmlFor="vault-password">访问密码</FieldLabel>
                <Input
                  id="vault-password"
                  type="password"
                  autoFocus
                  autoComplete={configured ? 'current-password' : 'new-password'}
                  value={password}
                  onChange={(event) => setPassword(event.target.value)}
                  placeholder="至少 8 个字符"
                />
              </Field>
              {!configured && (
                <Field>
                  <FieldLabel htmlFor="vault-confirm">确认密码</FieldLabel>
                  <Input
                    id="vault-confirm"
                    type="password"
                    autoComplete="new-password"
                    value={confirmPassword}
                    onChange={(event) => setConfirmPassword(event.target.value)}
                    placeholder="再次输入访问密码"
                  />
                </Field>
              )}
            </FieldGroup>
            <Button type="submit" className="w-full" disabled={submitting || !password}>
              {submitting ? (
                <Spinner data-icon="inline-start" />
              ) : (
                <LockKey weight="fill" data-icon="inline-start" />
              )}
              {configured ? '解锁' : '创建并进入'}
            </Button>
            <span className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
              <ShieldCheck className="text-primary" />
              Argon2id 哈希 · 解锁凭据 30 分钟有效
            </span>
          </form>
        </Surface>
      </ViewShell>
    )
  }

  const list = mode === 'trash' ? trash : items
  const uploadDrop = uploadDropHandlers((files) => void handleFiles(files))

  return (
    <ViewShell>
      <ToolbarRow>
        <ToolbarCard>
          {mode === 'trash' ? (
            <>
              <IconAction label="返回私密文件" onClick={() => setMode('files')}>
                <ArrowLeft />
              </IconAction>
              <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-destructive/10 text-destructive">
                <Trash weight="fill" size={18} />
              </span>
              <h1 className="shrink-0 text-sm font-semibold">私密回收站</h1>
              <span className="truncate text-xs text-muted-foreground">
                仅当前空间可见，永久删除前都可恢复
              </span>
            </>
          ) : (
            <>
              {crumbs.length > 1 && (
                <IconAction label="返回上一级" onClick={() => jumpTo(crumbs.length - 2)}>
                  <ArrowLeft />
                </IconAction>
              )}
              {crumbs.length === 1 && (
                <span className="ml-1 grid size-8 shrink-0 place-items-center rounded-lg bg-primary text-primary-foreground">
                  <LockKey weight="fill" size={17} />
                </span>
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
                      {index === 0 ? '私密空间' : crumb.name}
                    </button>
                  </div>
                ))}
              </div>
            </>
          )}
        </ToolbarCard>

        <ToolbarActions className="max-w-full overflow-x-auto">
          {mode === 'files' && (
            <>
              <div className="relative flex items-center">
                <MagnifyingGlass
                  size={15}
                  className="pointer-events-none absolute left-2.5 text-muted-foreground"
                />
                <Input
                  value={search}
                  onChange={(event) => setSearch(event.target.value)}
                  placeholder="搜索私密空间"
                  aria-label="搜索私密空间"
                  className="h-8 w-28 border-0 bg-secondary pl-8 shadow-none focus-visible:ring-1 sm:w-40"
                />
              </div>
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
            </>
          )}
          {mode === 'files' ? (
            <Button variant="ghost" size="sm" onClick={() => setMode('trash')}>
              <Trash data-icon="inline-start" />
              <span className="hidden sm:inline">回收站</span>
            </Button>
          ) : trash.length > 0 && (
            <Button
              variant="destructive"
              size="sm"
              disabled={busy}
              onClick={() => setPurgeTarget(trash)}
            >
              <Trash data-icon="inline-start" />
              <span className="hidden sm:inline">清空回收站</span>
            </Button>
          )}
          <Button variant="outline" size="sm" onClick={() => void lock()}>
            <LockSimple data-icon="inline-start" />
            <span className="hidden sm:inline">锁定</span>
          </Button>
        </ToolbarActions>
      </ToolbarRow>

      <Surface>
        {uploading && (
          <div className="flex shrink-0 items-center gap-3 border-b border-border bg-accent/50 px-4 py-2.5">
            <Spinner className="text-primary" />
            <span className="min-w-0 flex-1 truncate text-xs">
              {uploadConflict
                ? `等待处理 ${uploadConflict.file.name} 的冲突`
                : `正在存入私密空间 ${uploading}`}
            </span>
            <Progress value={uploadProgress} className="hidden w-40 sm:flex" />
            <span className="text-xs tabular-nums text-muted-foreground">{uploadProgress}%</span>
          </div>
        )}

        <div className="flex h-9 shrink-0 items-center gap-3 border-b border-border bg-muted/35 px-4 text-[11px] font-medium text-muted-foreground">
          <div className="flex-1">名称</div>
          <div className="hidden w-20 text-right sm:block">大小</div>
          <div className="hidden w-36 md:block">{mode === 'trash' ? '删除时间' : '更新时间'}</div>
          <div className="w-28 text-right">操作</div>
        </div>

        <div className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto">
          {loading || !loaded ? (
            <div className="flex flex-col">
              {[0, 1, 2, 3].map((value) => (
                <div key={value} className="flex h-14 items-center gap-3 border-b border-border/70 px-4">
                  <Skeleton className="size-9 rounded-lg" />
                  <div className="flex flex-1 flex-col gap-1.5">
                    <Skeleton className="h-3.5 w-40 max-w-[45%]" />
                    <Skeleton className="h-2.5 w-24 max-w-[30%]" />
                  </div>
                  <Skeleton className="hidden h-3 w-20 md:block" />
                </div>
              ))}
            </div>
          ) : list.length === 0 ? (
            <EmptyState
              icon={mode === 'trash' ? ArrowCounterClockwise : FolderOpen}
              title={
                mode === 'trash'
                  ? '私密回收站是空的'
                  : search
                    ? '没有匹配结果'
                    : current.id
                      ? '这个私密文件夹还是空的'
                      : '私密空间是空的'
              }
              description={
                mode === 'trash'
                  ? '从私密空间移入回收站的文件会出现在这里。'
                  : search
                    ? '换一个关键词，或返回上一级继续浏览。'
                    : '上传文件或新建文件夹。这里的内容不会出现在工作台的其他视图。'
              }
              action={mode === 'files' && !search && (
                <Button size="sm" onClick={() => uploadInput.current?.click()} {...uploadDrop}>
                  <UploadSimple data-icon="inline-start" />
                  选择文件
                </Button>
              )}
            />
          ) : mode === 'trash' ? (
            <div className="flex flex-col">
              {trash.map((node) => (
                <ContextMenu key={node.id}>
                  <ContextMenuTrigger asChild>
                    <div className="flex min-h-14 shrink-0 items-center gap-3 border-b border-border/70 px-4 transition-colors hover:bg-muted/55">
                      <div className="flex min-w-0 flex-1 items-center gap-3">
                        <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-muted/70">
                          <NodeFileIcon node={node} size={22} />
                        </span>
                        <div className="min-w-0 flex-1">
                          <span className="block truncate text-sm font-medium" title={node.name}>
                            {node.name}
                          </span>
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
                      <div className="flex w-28 shrink-0 items-center justify-end gap-1">
                        <Button variant="outline" size="sm" onClick={() => void restore(node.id)}>
                          <ArrowCounterClockwise data-icon="inline-start" />
                          <span className="hidden sm:inline">恢复</span>
                        </Button>
                        <IconAction
                          label="永久删除"
                          className="text-destructive hover:bg-destructive/10 hover:text-destructive"
                          onClick={() => setPurgeTarget([node])}
                        >
                          <Trash />
                        </IconAction>
                      </div>
                    </div>
                  </ContextMenuTrigger>
                  <ContextMenuContent className="w-44">
                    <ContextMenuLabel className="max-w-56 truncate">{node.name}</ContextMenuLabel>
                    <ContextMenuSeparator />
                    <ContextMenuGroup>
                      <ContextMenuItem onSelect={() => void restore(node.id)}>
                        <ArrowCounterClockwise data-icon="inline-start" />
                        恢复
                      </ContextMenuItem>
                      <ContextMenuItem variant="destructive" onSelect={() => setPurgeTarget([node])}>
                        <Trash data-icon="inline-start" />
                        永久删除
                      </ContextMenuItem>
                    </ContextMenuGroup>
                  </ContextMenuContent>
                </ContextMenu>
              ))}
            </div>
          ) : (
            <div className="flex flex-col">
              {items.map((node) => (
                <ContextMenu key={node.id}>
                  <ContextMenuTrigger asChild>
                    <div
                      className="group flex min-h-14 shrink-0 items-center gap-3 border-b border-border/70 px-4 transition-colors hover:bg-muted/55"
                      onDoubleClick={() => node.kind === 'folder' && openFolder(node)}
                    >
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
                      <div className="flex w-28 shrink-0 items-center justify-end gap-0.5">
                        {node.kind === 'file' && (
                          <IconAction label="下载" asChild>
                            <a href={`/api/v1/vault/nodes/${node.id}/content`}>
                              <DownloadSimple />
                            </a>
                          </IconAction>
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
                        <ContextMenuItem asChild>
                          <a href={`/api/v1/vault/nodes/${node.id}/content`}>
                            <DownloadSimple data-icon="inline-start" />
                            下载
                          </a>
                        </ContextMenuItem>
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
              ))}
            </div>
          )}
          {mode === 'files' && hasMore && (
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
          <span>{list.length} 个项目</span>
          <span className="hidden items-center gap-1.5 sm:flex">
            <ShieldCheck className="text-primary" />
            独立密码保护 · 不进入分享与设备同步
          </span>
        </footer>
      </Surface>

      <Modal
        open={newFolderOpen}
        title="新建私密文件夹"
        description="文件夹只存在于私密空间内。"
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
            <FieldLabel htmlFor="vault-folder-name">名称</FieldLabel>
            <Input
              id="vault-folder-name"
              value={newFolderName}
              onChange={(event) => setNewFolderName(event.target.value)}
              placeholder="例如 证件扫描件"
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
            <FieldLabel htmlFor="vault-rename-value">新名称</FieldLabel>
            <Input
              id="vault-rename-value"
              value={renameValue}
              onChange={(event) => setRenameValue(event.target.value)}
              onKeyDown={(event) => event.key === 'Enter' && void rename()}
              autoFocus
            />
          </Field>
        </FieldGroup>
      </Modal>

      <AlertDialog
        open={Boolean(purgeTarget)}
        onOpenChange={(open) => !open && setPurgeTarget(null)}
      >
        <AlertDialogContent className="sm:max-w-md">
          <AlertDialogHeader>
            <AlertDialogTitle>确认永久删除？</AlertDialogTitle>
            <AlertDialogDescription>
              {purgeTarget?.length === 1
                ? `“${purgeTarget[0].name}”将从私密空间永久删除，无法恢复。`
                : `私密回收站中的 ${purgeTarget?.length ?? 0} 个项目将被永久删除，无法恢复。`}
              无引用的不可变对象会在宽限期后回收配额。
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={busy}>取消</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              disabled={busy}
              onClick={() => void confirmPurge()}
            >
              永久删除
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <UploadConflictDialog pending={uploadConflict} onChoose={chooseUploadConflict} />
    </ViewShell>
  )
}
