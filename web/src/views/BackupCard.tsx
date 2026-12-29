import {
  ArrowsClockwise,
  CheckCircle,
  Clock,
  CloudArrowUp,
  FloppyDisk,
  HardDrives,
  ShieldCheck,
  WarningCircle,
} from '@phosphor-icons/react'
import { useEffect, useState } from 'react'
import { api } from '@/api'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from '@/components/ui/card'
import { Field, FieldLabel } from '@/components/ui/field'
import { Input } from '@/components/ui/input'
import { Separator } from '@/components/ui/separator'
import { Skeleton } from '@/components/ui/skeleton'
import { Spinner } from '@/components/ui/spinner'
import { Switch } from '@/components/ui/switch'
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group'
import { useTranslation } from '@/i18n/react'
import { errorMessage, formatBytes, formatDate } from '@/utils'

interface BackupSettings {
  enabled: boolean
  interval_hours: number
  retention_count: number
  destination: 'local' | 's3'
  local_directory: string | null
  s3: {
    endpoint: string
    region: string
    bucket: string
    prefix: string
    access_key: string
    secret_key_configured: boolean
  } | null
}

interface BackupRuntimeState {
  last_attempt_at: string | null
  last_success_at: string | null
  last_error: string | null
}

interface BackupSummary {
  id: string
  created_at: string
  database_bytes: number
  object_count: number
  object_bytes: number
  total_bytes: number
  schema_version: string
}

interface BackupStatus {
  settings: BackupSettings
  directory: string
  default_directory: string
  runtime: BackupRuntimeState
  scan_error: string | null
  backups: BackupSummary[]
}

interface BackupVerification {
  id: string
  valid: boolean
  database_ok: boolean
  objects_ok: boolean
  checked_objects: number
  missing_objects: number
  checksum_mismatches: number
  message: string | null
}

interface BackupCardProps {
  notify: (message: string, tone?: 'success' | 'error') => void
}

export function BackupCard({ notify }: BackupCardProps) {
  const { t } = useTranslation()
  const [status, setStatus] = useState<BackupStatus | null>(null)
  const [settings, setSettings] = useState<BackupSettings | null>(null)
  const [loading, setLoading] = useState(true)
  const [saving, setSaving] = useState(false)
  const [creating, setCreating] = useState(false)
  const [verifying, setVerifying] = useState<string | null>(null)
  const [secretKey, setSecretKey] = useState('')
  const [verifications, setVerifications] = useState<Record<string, BackupVerification>>({})

  function applyStatus(next: BackupStatus) {
    setStatus(next)
    setSettings(next.settings)
    setSecretKey('')
  }

  async function load(showSpinner = true) {
    if (showSpinner) setLoading(true)
    try {
      applyStatus(await api.get<BackupStatus>('/admin/maintenance/backups'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      if (showSpinner) setLoading(false)
    }
  }

  useEffect(() => {
    void load()
  }, [])

  async function saveSettings() {
    if (!settings || saving || creating) return
    if (
      !Number.isInteger(settings.interval_hours) ||
      settings.interval_hours < 1 ||
      settings.interval_hours > 168 ||
      !Number.isInteger(settings.retention_count) ||
      settings.retention_count < 1 ||
      settings.retention_count > 30
    ) {
      notify(t('backup.invalidSchedule'), 'error')
      return
    }
    setSaving(true)
    try {
      const next = await api.put<BackupStatus>('/admin/maintenance/backups/settings', {
        ...settings,
        s3: settings.destination === 's3' && settings.s3 ? { ...settings.s3, secret_key: secretKey } : null,
      })
      applyStatus(next)
      if (next.scan_error) notify(t('backup.scanFailed'), 'error')
      else notify(t('backup.settingsSaved'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setSaving(false)
    }
  }

  async function createBackup() {
    if (creating || saving) return
    setCreating(true)
    try {
      const created = await api.post<BackupSummary>('/admin/maintenance/backups', {})
      notify(t('backup.created', [created.id]))
      await load(false)
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setCreating(false)
    }
  }

  async function verifyBackup(id: string) {
    setVerifying(id)
    try {
      const result = await api.post<BackupVerification>(
        `/admin/maintenance/backups/${encodeURIComponent(id)}/verify`,
        {},
      )
      setVerifications((current) => ({ ...current, [id]: result }))
      notify(
        result.valid ? t('backup.verified') : t('backup.verificationFailed'),
        result.valid ? 'success' : 'error',
      )
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setVerifying(null)
    }
  }

  return (
    <Card>
      <CardHeader>
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="flex flex-col gap-1">
            <CardTitle className="flex items-center gap-2">
              <ShieldCheck weight="duotone" />
              {t('backup.title')}
            </CardTitle>
            <CardDescription>{t('backup.description')}</CardDescription>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={loading || creating || saving}
            onClick={() => void load(false)}
          >
            {loading ? <Spinner /> : <ArrowsClockwise data-icon="inline-start" />}
            {t('settings.refresh')}
          </Button>
        </div>
      </CardHeader>
      <CardContent className="flex flex-col gap-5">
        {loading || !settings ? (
          <>
            <Skeleton className="h-24 w-full rounded-xl" />
            <Skeleton className="h-36 w-full rounded-xl" />
          </>
        ) : (
          <>
            <div className="grid gap-4 rounded-xl border p-4 sm:grid-cols-[auto_1fr_1fr] sm:items-end">
              <div className="flex h-9 items-center gap-3">
                <Switch
                  checked={settings.enabled}
                  disabled={saving || creating}
                  onCheckedChange={(enabled) =>
                    setSettings((current) => (current ? { ...current, enabled } : current))
                  }
                />
                <span className="text-sm font-medium">{t('backup.automatic')}</span>
              </div>
              <Field>
                <FieldLabel htmlFor="backup-interval">{t('backup.intervalHours')}</FieldLabel>
                <Input
                  id="backup-interval"
                  type="number"
                  min={1}
                  max={168}
                  value={settings.interval_hours}
                  disabled={saving || creating}
                  onChange={(event) =>
                    setSettings((current) =>
                      current
                        ? { ...current, interval_hours: Number(event.target.value) }
                        : current,
                    )
                  }
                />
              </Field>
              <Field>
                <FieldLabel htmlFor="backup-retention">{t('backup.keepCopies')}</FieldLabel>
                <Input
                  id="backup-retention"
                  type="number"
                  min={1}
                  max={30}
                  value={settings.retention_count}
                  disabled={saving || creating}
                  onChange={(event) =>
                    setSettings((current) =>
                      current
                        ? { ...current, retention_count: Number(event.target.value) }
                        : current,
                    )
                  }
                />
              </Field>
            </div>

            <div className="flex flex-col gap-4 rounded-xl border p-4">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div>
                  <div className="text-sm font-medium">{t('backup.destination')}</div>
                  <div className="mt-1 text-xs text-muted-foreground">
                    {t('backup.destinationDescription')}
                  </div>
                </div>
                <ToggleGroup
                  type="single"
                  value={settings.destination}
                  onValueChange={(value) => {
                    if (value !== 'local' && value !== 's3') return
                    setSettings((current) => current ? {
                      ...current,
                      destination: value,
                      s3: value === 's3' && !current.s3 ? {
                        endpoint: '',
                        region: 'us-east-1',
                        bucket: '',
                        prefix: 'rdrive-backups',
                        access_key: '',
                        secret_key_configured: false,
                      } : current.s3,
                    } : current)
                  }}
                  variant="outline"
                  size="sm"
                  spacing={0}
                >
                  <ToggleGroupItem value="local">
                    <HardDrives />
                    {t('backup.localDirectory')}
                  </ToggleGroupItem>
                  <ToggleGroupItem value="s3">
                    <CloudArrowUp />
                    {t('backup.remoteS3')}
                  </ToggleGroupItem>
                </ToggleGroup>
              </div>

              {settings.destination === 'local' ? (
                <Field>
                  <FieldLabel htmlFor="backup-local-directory">
                    {t('backup.localDirectory')}
                  </FieldLabel>
                  <Input
                    id="backup-local-directory"
                    maxLength={1024}
                    placeholder={status?.default_directory}
                    value={settings.local_directory ?? ''}
                    disabled={saving || creating}
                    onChange={(event) => setSettings((current) => current ? {
                      ...current,
                      local_directory: event.target.value || null,
                    } : current)}
                  />
                  <span className="text-xs text-muted-foreground">
                    {t('backup.emptyUsesServerDefault')}
                  </span>
                </Field>
              ) : settings.s3 && (
                <div className="grid gap-4 sm:grid-cols-2">
                  <Field className="sm:col-span-2">
                    <FieldLabel htmlFor="backup-s3-endpoint">{t('backup.s3Endpoint')}</FieldLabel>
                    <Input
                      id="backup-s3-endpoint"
                      placeholder="https://s3.example.com"
                      value={settings.s3.endpoint}
                      disabled={saving || creating}
                      onChange={(event) => setSettings((current) => current?.s3 ? {
                        ...current,
                        s3: { ...current.s3, endpoint: event.target.value },
                      } : current)}
                    />
                  </Field>
                  <Field>
                    <FieldLabel htmlFor="backup-s3-bucket">{t('backup.s3Bucket')}</FieldLabel>
                    <Input
                      id="backup-s3-bucket"
                      value={settings.s3.bucket}
                      disabled={saving || creating}
                      onChange={(event) => setSettings((current) => current?.s3 ? {
                        ...current,
                        s3: { ...current.s3, bucket: event.target.value },
                      } : current)}
                    />
                  </Field>
                  <Field>
                    <FieldLabel htmlFor="backup-s3-prefix">{t('backup.s3Prefix')}</FieldLabel>
                    <Input
                      id="backup-s3-prefix"
                      value={settings.s3.prefix}
                      disabled={saving || creating}
                      onChange={(event) => setSettings((current) => current?.s3 ? {
                        ...current,
                        s3: { ...current.s3, prefix: event.target.value },
                      } : current)}
                    />
                  </Field>
                  <Field>
                    <FieldLabel htmlFor="backup-s3-region">{t('backup.s3Region')}</FieldLabel>
                    <Input
                      id="backup-s3-region"
                      value={settings.s3.region}
                      disabled={saving || creating}
                      onChange={(event) => setSettings((current) => current?.s3 ? {
                        ...current,
                        s3: { ...current.s3, region: event.target.value },
                      } : current)}
                    />
                  </Field>
                  <Field>
                    <FieldLabel htmlFor="backup-s3-access">{t('backup.s3AccessKey')}</FieldLabel>
                    <Input
                      id="backup-s3-access"
                      value={settings.s3.access_key}
                      disabled={saving || creating}
                      onChange={(event) => setSettings((current) => current?.s3 ? {
                        ...current,
                        s3: { ...current.s3, access_key: event.target.value },
                      } : current)}
                    />
                  </Field>
                  <Field className="sm:col-span-2">
                    <FieldLabel htmlFor="backup-s3-secret">{t('backup.s3SecretKey')}</FieldLabel>
                    <Input
                      id="backup-s3-secret"
                      type="password"
                      autoComplete="new-password"
                      placeholder={settings.s3.secret_key_configured
                        ? t('backup.secretConfigured')
                        : ''}
                      value={secretKey}
                      disabled={saving || creating}
                      onChange={(event) => setSecretKey(event.target.value)}
                    />
                  </Field>
                </div>
              )}
            </div>

            <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border bg-muted/20 p-4">
              <div className="min-w-0">
                <div className="flex items-center gap-2 text-sm font-medium">
                  <Clock weight="duotone" />
                  {t('backup.lastSuccess')}
                  <span className="font-normal text-muted-foreground">
                    {status?.runtime.last_success_at
                      ? formatDate(status.runtime.last_success_at)
                      : t('common.never')}
                  </span>
                </div>
                <code className="mt-2 block truncate text-xs text-muted-foreground">
                  {status?.directory}
                </code>
              </div>
              <Button type="button" size="sm" disabled={creating || saving} onClick={() => void createBackup()}>
                {creating ? <Spinner data-icon="inline-start" /> : <FloppyDisk data-icon="inline-start" />}
                {t('backup.createNow')}
              </Button>
            </div>

            {status?.runtime.last_error && (
              <Alert className="border-destructive/30 bg-destructive/5">
                <WarningCircle className="text-destructive" />
                <AlertDescription className="break-words text-destructive">
                  {status.runtime.last_error}
                </AlertDescription>
              </Alert>
            )}

            {status?.scan_error && (
              <Alert className="border-destructive/30 bg-destructive/5">
                <WarningCircle className="text-destructive" />
                <AlertDescription className="break-words text-destructive">
                  {status.scan_error}
                </AlertDescription>
              </Alert>
            )}

            {status && status.backups.length > 0 ? (
              <div className="overflow-hidden rounded-xl border">
                {status.backups.map((backup, index) => {
                  const verification = verifications[backup.id]
                  return (
                    <div key={backup.id}>
                      {index > 0 && <Separator />}
                      <div className="flex flex-wrap items-center justify-between gap-3 p-4">
                        <div className="min-w-0">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="font-medium">{formatDate(backup.created_at)}</span>
                            <Badge variant="outline">
                              {t('backup.objectCount', [backup.object_count])}
                            </Badge>
                            {verification && (
                              <Badge variant={verification.valid ? 'secondary' : 'destructive'}>
                                {verification.valid
                                  ? t('backup.verified')
                                  : t('backup.verificationFailed')}
                              </Badge>
                            )}
                          </div>
                          <div className="mt-1 flex flex-wrap gap-x-3 gap-y-1 text-xs text-muted-foreground">
                            <span>{formatBytes(backup.total_bytes)}</span>
                            <span>schema {backup.schema_version}</span>
                            <code className="max-w-64 truncate">{backup.id}</code>
                          </div>
                          {verification?.message && (
                            <div className="mt-1.5 text-xs text-destructive">
                              {verification.message}
                            </div>
                          )}
                        </div>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={verifying !== null || creating}
                          onClick={() => void verifyBackup(backup.id)}
                        >
                          {verifying === backup.id ? (
                            <Spinner data-icon="inline-start" />
                          ) : (
                            <CheckCircle data-icon="inline-start" />
                          )}
                          {t('backup.verify')}
                        </Button>
                      </div>
                    </div>
                  )
                })}
              </div>
            ) : status?.scan_error ? null : (
              <div className="rounded-xl border border-dashed p-6 text-center text-sm text-muted-foreground">
                {t('backup.empty')}
              </div>
            )}
          </>
        )}
      </CardContent>
      <CardFooter className="flex flex-wrap items-center justify-between gap-3">
        <span className="text-xs text-muted-foreground">{t('backup.restoreNote')}</span>
        <Button
          type="button"
          size="sm"
          disabled={!settings || saving || creating}
          onClick={() => void saveSettings()}
        >
          {saving ? <Spinner data-icon="inline-start" /> : <FloppyDisk data-icon="inline-start" />}
          {t('settings.saveSettings')}
        </Button>
      </CardFooter>
    </Card>
  )
}
