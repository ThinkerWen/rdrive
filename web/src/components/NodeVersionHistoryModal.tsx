import {
  ArrowCounterClockwise,
  ClockCounterClockwise,
  DownloadSimple,
  Trash,
} from '@phosphor-icons/react'
import { useEffect, useState } from 'react'
import { api } from '@/api'
import { Modal } from '@/components/Modal'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Spinner } from '@/components/ui/spinner'
import { t } from '@/i18n'
import type { NodeVersion } from '@/types'
import { errorMessage, formatBytes, formatDate } from '@/utils'

interface NodeVersionHistoryModalProps {
  target: { id: string; name: string } | null
  notify: (message: string, tone?: 'success' | 'error') => void
  onClose: () => void
  onChanged?: () => void
}

export function NodeVersionHistoryModal({
  target,
  notify,
  onClose,
  onChanged,
}: NodeVersionHistoryModalProps) {
  const [versions, setVersions] = useState<NodeVersion[]>([])
  const [loading, setLoading] = useState(false)
  const [busy, setBusy] = useState<string | null>(null)
  const [deleteTarget, setDeleteTarget] = useState<NodeVersion | null>(null)
  const nodeId = target?.id ?? null

  useEffect(() => {
    if (!nodeId) return
    let cancelled = false
    setVersions([])
    setLoading(true)
    api
      .get<{ items: NodeVersion[] }>(`/nodes/${encodeURIComponent(nodeId)}/versions`)
      .then((response) => {
        if (!cancelled) setVersions(response.items)
      })
      .catch((cause) => {
        if (cancelled) return
        notify(errorMessage(cause), 'error')
        onClose()
      })
      .finally(() => {
        if (!cancelled) setLoading(false)
      })
    return () => {
      cancelled = true
    }
  }, [nodeId])

  async function loadVersions() {
    if (!nodeId) return
    const response = await api.get<{ items: NodeVersion[] }>(
      `/nodes/${encodeURIComponent(nodeId)}/versions`,
    )
    setVersions(response.items)
  }

  async function restoreVersion(version: NodeVersion) {
    if (!nodeId) return
    setBusy(version.id)
    try {
      await api.post(
        `/nodes/${encodeURIComponent(nodeId)}/versions/${encodeURIComponent(version.id)}/restore`,
      )
      await loadVersions()
      onChanged?.()
      notify(t('files.versionRestored'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(null)
    }
  }

  async function deleteVersion() {
    if (!nodeId || !deleteTarget) return
    setBusy(deleteTarget.id)
    try {
      await api.delete(
        `/nodes/${encodeURIComponent(nodeId)}/versions/${encodeURIComponent(deleteTarget.id)}`,
      )
      setDeleteTarget(null)
      await loadVersions()
      notify(t('files.versionDeleted'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(null)
    }
  }

  return (
    <>
      <Modal
        open={Boolean(target)}
        title={t('files.versions')}
        description={t('files.versionRetentionNotice', [target?.name ?? ''])}
        onClose={() => {
          if (!busy) onClose()
        }}
        contentClassName="sm:max-w-2xl"
        footer={(
          <Button variant="ghost" onClick={onClose} disabled={Boolean(busy)}>
            {t('files.close')}
          </Button>
        )}
      >
        {loading ? (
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
                      href={`/api/v1/nodes/${encodeURIComponent(nodeId ?? '')}/versions/${encodeURIComponent(version.id)}/content`}
                    >
                      <DownloadSimple />
                    </a>
                  </Button>
                  {!version.current && (
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={Boolean(busy)}
                      onClick={() => void restoreVersion(version)}
                    >
                      {busy === version.id
                        ? <Spinner />
                        : <ArrowCounterClockwise data-icon="inline-start" />}
                      <span className="hidden md:inline">{t('files.restoreVersion')}</span>
                    </Button>
                  )}
                  {!version.current && !version.published && (
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      disabled={Boolean(busy)}
                      aria-label={t('files.deleteVersion')}
                      onClick={() => setDeleteTarget(version)}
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
        open={Boolean(deleteTarget)}
        title={t('files.deleteVersionTitle')}
        description={t('files.deleteVersionDescription')}
        onClose={() => {
          if (!busy) setDeleteTarget(null)
        }}
        footer={(
          <>
            <Button
              variant="ghost"
              onClick={() => setDeleteTarget(null)}
              disabled={Boolean(busy)}
            >
              {t('files.cancel')}
            </Button>
            <Button
              variant="destructive"
              onClick={() => void deleteVersion()}
              disabled={Boolean(busy)}
            >
              {busy && <Spinner data-icon="inline-start" />}
              {t('files.deleteVersion')}
            </Button>
          </>
        )}
      >
        <div className="rounded-xl bg-muted/55 px-4 py-3 text-sm">
          v{deleteTarget?.version} · {deleteTarget && formatDate(deleteTarget.created_at)}
        </div>
      </Modal>
    </>
  )
}
