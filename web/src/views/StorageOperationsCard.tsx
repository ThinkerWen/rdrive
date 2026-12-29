import {
  ArrowsClockwise,
  ArrowRight,
  CheckCircle,
  CloudArrowUp,
  HardDrives,
  Images,
  MagnifyingGlass,
  WarningCircle,
} from '@phosphor-icons/react'
import { useEffect, useRef, useState } from 'react'
import { api } from '@/api'
import { Modal } from '@/components/Modal'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card'
import { Separator } from '@/components/ui/separator'
import { Spinner } from '@/components/ui/spinner'
import { Switch } from '@/components/ui/switch'
import type { MessageKey } from '@/i18n'
import { useTranslation } from '@/i18n/react'
import type { StorageSettingsView } from '@/types'
import { errorMessage, formatBytes } from '@/utils'

interface UsageCategory {
  category: string
  bytes: number
  objects: number
}

interface UsageBackend {
  storage_id: string
  bytes: number
  objects: number
  categories: UsageCategory[]
}

interface UsageReport {
  generated_at: string
  total_bytes: number
  total_objects: number
  backends: UsageBackend[]
}

interface StorageIssue {
  kind: string
  object_kind: string | null
  object_id: string | null
  storage_id: string | null
  storage_key: string | null
  message: string
}

interface IntegrityReport {
  generated_at: string
  checked_objects: number
  verified_checksums: boolean
  healthy_objects: number
  missing_objects: number
  size_mismatches: number
  checksum_mismatches: number
  issues: StorageIssue[]
}

interface MigrationJob {
  id: string
  state: 'queued' | 'running' | 'completed' | 'failed' | 'cancelled'
  target_storage_id: string
  total_objects: number
  processed_objects: number
  migrated_objects: number
  migrated_bytes: number
  skipped_objects: number
  failed_objects: number
  cancel_requested: boolean
  last_error: string | null
  created_at: string
  updated_at: string
  finished_at: string | null
  failures: StorageIssue[]
}

interface RebuildReport {
  queued_assets: number
  removed_derivatives: number
}

const CATEGORY_LABEL: Record<string, MessageKey> = {
  current_content: 'ops.currentFiles',
  historical_versions: 'ops.versionHistory',
  trash: 'ops.trash',
  derivatives: 'ops.derivedResources',
  avatars: 'ops.avatars',
  upload_staging: 'ops.uploadStaging',
  migration_copies: 'ops.migrationCopies',
  reclaimable: 'ops.pendingCleanup',
  other: 'ops.other',
}

const MIGRATION_STATE_LABEL: Record<MigrationJob['state'], MessageKey> = {
  queued: 'ops.migrationState.queued',
  running: 'ops.migrationState.running',
  completed: 'ops.migrationState.completed',
  failed: 'ops.migrationState.failed',
  cancelled: 'ops.migrationState.cancelled',
}

type PendingAction = 'migrate' | 'rebuild' | null

interface StorageOperationsCardProps {
  storage: StorageSettingsView
  notify: (message: string, tone?: 'success' | 'error') => void
  onMigrated?: () => void
}

export function StorageOperationsCard({
  storage,
  notify,
  onMigrated,
}: StorageOperationsCardProps) {
  const { t } = useTranslation()
  const [usage, setUsage] = useState<UsageReport | null>(null)
  const [integrity, setIntegrity] = useState<IntegrityReport | null>(null)
  const [migration, setMigration] = useState<MigrationJob | null>(null)
  const [rebuild, setRebuild] = useState<RebuildReport | null>(null)
  const [busy, setBusy] = useState<'usage' | 'check' | 'migrate' | 'rebuild' | null>(null)
  const [verifyChecksums, setVerifyChecksums] = useState(true)
  const [pendingAction, setPendingAction] = useState<PendingAction>(null)
  const notifiedJob = useRef<string | null>(null)

  async function loadUsage() {
    setBusy('usage')
    try {
      setUsage(await api.get<UsageReport>('/admin/maintenance/storage/usage'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(null)
    }
  }

  useEffect(() => {
    void loadUsage()
  }, [storage.backend, storage.has_s3_objects])

  async function loadMigration() {
    try {
      const job = await api.get<MigrationJob | null>(
        '/admin/maintenance/storage/migrations/latest',
      )
      setMigration(job)
      if (
        job &&
        !['queued', 'running'].includes(job.state)
      ) {
        if (notifiedJob.current !== job.id) {
          notifiedJob.current = job.id
          notify(
            job.state === 'completed'
              ? t('ops.migratedObjects', [job.migrated_objects])
              : job.state === 'cancelled'
                ? t('ops.migrationCancelled')
                : t('ops.migrationFinishedWithFailures', [job.failed_objects]),
            job.state === 'completed' ? 'success' : 'error',
          )
          await loadUsage()
          onMigrated?.()
        }
      }
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  useEffect(() => {
    void loadMigration()
  }, [storage.backend])

  useEffect(() => {
    if (!migration || !['queued', 'running'].includes(migration.state)) return
    const timer = window.setInterval(() => void loadMigration(), 1000)
    return () => window.clearInterval(timer)
  }, [migration?.id, migration?.state])

  async function checkStorage() {
    setBusy('check')
    try {
      const report = await api.post<IntegrityReport>('/admin/maintenance/storage/check', {
        verify_checksums: verifyChecksums,
      })
      setIntegrity(report)
      notify(
        report.missing_objects + report.size_mismatches + report.checksum_mismatches === 0
          ? t('ops.integrityCheckPassed')
          : t('ops.integrityCheckFoundIssues'),
        report.missing_objects + report.size_mismatches + report.checksum_mismatches === 0
          ? 'success'
          : 'error',
      )
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(null)
    }
  }

  async function startMigration() {
    setPendingAction(null)
    setBusy('migrate')
    try {
      const job = await api.post<MigrationJob>(
        '/admin/maintenance/storage/migrations',
        {},
      )
      notifiedJob.current = null
      setMigration(job)
      setIntegrity(null)
      notify(t('ops.migrationQueued'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(null)
    }
  }

  async function cancelMigration() {
    if (!migration) return
    try {
      const job = await api.post<MigrationJob>(
        `/admin/maintenance/storage/migrations/${migration.id}/cancel`,
        {},
      )
      setMigration(job)
      notify(t('ops.cancellingMigration'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function retryMigration() {
    if (!migration) return
    try {
      const job = await api.post<MigrationJob>(
        `/admin/maintenance/storage/migrations/${migration.id}/retry`,
        {},
      )
      notifiedJob.current = null
      setMigration(job)
      notify(t('ops.migrationQueued'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function rebuildMedia() {
    setPendingAction(null)
    setBusy('rebuild')
    try {
      const report = await api.post<RebuildReport>('/admin/maintenance/media/rebuild', {})
      setRebuild(report)
      notify(t('ops.mediaRebuildQueued', [report.queued_assets]))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(null)
    }
  }

  const targetName =
    storage.backend === 's3' ? t('settings.s3CompatibleStorage') : t('settings.localDisk')
  const issueCount = integrity
    ? integrity.missing_objects + integrity.size_mismatches + integrity.checksum_mismatches
    : 0

  return (
    <Card>
      <CardHeader>
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="flex flex-col gap-1">
            <CardTitle className="flex items-center gap-2">
              <MagnifyingGlass weight="duotone" />
              {t('ops.storageOperations')}
            </CardTitle>
            <CardDescription>{t('ops.integrityMigrationAndDerivedResources')}</CardDescription>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={busy !== null}
            onClick={() => void loadUsage()}
          >
            {busy === 'usage' ? <Spinner /> : <ArrowsClockwise data-icon="inline-start" />}
            {t('settings.refresh')}
          </Button>
        </div>
      </CardHeader>
      <CardContent className="flex flex-col gap-5">
        {usage && (
          <div className="rounded-xl border bg-muted/20 p-4">
            <div className="flex flex-wrap items-end justify-between gap-3">
              <div>
                <div className="text-xs text-muted-foreground">{t('ops.physicalUsage')}</div>
                <div className="mt-1 text-2xl font-semibold tracking-tight">
                  {formatBytes(usage.total_bytes)}
                </div>
              </div>
              <Badge variant="secondary">
                {t('ops.objectCount', [usage.total_objects])}
              </Badge>
            </div>
            <Separator className="my-4" />
            <div className="flex flex-col gap-4">
              {usage.backends.map((backend) => (
                <div key={backend.storage_id} className="flex flex-col gap-2">
                  <div className="flex items-center justify-between gap-3 text-sm">
                    <span className="flex items-center gap-2 font-medium">
                      {backend.storage_id === 's3' ? (
                        <CloudArrowUp weight="duotone" />
                      ) : (
                        <HardDrives weight="duotone" />
                      )}
                      {backend.storage_id}
                    </span>
                    <span className="tabular-nums text-muted-foreground">
                      {formatBytes(backend.bytes)}
                    </span>
                  </div>
                  <div className="flex flex-wrap gap-2">
                    {backend.categories.map((category) => (
                      <Badge key={category.category} variant="outline" className="gap-1.5 font-normal">
                        <span>{t(CATEGORY_LABEL[category.category] ?? 'ops.other')}</span>
                        <span className="tabular-nums text-muted-foreground">
                          {formatBytes(category.bytes)}
                        </span>
                      </Badge>
                    ))}
                  </div>
                </div>
              ))}
            </div>
          </div>
        )}

        <div className="grid gap-3 sm:grid-cols-2">
          <div className="flex flex-col justify-between gap-4 rounded-xl border p-4">
            <div className="flex items-start justify-between gap-3">
              <div>
                <div className="flex items-center gap-2 font-medium">
                  <CheckCircle weight="duotone" />
                  {t('ops.integrityCheck')}
                </div>
                <div className="mt-1 text-xs text-muted-foreground">
                  {t('ops.checkDatabaseReferencesAndPhysicalObjects')}
                </div>
              </div>
            </div>
            <div className="flex flex-wrap items-center justify-between gap-3">
              <label className="flex items-center gap-2 text-xs text-muted-foreground">
                <Switch checked={verifyChecksums} onCheckedChange={setVerifyChecksums} />
                SHA-256
              </label>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={busy !== null}
                onClick={() => void checkStorage()}
              >
                {busy === 'check' && <Spinner data-icon="inline-start" />}
                {t('ops.runCheck')}
              </Button>
            </div>
          </div>

          <div className="flex flex-col justify-between gap-4 rounded-xl border p-4">
            <div>
              <div className="flex items-center gap-2 font-medium">
                <Images weight="duotone" />
                {t('ops.rebuildMediaPreviews')}
              </div>
              <div className="mt-1 text-xs text-muted-foreground">
                {t('ops.rebuildThumbnailsAndPlaybackDerivatives')}
              </div>
            </div>
            <div className="flex justify-end">
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={busy !== null}
                onClick={() => setPendingAction('rebuild')}
              >
                {busy === 'rebuild' && <Spinner data-icon="inline-start" />}
                {t('ops.rebuild')}
              </Button>
            </div>
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border p-4">
          <div className="flex min-w-0 items-start gap-3">
            <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-accent text-accent-foreground">
              {storage.backend === 's3' ? (
                <CloudArrowUp weight="fill" />
              ) : (
                <HardDrives weight="fill" />
              )}
            </span>
            <div className="min-w-0">
              <div className="font-medium">{t('ops.migrateExistingObjects')}</div>
              <div className="mt-0.5 text-xs text-muted-foreground">
                {t('ops.copyVerifySwitchAndKeepTheOldCopyFor24Hours')}
              </div>
            </div>
          </div>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={
              busy !== null ||
              ['queued', 'running'].includes(migration?.state ?? '')
            }
            onClick={() => setPendingAction('migrate')}
          >
            {busy === 'migrate' ? <Spinner data-icon="inline-start" /> : <ArrowRight data-icon="inline-start" />}
            {t(['queued', 'running'].includes(migration?.state ?? '')
              ? 'ops.migrationInProgress'
              : 'ops.migrateTo', [targetName])}
          </Button>
        </div>

        {integrity && (
          <div className="rounded-xl border bg-muted/20 p-4 text-sm">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="font-medium">{t('ops.integrityCheck')}</span>
              <Badge variant={issueCount === 0 ? 'secondary' : 'destructive'}>
                {issueCount === 0
                  ? t('ops.allHealthy')
                  : t('ops.issueCount', [issueCount])}
              </Badge>
            </div>
            <div className="mt-3 grid grid-cols-2 gap-2 text-xs text-muted-foreground sm:grid-cols-4">
              <span>{t('ops.checkedCount', [integrity.checked_objects])}</span>
              <span>{t('ops.missingCount', [integrity.missing_objects])}</span>
              <span>{t('ops.sizeMismatchCount', [integrity.size_mismatches])}</span>
              <span>{t('ops.checksumMismatchCount', [integrity.checksum_mismatches])}</span>
            </div>
            {integrity.issues.length > 0 && (
              <div className="mt-3 flex flex-col gap-1.5">
                {integrity.issues.slice(0, 5).map((issue, index) => (
                  <div key={`${issue.kind}-${issue.storage_key}-${index}`} className="flex items-start gap-2 text-xs">
                    <WarningCircle className="mt-0.5 shrink-0 text-destructive" />
                    <span className="min-w-0 break-all">{issue.message}</span>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}

        {migration && (
          <div className="rounded-xl border bg-muted/20 p-4 text-sm">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="font-medium">{t('ops.migrationResult')}</span>
                <Badge variant={migration.state === 'failed' || migration.state === 'cancelled'
                  ? 'destructive'
                  : 'secondary'}>
                  {t(MIGRATION_STATE_LABEL[migration.state])}
                </Badge>
              </div>
              <div className="flex items-center gap-2">
                {['queued', 'running'].includes(migration.state) && (
                  <Button type="button" size="sm" variant="ghost"
                    disabled={migration.cancel_requested}
                    onClick={() => void cancelMigration()}>
                    {t('common.cancel')}
                  </Button>
                )}
                {migration.state === 'failed' && migration.failed_objects > 0 && (
                  <Button type="button" size="sm" variant="ghost"
                    onClick={() => void retryMigration()}>
                    {t('ops.retryFailed')}
                  </Button>
                )}
              </div>
            </div>
            <div className="mt-3 h-1.5 overflow-hidden rounded-full bg-muted">
              <div
                className="h-full rounded-full bg-primary transition-[width] duration-500"
                style={{
                  width: `${migration.total_objects === 0
                    ? (['queued', 'running'].includes(migration.state) ? 0 : 100)
                    : Math.round(
                      migration.processed_objects / migration.total_objects * 100,
                    )}%`,
                }}
              />
            </div>
            <div className="mt-3 flex flex-wrap gap-x-5 gap-y-1 text-xs text-muted-foreground">
              <span>{t('ops.processedCount', [
                migration.processed_objects,
                migration.total_objects,
              ])}</span>
              <span>{t('ops.migratedCount', [migration.migrated_objects])}</span>
              <span>{formatBytes(migration.migrated_bytes)}</span>
              <span>{t('ops.skippedCount', [migration.skipped_objects])}</span>
              <span>{t('ops.failedCount', [migration.failed_objects])}</span>
            </div>
            {migration.failures.slice(0, 5).map((failure, index) => (
              <div key={`${failure.object_id}-${index}`} className="mt-2 flex items-start gap-2 text-xs">
                <WarningCircle className="mt-0.5 shrink-0 text-destructive" />
                <span className="min-w-0 break-all">{failure.message}</span>
              </div>
            ))}
          </div>
        )}

        {rebuild && (
          <div className="rounded-xl border bg-muted/20 p-4 text-sm">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <span className="font-medium">{t('ops.mediaRebuildResult')}</span>
              <div className="flex flex-wrap gap-2 text-xs">
                <Badge variant="secondary">{t('ops.queuedCount', [rebuild.queued_assets])}</Badge>
                <Badge variant="outline">
                  {t('ops.removedDerivativesCount', [rebuild.removed_derivatives])}
                </Badge>
              </div>
            </div>
          </div>
        )}
      </CardContent>

      <Modal
        open={pendingAction !== null}
        title={
          pendingAction === 'migrate'
            ? t('ops.migrateObjectsToTarget', [targetName])
            : t('ops.rebuildMediaPreviews')
        }
        description={
          pendingAction === 'migrate'
            ? t('ops.oldCopiesAreKeptFor24HoursBeforeCleanup')
            : t('ops.derivedResourcesWillBeRecreatedInTheBackground')
        }
        onClose={() => setPendingAction(null)}
        footer={
          <>
            <Button type="button" variant="ghost" onClick={() => setPendingAction(null)}>
              {t('common.cancel')}
            </Button>
            <Button
              type="button"
              onClick={() =>
                pendingAction === 'migrate'
                  ? void startMigration()
                  : void rebuildMedia()
              }
            >
              {t('common.confirm')}
            </Button>
          </>
        }
      >
        <div className="rounded-lg bg-muted/40 p-3 text-sm text-muted-foreground">
          {pendingAction === 'migrate'
            ? t('ops.targetBackend', [targetName])
            : t('ops.originalsAreNotChanged')}
        </div>
      </Modal>
    </Card>
  )
}
