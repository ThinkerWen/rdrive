import { t } from '@/i18n'
import {
  FileBreadcrumbs,
  FileBrowser,
  useDirectory,
  useFileSelection,
  useFileViewMode,
  type Crumb,
} from '@/components/FileExplorer'
import {
  ArrowCounterClockwise,
  ClockCounterClockwise,
  Copy,
  DownloadSimple,
  FolderOpen,
  FolderPlus,
  ListBullets,
  MagnifyingGlass,
  ShareNetwork,
  SquaresFour,
  Trash,
  UploadSimple,
  WarningCircle,
} from '@phosphor-icons/react'
import { useEffect, useRef, useState } from 'react'
import { api, ApiError } from '@/api'
import { DocumentPreview } from '@/components/DocumentPreview'
import { EmptyState } from '@/components/EmptyState'
import { Modal } from '@/components/Modal'
import { ToolbarActions, ToolbarRow, ViewShell } from '@/components/Workspace'
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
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
import { Spinner } from '@/components/ui/spinner'
import { Switch } from '@/components/ui/switch'
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group'
import { inferDocumentFormat, isTextPreviewable } from '@/lib/document-preview'
import { uploadDropHandlers } from '@/lib/upload-drop'
import { useFileUploader } from '@/lib/use-file-uploader'
import { useServerEvents } from '@/lib/server-events'
import type { AccessLink, Node, NodeVersion } from '@/types'
import {
  errorMessage,
  formatBytes,
  formatDate,
  uploadSuccessMessage,
} from '@/utils'

interface FilesViewProps {
  ownerId: string
  folderId: string | null
  onNavigateFolder: (id: string | null, replace?: boolean) => void
  notify: (message: string, tone?: 'success' | 'error') => void
}

type FilesSort = 'name' | 'updated_at' | 'size'
type TransferKind = 'copy' | 'move'

interface BatchNodeResult {
  source_id: string
  success: boolean
}

interface WritableFileHandle {
  createWritable: () => Promise<WritableStream<Uint8Array>>
}

type SaveFilePicker = (options: { suggestedName?: string }) => Promise<WritableFileHandle>

const rootCrumb: Crumb = { id: null, name: 'files.mySpace' }

export function FilesView({ ownerId, folderId, onNavigateFolder, notify }: FilesViewProps) {
  const [crumbs, setCrumbs] = useState<Crumb[]>([rootCrumb])
  const [search, setSearch] = useState('')
  const [viewMode, changeViewMode] = useFileViewMode()
  const [sort, setSort] = useState<FilesSort>('name')
  const [newFolderOpen, setNewFolderOpen] = useState(false)
  const [newFolderName, setNewFolderName] = useState('')
  const [renameTarget, setRenameTarget] = useState<Node | null>(null)
  const [renameValue, setRenameValue] = useState('')
  const [shareTargets, setShareTargets] = useState<Node[]>([])
  const [versionTarget, setVersionTarget] = useState<Node | null>(null)
  const [versions, setVersions] = useState<NodeVersion[]>([])
  const [versionsLoading, setVersionsLoading] = useState(false)
  const [versionBusy, setVersionBusy] = useState<string | null>(null)
  const [versionDeleteTarget, setVersionDeleteTarget] = useState<NodeVersion | null>(null)
  const [sharePassword, setSharePassword] = useState('')
  const [shareHours, setShareHours] = useState('24')
  const [shareLimit, setShareLimit] = useState('')
  const [shareUploadEnabled, setShareUploadEnabled] = useState(false)
  const [shareUploadExtensions, setShareUploadExtensions] = useState('')
  const [shareUploadMaxFiles, setShareUploadMaxFiles] = useState('')
  const [shareUploadMaxFileMb, setShareUploadMaxFileMb] = useState('')
  const [shareUploadMaxTotalMb, setShareUploadMaxTotalMb] = useState('')
  const [createdLink, setCreatedLink] = useState<AccessLink | null>(null)
  const [previewTarget, setPreviewTarget] = useState<Node | null>(null)
  const [previewContent, setPreviewContent] = useState('')
  const [previewLoading, setPreviewLoading] = useState(false)
  const [previewError, setPreviewError] = useState('')
  const [transferKind, setTransferKind] = useState<TransferKind | null>(null)
  const [transferIds, setTransferIds] = useState<string[]>([])
  const [destinationTrail, setDestinationTrail] = useState<Crumb[]>([rootCrumb])
  const [busy, setBusy] = useState(false)
  const [reload, setReload] = useState(0)
  const previewRequest = useRef(0)
  const folderInputRef = useRef<HTMLInputElement>(null)
  const current = crumbs[crumbs.length - 1]

  useServerEvents(['node'], () => {
    setReload((value) => value + 1)
  }, 180, (event) => event.payload.space !== 'private')

  useEffect(() => {
    if (current.id === folderId) return
    let cancelled = false
    const existing = crumbs.findIndex((crumb) => crumb.id === folderId)
    setSearch('')
    selection.clear()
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
          if (visited.has(id)) throw new Error(t('files.invalidFolderPath'))
          visited.add(id)
          const node = await api.get<Node>(`/nodes/${encodeURIComponent(id)}`)
          if (node.kind !== 'folder') throw new Error(t('files.thisPathIsNotAFolder'))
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
    folderInputRef.current?.setAttribute('webkitdirectory', '')
  }, [])

  const directory = useDirectory(current.id === folderId ? '/nodes' : null, current.id, search, reload,
    (cause) => notify(errorMessage(cause), 'error'), sort)
  const destination = destinationTrail[destinationTrail.length - 1]
  const destinationDirectory = useDirectory(
    transferKind ? '/nodes' : null,
    destination.id,
    '',
    0,
    (cause) => notify(errorMessage(cause), 'error'),
  )
  const { items, loading } = directory
  const selection = useFileSelection(items)
  const uploader = useFileUploader({
    ownerId,
    parentId: current.id,
    onUploaded: (file, result) => {
      notify(result
        ? uploadSuccessMessage(result, t('files.uploaded', [result.node.name]))
        : t('files.skipped', [file.name]))
    },
    onError: (file, cause) => {
      notify(`${file.name}：${errorMessage(cause)}`, 'error')
    },
    onFinished: () => setReload((value) => value + 1),
  })

  function openFolder(node: Node) {
    setSearch('')
    selection.clear()
    if (node.parent_id === current.id) {
      setCrumbs([...crumbs, { id: node.id, name: node.name }])
    }
    onNavigateFolder(node.id)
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
      notify(t('files.textFilesOver512KbMustBeDownloadedToView'), 'error')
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
          payload?.error?.message ?? t('files.unableToReadFileContent'),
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
    setShareTargets([node])
    setCreatedLink(null)
  }

  function beginShareSelected() {
    const nodes = items.filter((node) => selection.selected.has(node.id))
    if (!nodes.length) return
    setShareTargets(nodes)
    setCreatedLink(null)
  }

  async function loadVersions(node: Node) {
    const response = await api.get<{ items: NodeVersion[] }>(
      `/nodes/${encodeURIComponent(node.id)}/versions`,
    )
    setVersions(response.items)
  }

  async function openVersionHistory(node: Node) {
    setVersionTarget(node)
    setVersions([])
    setVersionsLoading(true)
    try {
      await loadVersions(node)
    } catch (cause) {
      notify(errorMessage(cause), 'error')
      setVersionTarget(null)
    } finally {
      setVersionsLoading(false)
    }
  }

  async function restoreVersion(version: NodeVersion) {
    if (!versionTarget) return
    setVersionBusy(version.id)
    try {
      await api.post<Node>(
        `/nodes/${encodeURIComponent(versionTarget.id)}/versions/${encodeURIComponent(version.id)}/restore`,
      )
      await loadVersions(versionTarget)
      setReload((value) => value + 1)
      notify(t('files.versionRestored'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setVersionBusy(null)
    }
  }

  async function deleteVersion() {
    if (!versionTarget || !versionDeleteTarget) return
    setVersionBusy(versionDeleteTarget.id)
    try {
      await api.delete(
        `/nodes/${encodeURIComponent(versionTarget.id)}/versions/${encodeURIComponent(versionDeleteTarget.id)}`,
      )
      setVersionDeleteTarget(null)
      await loadVersions(versionTarget)
      notify(t('files.versionDeleted'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setVersionBusy(null)
    }
  }

  async function favoriteNode(node: Node) {
    try {
      await api.put(`/nodes/${encodeURIComponent(node.id)}/favorite`)
      notify(t('files.addedToFavorites'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  function jumpTo(index: number) {
    onNavigateFolder(crumbs[index].id)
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
      notify(t('files.folderCreated'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(false)
    }
  }

  function beginTransfer(kind: TransferKind) {
    if (!selection.selected.size) return
    setTransferKind(kind)
    setTransferIds([...selection.selected])
    setDestinationTrail([rootCrumb])
  }

  function closeTransfer() {
    if (busy) return
    setTransferKind(null)
    setTransferIds([])
    setDestinationTrail([rootCrumb])
  }

  async function completeTransfer() {
    if (!transferKind || !transferIds.length) return
    setBusy(true)
    try {
      const response = await api.post<{ items: BatchNodeResult[] }>(
        `/nodes/batch/${transferKind}`,
        { ids: transferIds, parent_id: destination.id },
      )
      const succeeded = response.items.filter((item) => item.success).length
      const failed = response.items.length - succeeded
      selection.clear()
      setReload((value) => value + 1)
      setTransferKind(null)
      setTransferIds([])
      setDestinationTrail([rootCrumb])
      if (failed) {
        notify(t('files.batchTransferPartial', [succeeded, failed]), 'error')
      } else {
        notify(t(
          transferKind === 'copy' ? 'files.itemsCopied' : 'files.itemsMoved',
          [succeeded],
        ))
      }
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(false)
    }
  }

  async function uploadDirectory(files: File[]) {
    if (!files.length) return
    setBusy(true)
    try {
      const children = new Map<string, Node[]>()
      const folders = new Map<string, string>()
      const listChildren = async (parentId: string | null) => {
        const key = parentId ?? ''
        const cached = children.get(key)
        if (cached) return cached
        const query = parentId ? `?parent_id=${encodeURIComponent(parentId)}` : ''
        const result = await api.get<{ items: Node[] }>(`/nodes${query}`)
        children.set(key, result.items)
        return result.items
      }
      const ensureFolder = async (parentId: string | null, name: string): Promise<string> => {
        const key = `${parentId ?? ''}\u0000${name.toLocaleLowerCase()}`
        const cached = folders.get(key)
        if (cached) return cached
        let node = (await listChildren(parentId)).find(
          (item) => item.kind === 'folder' && item.name.toLocaleLowerCase() === name.toLocaleLowerCase(),
        )
        if (!node) {
          node = await api.post<Node>('/nodes/folders', { parent_id: parentId, name })
          children.delete(parentId ?? '')
        }
        folders.set(key, node.id)
        return node.id
      }
      const groups = new Map<string | null, File[]>()
      for (const file of files) {
        const relative = (file.webkitRelativePath || file.name).split('/').filter(Boolean)
        let parentId = current.id
        for (const folder of relative.slice(0, -1)) {
          parentId = await ensureFolder(parentId, folder)
        }
        const group = groups.get(parentId) ?? []
        group.push(file)
        groups.set(parentId, group)
      }
      for (const [parentId, group] of groups) {
        await uploader.uploadFiles(group, { parentId })
      }
      notify(t('files.folderUploadFinished', [files.length]))
      setReload((value) => value + 1)
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(false)
    }
  }

  async function downloadSelected() {
    if (!selection.selected.size) return
    const ids = [...selection.selected]
    const selectedNodes = items.filter((node) => selection.selected.has(node.id))
    const suggestedName = selectedNodes.length === 1
      ? `${selectedNodes[0].name}.zip`
      : 'RDrive-archive.zip'
    const picker = (window as typeof window & { showSaveFilePicker?: SaveFilePicker })
      .showSaveFilePicker
    let handle: WritableFileHandle | null = null
    if (picker) {
      try {
        handle = await picker({ suggestedName })
      } catch (cause) {
        if (cause instanceof DOMException && cause.name === 'AbortError') return
        notify(errorMessage(cause), 'error')
        return
      }
    }
    setBusy(true)
    try {
      const response = await fetch('/api/v1/nodes/archive/download', {
        method: 'POST',
        credentials: 'include',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ids }),
      })
      if (!response.ok) {
        const payload = await response.json().catch(() => null)
        throw new ApiError(
          payload?.error?.message ?? t('files.unableToDownloadArchive'),
          payload?.error?.code,
          response.status,
        )
      }
      if (handle && response.body) {
        await response.body.pipeTo(await handle.createWritable())
      } else {
        const url = URL.createObjectURL(await response.blob())
        const anchor = document.createElement('a')
        anchor.href = url
        anchor.download = suggestedName
        anchor.click()
        setTimeout(() => URL.revokeObjectURL(url), 1000)
      }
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
      notify(t('files.nameUpdated'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(false)
    }
  }

  async function removeSelected() {
    if (!selection.selected.size) return
    const ids = [...selection.selected]
    setBusy(true)
    try {
      await api.post('/nodes/batch/trash', { ids })
      selection.clear()
      setReload((value) => value + 1)
      notify(t('files.movedItemsToTrash', [ids.length]))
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
      notify(t('files.movedToTrash'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function createShare() {
    if (!shareTargets.length) return
    setBusy(true)
    try {
      const expires_at = shareHours === 'never'
        ? null
        : new Date(Date.now() + Number(shareHours) * 3600_000).toISOString()
      const singleTarget = shareTargets.length === 1 ? shareTargets[0] : null
      const upload = shareUploadEnabled && singleTarget?.kind === 'folder'
        ? {
            allowed_extensions: shareUploadExtensions
              .split(/[\s,]+/)
              .map((value) => value.trim().replace(/^\./, '').toLowerCase())
              .filter(Boolean),
            max_files: shareUploadMaxFiles ? Number(shareUploadMaxFiles) : null,
            max_file_size: shareUploadMaxFileMb
              ? Math.round(Number(shareUploadMaxFileMb) * 1024 * 1024)
              : null,
            max_total_size: shareUploadMaxTotalMb
              ? Math.round(Number(shareUploadMaxTotalMb) * 1024 * 1024)
              : null,
          }
        : undefined
      const link = await api.post<AccessLink>('/shares', {
        node_id: singleTarget?.id ?? null,
        node_ids: shareTargets.length > 1 ? shareTargets.map((node) => node.id) : null,
        password: sharePassword || null,
        expires_at,
        max_views: null,
        max_downloads: shareLimit ? Number(shareLimit) : null,
        permissions: ['preview', 'download'],
        upload,
      })
      setCreatedLink(link)
      notify(t('files.shareLinkCreated'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(false)
    }
  }

  function closeShare() {
    setShareTargets([])
    setCreatedLink(null)
    setSharePassword('')
    setShareLimit('')
    setShareHours('24')
    setShareUploadEnabled(false)
    setShareUploadExtensions('')
    setShareUploadMaxFiles('')
    setShareUploadMaxFileMb('')
    setShareUploadMaxTotalMb('')
  }

  const uploadDrop = uploadDropHandlers((files) => void uploader.uploadFiles(files))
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
        <div className="grid flex-1 place-items-center" role="status" aria-label={t('files.openingFolder')}>
          <Spinner className="text-primary" />
        </div>
      </ViewShell>
    )
  }

  return (
    <ViewShell>
      <ToolbarRow>
        <FileBreadcrumbs crumbs={crumbs} onJump={jumpTo} rootLabel={t('files.mySpace')} />

        <ToolbarActions>
          {selection.selected.size > 0 && (
            <>
              <Button
                variant="outline"
                size="sm"
                onClick={beginShareSelected}
                disabled={busy}
              >
                <ShareNetwork data-icon="inline-start" />
                <span className="hidden sm:inline">{t('files.shareSelected')}</span>
              </Button>
              <Button
                variant="outline"
                size="sm"
                onClick={() => void downloadSelected()}
                disabled={busy}
              >
                <DownloadSimple data-icon="inline-start" />
                <span className="hidden sm:inline">{t('files.download')}</span>
              </Button>
              <Button
                variant="outline"
                size="sm"
                onClick={() => beginTransfer('copy')}
                disabled={busy}
              >
                <Copy data-icon="inline-start" />
                <span className="hidden sm:inline">{t('files.copy')}</span>
              </Button>
              <Button
                variant="outline"
                size="sm"
                onClick={() => beginTransfer('move')}
                disabled={busy}
              >
                <FolderOpen data-icon="inline-start" />
                <span className="hidden sm:inline">{t('files.move')}</span>
              </Button>
              <Button
                variant="destructive"
                size="sm"
                onClick={() => void removeSelected()}
                disabled={busy}
              >
                <Trash data-icon="inline-start" />
                <span className="hidden sm:inline">{t('files.deleteSelected', [selection.selected.size])}</span>
              </Button>
            </>
          )}
          <div className="relative flex items-center">
            <MagnifyingGlass
              size={15}
              className="pointer-events-none absolute left-2.5 text-muted-foreground"
            />
            <Input
              value={search}
              onChange={(event) => setSearch(event.target.value)}
              placeholder={t('files.searchThisSpace')}
              aria-label={t('files.searchThisSpace')}
              className="h-8 w-28 border-0 bg-secondary pl-8 shadow-none focus-visible:ring-1 sm:w-40 md:w-52"
            />
          </div>
          <Select value={sort} onValueChange={(value) => setSort(value as FilesSort)}>
            <SelectTrigger
              className="hidden h-8 w-[104px] shadow-none sm:flex"
              aria-label={t('files.sortBy')}
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem value="name">{t('files.byName')}</SelectItem>
                <SelectItem value="updated_at">{t('files.byTime')}</SelectItem>
                <SelectItem value="size">{t('files.bySize')}</SelectItem>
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
            aria-label={t('files.fileLayout')}
          >
            <ToggleGroupItem value="list" aria-label={t('files.listView')} title={t('files.listView')}>
              <ListBullets />
            </ToggleGroupItem>
            <ToggleGroupItem value="grid" aria-label={t('files.gridView')} title={t('files.gridView')}>
              <SquaresFour />
            </ToggleGroupItem>
          </ToggleGroup>
          <Button variant="ghost" size="sm" onClick={() => setNewFolderOpen(true)}>
            <FolderPlus data-icon="inline-start" />
            <span className="hidden md:inline">{t('files.newFolder')}</span>
          </Button>
          <Button
            variant="ghost"
            size="sm"
            disabled={busy}
            onClick={() => {
              if (folderInputRef.current) folderInputRef.current.value = ''
              folderInputRef.current?.click()
            }}
          >
            <FolderOpen data-icon="inline-start" />
            <span className="hidden lg:inline">{t('files.uploadFolder')}</span>
          </Button>
          <Button size="sm" onClick={() => uploader.openPicker()} {...uploadDrop}>
            <UploadSimple data-icon="inline-start" />
            <span className="hidden sm:inline">{t('files.uploadFiles')}</span>
          </Button>
        </ToolbarActions>
      </ToolbarRow>

      <FileBrowser
        directory={directory}
        uploader={uploader}
        selection={selection}
        viewMode={viewMode}
        onOpen={openNode}
        actions={{
          downloadBase: '/nodes',
          canPreview: (node) => isTextPreviewable(node.name, node.mime_type),
          onPreview: (node) => void openPreview(node),
          onShare: beginShare,
          onFavorite: (node) => void favoriteNode(node),
          onVersions: (node) => void openVersionHistory(node),
          onRename: beginRename,
          onTrash: (node) => void moveToTrash(node),
        }}
        uploadLabel={(name) => t('files.uploading', [name])}
        footerNote={<>{t('files.versionedObjectsRecoverableDeletion')}</>}
        empty={(
          <EmptyState
            icon={current.id ? FolderOpen : FolderPlus}
            title={search
              ? t('files.noMatchingResults')
              : current.id ? t('files.thisFolderIsEmpty') : t('files.yourSpaceStartsWithTheFirstFile')}
            description={search
              ? t('files.tryAnotherKeywordOrGoUpToContinueBrowsing')
              : t('files.uploadFilesOrCreateAFolderContentUsesTheUnifiedVersionAndSync')}
            action={!search && (
              <Button
                size="sm"
                onClick={() => uploader.openPicker()}
                {...uploadDrop}
              >
                <UploadSimple data-icon="inline-start" />
                {[' ', t('files.chooseFile'), ' ']}</Button>
            )}
          />
        )}
      />

      <input
        ref={folderInputRef}
        type="file"
        multiple
        className="hidden"
        onChange={(event) => {
          const files = event.target.files ? Array.from(event.target.files) : []
          void uploadDirectory(files)
        }}
      />

      <Modal
        open={Boolean(transferKind)}
        title={t(transferKind === 'move' ? 'files.moveItems' : 'files.copyItems', [transferIds.length])}
        description={t('files.chooseDestinationFolder')}
        onClose={closeTransfer}
        footer={(
          <>
            <Button variant="ghost" onClick={closeTransfer} disabled={busy}>
              {[' ', t('files.cancel'), ' ']}</Button>
            <Button onClick={() => void completeTransfer()} disabled={busy}>
              {busy && <Spinner data-icon="inline-start" />}
              {[' ', t(transferKind === 'move' ? 'files.moveHere' : 'files.copyHere'), ' ']}</Button>
          </>
        )}
      >
        <div className="flex min-h-60 flex-col gap-3">
          <div className="flex items-center gap-2 rounded-lg bg-muted/55 px-3 py-2 text-sm">
            {destinationTrail.length > 1 && (
              <Button
                variant="ghost"
                size="icon-sm"
                aria-label={t('files.parentFolder')}
                onClick={() => setDestinationTrail((trail) => trail.slice(0, -1))}
              >
                <FolderOpen />
              </Button>
            )}
            <span className="truncate">{destination.name}</span>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto rounded-lg border border-border/70">
            {destinationDirectory.items.filter((node) => node.kind === 'folder').map((node) => (
              <button
                key={node.id}
                type="button"
                className="flex w-full items-center gap-2.5 border-b border-border/50 px-3 py-2.5 text-left text-sm last:border-b-0 hover:bg-muted/55"
                onClick={() => setDestinationTrail((trail) => [...trail, { id: node.id, name: node.name }])}
              >
                <FolderOpen className="size-4 text-muted-foreground" />
                <span className="truncate">{node.name}</span>
              </button>
            ))}
            {!destinationDirectory.loading
              && !destinationDirectory.items.some((node) => node.kind === 'folder') && (
                <div className="grid min-h-36 place-items-center text-xs text-muted-foreground">
                  {t('files.noFoldersHere')}
                </div>
              )}
          </div>
        </div>
      </Modal>

      <Modal
        open={newFolderOpen}
        title={t('files.newFolder')}
        description={t('files.foldersAreLogicalNodesInTheCurrentNamespace')}
        onClose={() => setNewFolderOpen(false)}
        footer={(
          <>
            <Button variant="ghost" onClick={() => setNewFolderOpen(false)}>
              {[' ', t('files.cancel'), ' ']}</Button>
            <Button
              onClick={() => void createFolder()}
              disabled={busy || !newFolderName.trim()}
            >
              {[' ', t('files.create'), ' ']}</Button>
          </>
        )}
      >
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor="new-folder-name">{t('files.name')}</FieldLabel>
            <Input
              id="new-folder-name"
              value={newFolderName}
              onChange={(event) => setNewFolderName(event.target.value)}
              placeholder={t('files.forExampleProjectFiles')}
              autoFocus
              onKeyDown={(event) => event.key === 'Enter' && void createFolder()}
            />
          </Field>
        </FieldGroup>
      </Modal>

      <Modal
        open={Boolean(renameTarget)}
        title={t('files.rename')}
        onClose={() => setRenameTarget(null)}
        footer={(
          <>
            <Button variant="ghost" onClick={() => setRenameTarget(null)}>
              {[' ', t('files.cancel'), ' ']}</Button>
            <Button onClick={() => void rename()} disabled={busy || !renameValue.trim()}>
              {[' ', t('files.save'), ' ']}</Button>
          </>
        )}
      >
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor="rename-value">{t('files.newName')}</FieldLabel>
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
        open={shareTargets.length > 0}
        title={createdLink
          ? t('files.shareLinkReady')
          : shareTargets.length === 1
            ? t('files.share', [shareTargets[0].name])
            : t('files.shareItems', [String(shareTargets.length)])}
        description={
          createdLink
            ? t('files.theLinkPasswordIsNeverIncludedInTheUrlVisitorsReceiveShortLived')
            : t('files.setAnOptionalPasswordExpiryAndDownloadLimit')
        }
        onClose={closeShare}
        footer={createdLink ? (
          <Button onClick={closeShare}>{t('files.done')}</Button>
        ) : (
          <>
            <Button variant="ghost" onClick={closeShare}>
              {[' ', t('files.cancel'), ' ']}</Button>
            <Button onClick={() => void createShare()} disabled={busy}>
              {busy && <Spinner data-icon="inline-start" />}
              {[' ', t('files.createLink'), ' ']}</Button>
          </>
        )}
      >
        {createdLink ? (
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor="share-url">{t('files.accessLink')}</FieldLabel>
              <div className="flex items-center gap-2">
                <Input id="share-url" readOnly value={sharedUrl} className="font-mono text-xs" />
                <Button
                  variant="outline"
                  onClick={() => {
                    void navigator.clipboard.writeText(sharedUrl)
                    notify(t('files.linkCopied'))
                  }}
                >
                  <Copy data-icon="inline-start" />
                  {[' ', t('files.copy'), ' ']}</Button>
              </div>
            </Field>
          </FieldGroup>
        ) : (
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor="share-password">{t('files.accessPasswordOptional')}</FieldLabel>
              <Input
                id="share-password"
                type="password"
                value={sharePassword}
                onChange={(event) => setSharePassword(event.target.value)}
                placeholder={t('files.leaveBlankForNoPassword')}
              />
            </Field>
            <div className="grid grid-cols-2 gap-3">
              <Field>
                <FieldLabel htmlFor="share-duration">{t('files.expires')}</FieldLabel>
                <Select value={shareHours} onValueChange={setShareHours}>
                  <SelectTrigger id="share-duration" className="w-full">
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
              <Field>
                <FieldLabel htmlFor="share-limit">{t('files.downloadLimit')}</FieldLabel>
                <Input
                  id="share-limit"
                  type="number"
                  min="1"
                  value={shareLimit}
                  onChange={(event) => setShareLimit(event.target.value)}
                  placeholder={t('files.unlimited')}
                />
              </Field>
            </div>
            {shareTargets.length === 1 && shareTargets[0].kind === 'folder' && (
              <div className="rounded-xl border border-border/70 bg-muted/25 p-3.5">
                <div className="flex items-center justify-between gap-4">
                  <div className="min-w-0">
                    <div className="text-sm font-medium">{t('files.collectUploads')}</div>
                    <p className="mt-0.5 text-xs text-muted-foreground">
                      {t('files.allowVisitorsToUploadIntoThisFolderWithoutSeeingExistingFiles')}
                    </p>
                  </div>
                  <Switch
                    checked={shareUploadEnabled}
                    onCheckedChange={setShareUploadEnabled}
                    aria-label={t('files.collectUploads')}
                  />
                </div>
                {shareUploadEnabled && (
                  <div className="mt-3 grid gap-3 sm:grid-cols-2">
                    <Field className="sm:col-span-2">
                      <FieldLabel htmlFor="share-upload-extensions">
                        {t('files.allowedExtensionsOptional')}
                      </FieldLabel>
                      <Input
                        id="share-upload-extensions"
                        value={shareUploadExtensions}
                        onChange={(event) => setShareUploadExtensions(event.target.value)}
                        placeholder="jpg, png, pdf"
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="share-upload-files">
                        {t('files.maximumFiles')}
                      </FieldLabel>
                      <Input
                        id="share-upload-files"
                        type="number"
                        min="1"
                        value={shareUploadMaxFiles}
                        onChange={(event) => setShareUploadMaxFiles(event.target.value)}
                        placeholder={t('files.unlimited')}
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="share-upload-file-size">
                        {t('files.maxFileSizeMb')}
                      </FieldLabel>
                      <Input
                        id="share-upload-file-size"
                        type="number"
                        min="1"
                        value={shareUploadMaxFileMb}
                        onChange={(event) => setShareUploadMaxFileMb(event.target.value)}
                        placeholder={t('files.unlimited')}
                      />
                    </Field>
                    <Field>
                      <FieldLabel htmlFor="share-upload-total-size">
                        {t('files.totalCapacityMb')}
                      </FieldLabel>
                      <Input
                        id="share-upload-total-size"
                        type="number"
                        min="1"
                        value={shareUploadMaxTotalMb}
                        onChange={(event) => setShareUploadMaxTotalMb(event.target.value)}
                        placeholder={t('files.unlimited')}
                      />
                    </Field>
                  </div>
                )}
              </div>
            )}
          </FieldGroup>
        )}
      </Modal>

      <Modal
        open={Boolean(versionTarget)}
        title={t('files.versions')}
        description={t('files.versionRetentionNotice', [versionTarget?.name ?? ''])}
        onClose={() => {
          if (!versionBusy) {
            setVersionTarget(null)
            setVersions([])
          }
        }}
        contentClassName="sm:max-w-2xl"
        footer={(
          <Button variant="ghost" onClick={() => setVersionTarget(null)} disabled={Boolean(versionBusy)}>
            {t('files.close')}
          </Button>
        )}
      >
        {versionsLoading ? (
          <div className="flex h-40 items-center justify-center gap-2 text-sm text-muted-foreground">
            <Spinner />
            {t('files.loading')}
          </div>
        ) : versions.length === 0 ? (
          <div className="grid h-40 place-items-center text-sm text-muted-foreground">
            {t('files.noVersionHistory')}
          </div>
        ) : (
          <div className="max-h-[56vh] space-y-2 overflow-y-auto pr-1">
            {versions.map((version) => (
              <div
                key={version.id}
                className="flex items-center gap-3 rounded-xl border border-border/60 bg-card/70 px-4 py-3"
              >
                <div className="grid size-9 shrink-0 place-items-center rounded-lg bg-muted/70 text-muted-foreground">
                  <ClockCounterClockwise className="size-4" />
                </div>
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-sm font-medium">v{version.version}</span>
                    {version.current && <Badge variant="secondary">{t('files.currentVersion')}</Badge>}
                    {version.published && <Badge variant="outline">{t('files.publishedVersion')}</Badge>}
                  </div>
                  <div className="mt-0.5 truncate text-xs text-muted-foreground">
                    {formatDate(version.created_at)} · {formatBytes(version.size_bytes)} · {version.mime_type}
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-1">
                  <Button variant="ghost" size="icon-sm" asChild aria-label={t('files.download')}>
                    <a
                      href={`/api/v1/nodes/${encodeURIComponent(versionTarget?.id ?? '')}/versions/${encodeURIComponent(version.id)}/content`}
                    >
                      <DownloadSimple />
                    </a>
                  </Button>
                  {!version.current && (
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={Boolean(versionBusy)}
                      onClick={() => void restoreVersion(version)}
                    >
                      {versionBusy === version.id
                        ? <Spinner />
                        : <ArrowCounterClockwise data-icon="inline-start" />}
                      <span className="hidden md:inline">{t('files.restoreVersion')}</span>
                    </Button>
                  )}
                  {!version.current && !version.published && (
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      disabled={Boolean(versionBusy)}
                      aria-label={t('files.deleteVersion')}
                      onClick={() => setVersionDeleteTarget(version)}
                    >
                      <Trash />
                    </Button>
                  )}
                </div>
              </div>
            ))}
          </div>
        )}
      </Modal>

      <Modal
        open={Boolean(versionDeleteTarget)}
        title={t('files.deleteVersionTitle')}
        description={t('files.deleteVersionDescription')}
        onClose={() => {
          if (!versionBusy) setVersionDeleteTarget(null)
        }}
        footer={(
          <>
            <Button
              variant="ghost"
              onClick={() => setVersionDeleteTarget(null)}
              disabled={Boolean(versionBusy)}
            >
              {t('files.cancel')}
            </Button>
            <Button variant="destructive" onClick={() => void deleteVersion()} disabled={Boolean(versionBusy)}>
              {versionBusy && <Spinner data-icon="inline-start" />}
              {t('files.deleteVersion')}
            </Button>
          </>
        )}
      >
        <div className="rounded-xl bg-muted/55 px-4 py-3 text-sm">
          v{versionDeleteTarget?.version} · {versionDeleteTarget && formatDate(versionDeleteTarget.created_at)}
        </div>
      </Modal>

      <Modal
        open={Boolean(previewTarget)}
        title={previewTarget?.name ?? t('files.filePreview')}
        description={
          previewFormat && previewTarget
            ? `${previewFormat.label} · ${formatBytes(previewTarget.size_bytes)}`
            : undefined
        }
        onClose={closePreview}
        contentClassName="sm:max-w-4xl"
        footer={<Button onClick={closePreview}>{t('files.close')}</Button>}
      >
        <div className="h-[62vh] min-h-72 w-full min-w-0 overflow-hidden rounded-xl border border-border bg-card">
          {previewLoading ? (
            <div className="flex h-full items-center justify-center gap-2 text-sm text-muted-foreground">
              <Spinner />
              {[' ', t('files.loadingFile'), ' ']}</div>
          ) : previewError ? (
            <div className="grid h-full place-items-center p-4">
              <Alert variant="destructive" className="max-w-md">
                <WarningCircle />
                <AlertTitle>{t('files.previewUnavailable')}</AlertTitle>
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

    </ViewShell>
  )
}
