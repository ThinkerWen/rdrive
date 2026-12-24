import {
  CheckCircle,
  Clock,
  Copy,
  Eye,
  FileText,
  FloppyDisk,
  MagnifyingGlass,
  Notebook,
  PencilSimple,
  Plus,
  Trash,
} from '@phosphor-icons/react'
import { useEffect, useState, type KeyboardEvent } from 'react'
import { api } from '@/api'
import { DocumentPreview } from '@/components/DocumentPreview'
import { EmptyState } from '@/components/EmptyState'
import { FileTypeIcon } from '@/components/FileIcon'
import { Modal } from '@/components/Modal'
import { Surface, ToolbarActions, ToolbarCard, ToolbarRow, ViewShell } from '@/components/Workspace'
import { Badge } from '@/components/ui/badge'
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
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field'
import { Input } from '@/components/ui/input'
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
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { Textarea } from '@/components/ui/textarea'
import { inferDocumentFormat } from '@/lib/document-preview'
import { cn } from '@/lib/utils'
import type { Document, Node } from '@/types'
import { errorMessage, formatDate } from '@/utils'

interface SnippetsViewProps {
  notify: (message: string, tone?: 'success' | 'error') => void
}

export function SnippetsView({ notify }: SnippetsViewProps) {
  const [documents, setDocuments] = useState<Node[]>([])
  const [active, setActive] = useState<Document | null>(null)
  const [content, setContent] = useState('')
  const [savedContent, setSavedContent] = useState('')
  const [loading, setLoading] = useState(true)
  const [saving, setSaving] = useState(false)
  const [search, setSearch] = useState('')
  const [creating, setCreating] = useState(false)
  const [name, setName] = useState('')
  const [language, setLanguage] = useState('markdown')
  const [reload, setReload] = useState(0)
  const [mode, setMode] = useState<'edit' | 'preview'>('preview')

  useEffect(() => {
    let mounted = true
    async function load() {
      setLoading(true)
      try {
        const result = await api.get<{ items: Node[] }>('/documents')
        if (!mounted) return
        setDocuments(result.items)
        if (!active && result.items.length) void openDocument(result.items[0].id)
      } catch (cause) {
        if (mounted) notify(errorMessage(cause), 'error')
      } finally {
        if (mounted) setLoading(false)
      }
    }
    void load()
    return () => {
      mounted = false
    }
  }, [reload])

  async function openDocument(id: string) {
    try {
      const document = await api.get<Document>(`/documents/${id}`)
      setActive(document)
      setContent(document.content)
      setSavedContent(document.content)
      if (!document.content.trim()) setMode('edit')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function save() {
    if (!active || saving) return
    setSaving(true)
    try {
      const document = await api.put<Document>(
        `/documents/${active.node.id}`,
        { content },
        { 'If-Match': `"${active.etag}"` },
      )
      setActive(document)
      setSavedContent(document.content)
      setDocuments((items) =>
        items.map((item) => item.id === document.node.id ? document.node : item),
      )
      notify('文档已保存为新版本')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setSaving(false)
    }
  }

  async function create() {
    if (!name.trim()) return
    try {
      const document = await api.post<Document>('/documents', {
        parent_id: null,
        name: name.trim(),
        language,
        content: '',
      })
      setCreating(false)
      setName('')
      setActive(document)
      setContent('')
      setSavedContent('')
      setMode('edit')
      setReload((value) => value + 1)
      notify('文档已创建')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function moveToTrash(node: Node) {
    if (active?.node.id === node.id && content !== savedContent) {
      notify('当前文档有未保存更改，请先保存后再移入回收站', 'error')
      return
    }
    try {
      await api.delete(`/nodes/${node.id}`)
      if (active?.node.id === node.id) {
        setActive(null)
        setContent('')
        setSavedContent('')
      }
      setReload((value) => value + 1)
      notify('已移入回收站')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  function handleEditorKey(event: KeyboardEvent<HTMLTextAreaElement>) {
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 's') {
      event.preventDefault()
      void save()
    }
  }

  const dirty = content !== savedContent
  const filtered = documents.filter((item) =>
    item.name.toLowerCase().includes(search.toLowerCase()),
  )
  const activeFormat = active
    ? inferDocumentFormat({
        name: active.node.name,
        language: active.language,
        mimeType: active.node.mime_type,
      })
    : null

  return (
    <ViewShell>
      <ToolbarRow>
        <ToolbarCard>
          <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-accent text-accent-foreground">
            <Notebook weight="fill" size={18} />
          </span>
          <h1 className="shrink-0 text-sm font-semibold">文档与片段</h1>
          <span className="truncate text-xs text-muted-foreground">
            带版本与 ETag 的文本文件
          </span>
        </ToolbarCard>
        <ToolbarActions>
          <Button size="sm" onClick={() => setCreating(true)}>
            <Plus data-icon="inline-start" />
            <span className="hidden sm:inline">新建文档</span>
          </Button>
        </ToolbarActions>
      </ToolbarRow>

      <Surface>
        <div className="flex min-h-0 flex-1 flex-col md:grid md:grid-cols-[280px_minmax(0,1fr)]">
          <aside className="flex max-h-48 min-h-0 shrink-0 flex-col border-b border-border md:max-h-none md:border-b-0 md:border-r">
            <div className="shrink-0 p-3 pb-2">
              <div className="relative flex items-center">
                <MagnifyingGlass
                  size={15}
                  className="pointer-events-none absolute left-2.5 text-muted-foreground"
                />
                <Input
                  value={search}
                  onChange={(event) => setSearch(event.target.value)}
                  placeholder="搜索文档"
                  aria-label="搜索文档"
                  className="h-8 border-0 bg-secondary pl-8 shadow-none focus-visible:ring-1"
                />
              </div>
            </div>
            <div className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto px-2 pb-2">
              {loading ? (
                [0, 1, 2].map((value) => (
                  <div key={value} className="flex items-center gap-2.5 px-2.5 py-2">
                    <Skeleton className="size-8 rounded-lg" />
                    <div className="flex flex-1 flex-col gap-1.5">
                      <Skeleton className="h-3 w-3/4" />
                      <Skeleton className="h-2.5 w-1/2" />
                    </div>
                  </div>
                ))
              ) : filtered.length === 0 ? (
                <div className="px-3 py-8 text-center text-xs text-muted-foreground">
                  {documents.length === 0 ? '还没有文档' : '没有匹配的文档'}
                </div>
              ) : (
                <div className="flex flex-col gap-0.5">
                  {filtered.map((node) => {
                    const selected = active?.node.id === node.id
                    return (
                      <ContextMenu key={node.id}>
                        <ContextMenuTrigger asChild>
                          <button
                            type="button"
                            className={cn(
                              'flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition-colors',
                              selected
                                ? 'bg-accent text-accent-foreground'
                                : 'hover:bg-muted',
                            )}
                            onClick={() => void openDocument(node.id)}
                          >
                            <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-muted/70">
                              <FileTypeIcon
                                name={node.name}
                                mimeType={node.mime_type}
                                kind={node.kind}
                                size={19}
                              />
                            </span>
                            <span className="flex min-w-0 flex-1 flex-col">
                              <span className="truncate text-[13px] font-medium">{node.name}</span>
                              <span className="truncate text-[11px] font-normal text-muted-foreground">
                                {formatDate(node.updated_at)}
                              </span>
                            </span>
                          </button>
                        </ContextMenuTrigger>
                        <ContextMenuContent className="w-44">
                          <ContextMenuLabel className="max-w-56 truncate">{node.name}</ContextMenuLabel>
                          <ContextMenuSeparator />
                          <ContextMenuGroup>
                            <ContextMenuItem onSelect={() => void openDocument(node.id)}>
                              <FileText data-icon="inline-start" />
                              打开文档
                            </ContextMenuItem>
                            <ContextMenuItem
                              onSelect={() => {
                                void navigator.clipboard.writeText(node.name)
                                notify('名称已复制')
                              }}
                            >
                              <Copy data-icon="inline-start" />
                              复制名称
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
            <div className="hidden shrink-0 border-t border-border px-3 py-2 text-[11px] text-muted-foreground md:block">
              文本文件共享版本、回收站与同步
            </div>
          </aside>

          <div className="flex min-h-0 min-w-0 flex-1 flex-col">
            {active ? (
              <Tabs
                value={mode}
                onValueChange={(value) => setMode(value as 'edit' | 'preview')}
                className="flex min-h-0 min-w-0 flex-1 flex-col gap-0"
              >
                <header className="flex h-12 shrink-0 items-center gap-3 border-b border-border px-3 sm:px-4">
                  <div className="min-w-0 flex-1">
                    <div className="flex min-w-0 items-center gap-2">
                      <h2 className="truncate text-sm font-semibold">{active.node.name}</h2>
                      <Badge variant="secondary">{activeFormat?.label}</Badge>
                    </div>
                    <div className="mt-0.5 flex items-center gap-1.5 text-[11px] text-muted-foreground">
                      {dirty ? (
                        <>
                          <Clock className="text-warning" />
                          有未保存更改
                        </>
                      ) : (
                        <>
                          <CheckCircle weight="fill" className="text-success" />
                          已保存
                        </>
                      )}
                      <span>·</span>
                      <span>版本 {active.node.version}</span>
                    </div>
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    <TabsList className="h-7">
                      <TabsTrigger
                        value="edit"
                        className="h-6 px-2 text-xs"
                        aria-label="编辑文档"
                      >
                        <PencilSimple />
                        <span className="hidden sm:inline">编辑</span>
                      </TabsTrigger>
                      <TabsTrigger
                        value="preview"
                        className="h-6 px-2 text-xs"
                        aria-label="预览文档"
                      >
                        <Eye />
                        <span className="hidden sm:inline">预览</span>
                      </TabsTrigger>
                    </TabsList>
                    <Button size="sm" onClick={() => void save()} disabled={!dirty || saving}>
                      {saving ? (
                        <Spinner data-icon="inline-start" />
                      ) : (
                        <FloppyDisk data-icon="inline-start" />
                      )}
                      {saving ? '保存中…' : '保存'}
                    </Button>
                  </div>
                </header>
                <TabsContent value="edit" className="mt-0 flex min-h-0 flex-1">
                  <Textarea
                    className="scrollbar-subtle h-full min-h-0 flex-1 resize-none rounded-none border-0 bg-transparent p-4 font-mono text-sm leading-6 shadow-none focus-visible:ring-0"
                    value={content}
                    onChange={(event) => setContent(event.target.value)}
                    onKeyDown={handleEditorKey}
                    spellCheck={false}
                    placeholder="开始书写…"
                    aria-label="文档内容"
                  />
                </TabsContent>
                <TabsContent
                  value="preview"
                  className="mt-0 flex min-h-0 flex-1 overflow-hidden"
                >
                  <DocumentPreview
                    content={content}
                    name={active.node.name}
                    language={active.language}
                    mimeType={active.node.mime_type}
                    emptyLabel="切换到编辑模式开始书写。"
                    className="h-full flex-1"
                  />
                </TabsContent>
                <footer className="flex h-8 shrink-0 items-center gap-4 border-t border-border px-4 text-[11px] text-muted-foreground">
                  <span>{content.length} 字符</span>
                  <span>{content.split('\n').length} 行</span>
                  <span className="hidden sm:inline">⌘/Ctrl + S 保存</span>
                  <span className="ml-auto truncate font-mono">
                    ETag {active.etag.slice(0, 10)}
                  </span>
                </footer>
              </Tabs>
            ) : (
              <EmptyState
                icon={FileText}
                title="选择或创建一篇文档"
                description="每次保存都会生成不可变 Blob 版本；ETag 帮你避免覆盖其他设备上的修改。"
                action={
                  <Button size="sm" onClick={() => setCreating(true)}>
                    <Plus data-icon="inline-start" />
                    新建文档
                  </Button>
                }
              />
            )}
          </div>
        </div>
      </Surface>

      <Modal
        open={creating}
        title="新建文档"
        description="名称可不带扩展名，系统会根据语言补全并决定 MIME。"
        onClose={() => setCreating(false)}
        footer={(
          <>
            <Button variant="ghost" onClick={() => setCreating(false)}>
              取消
            </Button>
            <Button onClick={() => void create()} disabled={!name.trim()}>
              创建
            </Button>
          </>
        )}
      >
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor="document-name">文档名称</FieldLabel>
            <Input
              id="document-name"
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder="例如 架构决策"
              autoFocus
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="document-language">语言</FieldLabel>
            <Select value={language} onValueChange={setLanguage}>
              <SelectTrigger id="document-language" className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectGroup>
                  <SelectItem value="markdown">Markdown</SelectItem>
                  <SelectItem value="csv">CSV</SelectItem>
                  <SelectItem value="text">纯文本</SelectItem>
                  <SelectItem value="rust">Rust</SelectItem>
                  <SelectItem value="typescript">TypeScript</SelectItem>
                  <SelectItem value="javascript">JavaScript</SelectItem>
                  <SelectItem value="python">Python</SelectItem>
                  <SelectItem value="json">JSON</SelectItem>
                  <SelectItem value="yaml">YAML</SelectItem>
                  <SelectItem value="toml">TOML</SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>
          </Field>
        </FieldGroup>
      </Modal>
    </ViewShell>
  )
}
