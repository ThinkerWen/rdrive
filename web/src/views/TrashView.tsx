import { t } from '@/i18n'
import { ArrowCounterClockwise, Trash } from '@phosphor-icons/react'
import { useEffect, useState } from 'react'
import { api } from '@/api'
import { EmptyState } from '@/components/EmptyState'
import { NodeFileIcon } from '@/components/FileIcon'
import { IconAction } from '@/components/IconAction'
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
import { Skeleton } from '@/components/ui/skeleton'
import { useServerEvents } from '@/lib/server-events'
import type { Node } from '@/types'
import { errorMessage, formatBytes, formatDate } from '@/utils'

interface TrashViewProps {
  notify: (message: string, tone?: 'success' | 'error') => void
}

export function TrashView({ notify }: TrashViewProps) {
  const [items, setItems] = useState<Node[]>([])
  const [loading, setLoading] = useState(true)
  const [reload, setReload] = useState(0)
  const [busy, setBusy] = useState(false)
  const [purgeTarget, setPurgeTarget] = useState<Node[] | null>(null)

  useServerEvents(['node'], () => {
    setReload((value) => value + 1)
  }, 180, (event) => event.payload.space !== 'private')

  useEffect(() => {
    let active = true
    api.get<{ items: Node[] }>('/trash')
      .then((result) => active && setItems(result.items))
      .catch((cause) => active && notify(errorMessage(cause), 'error'))
      .finally(() => active && setLoading(false))
    return () => {
      active = false
    }
  }, [reload])

  async function restore(id: string) {
    try {
      await api.post('/trash/restore', { ids: [id] })
      setReload((value) => value + 1)
      notify(t('trash.restoredToOriginalLocation'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function confirmPurge() {
    if (!purgeTarget?.length) return
    const ids = purgeTarget.map((item) => item.id)
    setBusy(true)
    try {
      await api.post('/trash/purge', { ids })
      setPurgeTarget(null)
      setReload((value) => value + 1)
      notify(t('trash.permanentlyDeletedItems', [ids.length]))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(false)
    }
  }

  return (
    <ViewShell>
      <ToolbarRow>
        <ToolbarCard>
          <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-destructive/10 text-destructive">
            <Trash weight="fill" size={18} />
          </span>
          <h1 className="shrink-0 text-sm font-semibold">{t('trash.trash')}</h1>
          <span className="truncate text-xs text-muted-foreground">
            {[' ', t('trash.recoverableUntilPermanentlyDeleted'), ' ']}</span>
        </ToolbarCard>
        {items.length > 0 && (
          <ToolbarActions>
            <Button
              variant="destructive"
              size="sm"
              disabled={busy}
              onClick={() => setPurgeTarget(items)}
            >
              <Trash data-icon="inline-start" />
              <span className="hidden sm:inline">{t('trash.emptyTrash')}</span>
            </Button>
          </ToolbarActions>
        )}
      </ToolbarRow>

      <Surface>
        <div className="flex h-9 shrink-0 items-center gap-3 border-b border-border bg-muted/35 px-4 text-[11px] font-medium text-muted-foreground">
          <div className="flex-1">{t('trash.name')}</div>
          <div className="hidden w-20 text-right sm:block">{t('trash.size')}</div>
          <div className="hidden w-36 md:block">{t('trash.deleted')}</div>
          <div className="w-28 text-right">{t('trash.actions')}</div>
        </div>

        <div className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto">
          {loading ? (
            <div className="flex flex-col">
              {[0, 1, 2].map((value) => (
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
          ) : items.length === 0 ? (
            <EmptyState
              icon={ArrowCounterClockwise}
              title={t('trash.trashIsEmpty')}
              description={t('trash.deletedFilesArriveHereFirstAndCanBeRestoredUntilPermanently')}
            />
          ) : (
            <div className="flex flex-col">
              {items.map((node) => (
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
                            {node.kind === 'folder' ? t('trash.folder') : node.mime_type}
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
                          <span className="hidden sm:inline">{t('trash.restore')}</span>
                        </Button>
                        <IconAction
                          label={t('trash.deletePermanently')}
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
                        {[' ', t('trash.restore'), ' ']}</ContextMenuItem>
                      <ContextMenuItem variant="destructive" onSelect={() => setPurgeTarget([node])}>
                        <Trash data-icon="inline-start" />
                        {[' ', t('trash.deletePermanently'), ' ']}</ContextMenuItem>
                    </ContextMenuGroup>
                  </ContextMenuContent>
                </ContextMenu>
              ))}
            </div>
          )}
        </div>

        <footer className="flex h-9 shrink-0 items-center justify-between border-t border-border px-4 text-[11px] text-muted-foreground">
          <span>{items.length} {[' ', t('trash.items')]}</span>
          <span className="hidden sm:inline">{t('trash.unreferencedObjectsAreReclaimedAfterAGracePeriod')}</span>
        </footer>
      </Surface>

      <AlertDialog
        open={Boolean(purgeTarget)}
        onOpenChange={(open) => !open && setPurgeTarget(null)}
      >
        <AlertDialogContent className="sm:max-w-md">
          <AlertDialogHeader>
            <AlertDialogTitle>{t('trash.deletePermanently2')}</AlertDialogTitle>
            <AlertDialogDescription>
              {purgeTarget?.length === 1
                ? t('trash.willBePermanentlyDeletedThisCannotBeUndone', [purgeTarget[0].name])
                : t('trash.itemsInTrashWillBePermanentlyDeletedThisCannotBeUndone', [purgeTarget?.length ?? 0])}
              {[' ', t('trash.unreferencedImmutableObjectsReleaseQuotaAfterAGracePeriod'), ' ']}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={busy}>{t('trash.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              disabled={busy}
              onClick={() => void confirmPurge()}
            >
              {[' ', t('trash.deletePermanently'), ' ']}</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </ViewShell>
  )
}
