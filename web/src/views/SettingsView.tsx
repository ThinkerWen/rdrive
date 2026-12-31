import {
  ArrowsClockwise,
  Camera,
  CheckCircle,
  CloudArrowUp,
  Copy,
  FloppyDisk,
  GearSix,
  HardDrives,
  ImageSquare,
  Key,
  LockKey,
  ShieldCheck,
  Trash,
  UserCircle,
  WarningCircle,
} from '@phosphor-icons/react'
import { useEffect, useRef, useState } from 'react'
import type { Icon } from '@phosphor-icons/react'
import { api, uploadAvatar } from '@/api'
import { UserAvatar } from '@/components/UserAvatar'
import { useTranslation } from '@/i18n/react'
import type { MessageKey } from '@/i18n'
import { Surface, ToolbarActions, ToolbarCard, ToolbarRow, ViewShell } from '@/components/Workspace'
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert'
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
import { Field, FieldDescription, FieldGroup, FieldLabel } from '@/components/ui/field'
import { Input } from '@/components/ui/input'
import { Separator } from '@/components/ui/separator'
import { Skeleton } from '@/components/ui/skeleton'
import { Spinner } from '@/components/ui/spinner'
import { Switch } from '@/components/ui/switch'
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group'
import { cn } from '@/lib/utils'
import type {
  ImagebedSettingsView,
  IssuedImagebedAuthorization,
  StorageBackend,
  StorageSettingsView,
  User,
} from '@/types'
import { errorMessage, formatBytes, formatDate } from '@/utils'
import { AccountSecurityCard } from './AccountSecurityCard'
import { BackupCard } from './BackupCard'
import { SiteSettingsCard, type SiteSettings } from './SiteSettingsCard'
import { StorageOperationsCard } from './StorageOperationsCard'

interface SettingsViewProps {
  user: User
  onUserUpdated: (user: User) => void
  notify: (message: string, tone?: 'success' | 'error') => void
  onStorageChanged?: (settings: StorageSettingsView) => void
  onImagebedChanged?: (enabled: boolean) => void
}

interface S3Draft {
  endpoint: string
  region: string
  bucket: string
  prefix: string
  access_key: string
  secret_key: string
}

const EMPTY_S3: S3Draft = {
  endpoint: '',
  region: 'us-east-1',
  bucket: '',
  prefix: '',
  access_key: '',
  secret_key: '',
}

const SOURCE_LABEL: Record<StorageSettingsView['source'], MessageKey> = {
  database: 'settings.adminSettings',
  environment: 'settings.environment',
  default: 'settings.defaults',
}

type SettingsSection = 'account' | 'site' | 'storage' | 'imagebed'

const SETTINGS_SECTIONS: { id: SettingsSection; label: MessageKey; icon: Icon }[] = [
  { id: 'account', label: 'settings.accountSecurity', icon: UserCircle },
  { id: 'site', label: 'settings.siteUploads', icon: GearSix },
  { id: 'storage', label: 'settings.storageBackup', icon: HardDrives },
  { id: 'imagebed', label: 'settings.imageBed', icon: ImageSquare },
]

function settingsSectionFromHash(): SettingsSection {
  const id = window.location.hash.slice(1)
  return SETTINGS_SECTIONS.some((item) => item.id === id) ? id as SettingsSection : 'account'
}

export function SettingsView({
  user,
  onUserUpdated,
  notify,
  onStorageChanged,
  onImagebedChanged,
}: SettingsViewProps) {
  const { t } = useTranslation()
  const [settings, setSettings] = useState<StorageSettingsView | null>(null)
  const [site, setSite] = useState<SiteSettings | null>(null)
  const [savingSite, setSavingSite] = useState(false)
  const [backend, setBackend] = useState<StorageBackend>('local')
  const [s3, setS3] = useState<S3Draft>(EMPTY_S3)
  const [loading, setLoading] = useState(true)
  const [saving, setSaving] = useState(false)
  const [imagebed, setImagebed] = useState<ImagebedSettingsView | null>(null)
  const [imagebedUrl, setImagebedUrl] = useState('')
  const [imagebedSize, setImagebedSize] = useState('')
  const [savingImagebed, setSavingImagebed] = useState(false)
  const [imagebedPassword, setImagebedPassword] = useState('')
  const [resetImagebed, setResetImagebed] = useState(false)
  const [resettingImagebed, setResettingImagebed] = useState(false)
  const [togglingImagebed, setTogglingImagebed] = useState(false)
  const [togglingImagebedCompression, setTogglingImagebedCompression] = useState(false)
  const [issuedAuthorization, setIssuedAuthorization] =
    useState<IssuedImagebedAuthorization | null>(null)
  const [avatarBusy, setAvatarBusy] = useState(false)
  const avatarInputRef = useRef<HTMLInputElement>(null)
  const contentRef = useRef<HTMLDivElement>(null)
  const [section, setSection] = useState<SettingsSection>(settingsSectionFromHash)

  useEffect(() => {
    const syncSection = () => setSection(settingsSectionFromHash())
    window.addEventListener('popstate', syncSection)
    window.addEventListener('hashchange', syncSection)
    return () => {
      window.removeEventListener('popstate', syncSection)
      window.removeEventListener('hashchange', syncSection)
    }
  }, [])

  useEffect(() => {
    contentRef.current?.scrollTo({ top: 0 })
  }, [section])

  function selectSection(next: SettingsSection) {
    if (next === section) return
    setSection(next)
    window.history.pushState(null, '', `${window.location.pathname}${window.location.search}#${next}`)
  }

  function applySettings(result: StorageSettingsView) {
    setSettings(result)
    setBackend(result.backend)
    setS3({
      endpoint: result.s3?.endpoint ?? '',
      region: result.s3?.region || 'us-east-1',
      bucket: result.s3?.bucket ?? '',
      prefix: result.s3?.prefix ?? '',
      access_key: result.s3?.access_key ?? '',
      secret_key: '',
    })
  }

  async function loadSettings(showSpinner = true) {
    if (showSpinner) setLoading(true)
    try {
      const result = await api.get<StorageSettingsView>('/admin/settings/storage')
      applySettings(result)
      onStorageChanged?.(result)
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      if (showSpinner) setLoading(false)
    }
  }

  async function loadSite() {
    setSite(null)
    try {
      setSite(await api.get<SiteSettings>('/admin/settings/site'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  function applyImagebed(result: ImagebedSettingsView) {
    setImagebed(result)
    setImagebedUrl(result.overrides.public_base_url ?? '')
    const bytes = result.overrides.max_imagebed_bytes
    setImagebedSize(bytes == null ? '' : String(bytes / (1024 * 1024)))
    onImagebedChanged?.(result.enabled)
  }

  async function loadImagebed() {
    try {
      const result = await api.get<ImagebedSettingsView>('/admin/settings/imagebed')
      applyImagebed(result)
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function saveImagebedConfig() {
    if (savingImagebed || togglingImagebed) return
    const bytes = Number(imagebedSize) * 1024 * 1024
    if (imagebedSize && (!Number.isSafeInteger(bytes) || bytes <= 0)) {
      notify(t('settings.thePerImageLimitMustConvertToAPositiveWholeNumberOfBytes'), 'error')
      return
    }
    setSavingImagebed(true)
    try {
      const result = await api.put<ImagebedSettingsView>('/admin/settings/imagebed/config', {
        public_base_url: imagebedUrl.trim() || null,
        max_imagebed_bytes: imagebedSize ? bytes : null,
      })
      applyImagebed(result)
      notify(t('settings.imageBedSettingsSaved'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setSavingImagebed(false)
    }
  }

  useEffect(() => {
    void loadSettings()
    void loadImagebed()
    void loadSite()
  }, [])

  function updateS3(field: keyof S3Draft, value: string) {
    setS3((current) => ({ ...current, [field]: value }))
  }

  async function save() {
    const s3Payload = {
      endpoint: s3.endpoint.trim(),
      region: s3.region.trim() || 'us-east-1',
      bucket: s3.bucket.trim(),
      prefix: s3.prefix.trim(),
      access_key: s3.access_key.trim(),
      secret_key: s3.secret_key.trim() || undefined,
    }
    setSaving(true)
    try {
      const result = await api.put<StorageSettingsView>('/admin/settings/storage', {
        backend,
        s3: backend === 's3' ? s3Payload : null,
      })
      applySettings(result)
      onStorageChanged?.(result)
      notify(backend === 's3' ? t('settings.storageSettingsSavedNewObjectsWillBeWrittenToS3') : t('settings.storageSettingsSavedNewObjectsWillBeWrittenToTheLocalDisk'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setSaving(false)
    }
  }

  async function resetImagebedAuthorization() {
    if (!imagebedPassword.trim()) return
    setResettingImagebed(true)
    try {
      const result = await api.post<IssuedImagebedAuthorization>(
        '/admin/settings/imagebed/authorization',
        { password: imagebedPassword },
      )
      setIssuedAuthorization(result)
      setImagebed((current) =>
        current ? { ...current, authorization: result.authorization } : current,
      )
      setImagebedPassword('')
      setResetImagebed(false)
      notify(t('settings.imageBedAuthorizationUpdatedAndTheOldTokenRevoked'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setResettingImagebed(false)
    }
  }

  async function toggleImagebed(enabled: boolean) {
    setTogglingImagebed(true)
    try {
      const result = await api.put<ImagebedSettingsView>('/admin/settings/imagebed', { enabled })
      setImagebed(result)
      onImagebedChanged?.(result.enabled)
      if (!result.enabled) {
        setIssuedAuthorization(null)
        setResetImagebed(false)
        setImagebedPassword('')
      }
      notify(result.enabled ? t('settings.imageBedEnabled') : t('settings.imageBedDisabled'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setTogglingImagebed(false)
    }
  }

  async function toggleImagebedCompression(enabled: boolean) {
    if (togglingImagebedCompression) return
    setTogglingImagebedCompression(true)
    try {
      const result = await api.put<ImagebedSettingsView>(
        '/admin/settings/imagebed/compression',
        { enabled },
      )
      setImagebed(result)
      notify(
        result.compression_enabled
          ? t('settings.imagebedCompressionEnabled')
          : t('settings.imagebedCompressionDisabled'),
      )
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setTogglingImagebedCompression(false)
    }
  }

  async function copyText(value: string, label: string) {
    try {
      await navigator.clipboard.writeText(value)
      notify(t('settings.copied', [label]))
    } catch {
      notify(t('settings.theBrowserBlockedClipboardAccessCopyItManually'), 'error')
    }
  }

  async function changeAvatar(file: File) {
    if (!['image/png', 'image/jpeg', 'image/gif', 'image/webp'].includes(file.type)) {
      notify(t('settings.onlyPngJpegGifAndWebpImagesAreSupported'), 'error')
      return
    }
    setAvatarBusy(true)
    try {
      const result = await uploadAvatar(file)
      onUserUpdated(result.user)
      notify(t('settings.avatarUpdated'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setAvatarBusy(false)
      if (avatarInputRef.current) avatarInputRef.current.value = ''
    }
  }

  async function removeAvatar() {
    setAvatarBusy(true)
    try {
      const result = await api.delete<{ user: User }>('/auth/avatar')
      onUserUpdated(result.user)
      notify(t('settings.avatarRemoved'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setAvatarBusy(false)
    }
  }

  const locationLocked = Boolean(settings?.has_s3_objects && settings.s3)
  const needsSecret = !settings?.s3?.secret_key_configured
  const s3Ready =
    s3.endpoint.trim() !== '' &&
    s3.bucket.trim() !== '' &&
    s3.access_key.trim() !== '' &&
    (!needsSecret || s3.secret_key.trim() !== '')
  const canSave = !loading && !saving && (backend === 'local' || s3Ready)
  const imagebedBaseUrl = imagebed?.public_base_url ?? window.location.origin
  const imagebedUploadUrl = `${imagebedBaseUrl.replace(/\/$/, '')}/api/v1/imagebed/upload`
  const imagebedCompatibilityUrl = `${imagebedBaseUrl.replace(/\/$/, '')}/api/v1/picgo`

  return (
    <ViewShell>
      <ToolbarRow>
        <ToolbarCard>
          <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-accent text-accent-foreground">
            <GearSix weight="fill" size={18} />
          </span>
          <h1 className="shrink-0 text-sm font-semibold">{t('settings.settings')}</h1>
        </ToolbarCard>
        <ToolbarActions>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              void loadSettings()
              void loadImagebed()
              void loadSite()
            }}
            disabled={loading || saving || savingSite || savingImagebed || togglingImagebed}
          >
            <ArrowsClockwise data-icon="inline-start" />
            <span className="hidden sm:inline">{t('settings.refresh')}</span>
          </Button>
        </ToolbarActions>
      </ToolbarRow>

      <Surface className="bg-muted/20">
        <div className="flex min-h-0 flex-1 flex-col md:flex-row">
          <nav aria-label={t('settings.settings')} className="shrink-0 border-b border-border/70 md:w-52 md:border-r md:border-b-0">
            <div className="flex gap-1 overflow-x-auto p-2 md:flex-col md:p-3">
              {SETTINGS_SECTIONS.map(({ id, label, icon: SectionIcon }) => {
                const active = section === id
                return (
                  <button
                    key={id}
                    type="button"
                    aria-current={active ? 'page' : undefined}
                    onClick={() => selectSection(id)}
                    className={cn(
                      'flex h-9 shrink-0 items-center gap-2.5 rounded-lg px-3 text-left text-[13px] font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
                      active
                        ? 'bg-card text-foreground shadow-xs ring-1 ring-border/70'
                        : 'text-muted-foreground hover:bg-card/60 hover:text-foreground',
                    )}
                  >
                    <SectionIcon weight={active ? 'fill' : 'regular'} size={16} />
                    {t(label)}
                  </button>
                )
              })}
            </div>
          </nav>
          <div ref={contentRef} className="scrollbar-subtle min-h-0 min-w-0 flex-1 overflow-y-auto">
            <div className="mx-auto flex w-full max-w-3xl flex-col gap-4 px-3 py-4 sm:px-6 sm:py-6 lg:px-8 lg:py-7">
            {loading || !settings ? (
              <>
                <Card>
                  <CardHeader>
                    <Skeleton className="h-5 w-32" />
                    <Skeleton className="h-4 w-80 max-w-full" />
                  </CardHeader>
                  <CardContent className="flex flex-col gap-4">
                    <Skeleton className="h-9 w-64" />
                    <Skeleton className="h-24 w-full" />
                  </CardContent>
                </Card>
                <div className="grid gap-4 md:grid-cols-2">
                  <Skeleton className="h-40 rounded-xl" />
                  <Skeleton className="h-40 rounded-xl" />
                </div>
              </>
            ) : (
              <>
                {section === 'account' && (
                  <>
                <Card>
                  <CardHeader>
                    <CardTitle className="flex items-center gap-2">
                      <UserCircle weight="duotone" />
                      {[' ', t('settings.profile'), ' ']}</CardTitle>
                    <CardDescription>{t('settings.yourAvatarIsShownOnlyOnYourAccountAndNeverAppearsInCloudFiles')}</CardDescription>
                  </CardHeader>
                  <CardContent>
                    <div className="flex flex-wrap items-center gap-4">
                      <UserAvatar user={user} className="size-16" />
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-base font-semibold">{user.username}</div>
                        <div className="mt-1 text-xs text-muted-foreground">
                          {[' ', t('settings.ownerWorkspace'), ' ']}</div>
                      </div>
                      <div className="flex items-center gap-2">
                        {user.avatar_updated_at && (
                          <Button
                            type="button"
                            variant="ghost"
                            size="sm"
                            disabled={avatarBusy}
                            onClick={() => void removeAvatar()}
                          >
                            <Trash data-icon="inline-start" />
                            <span className="hidden sm:inline">{t('settings.remove')}</span>
                          </Button>
                        )}
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={avatarBusy}
                          onClick={() => avatarInputRef.current?.click()}
                        >
                          {avatarBusy ? (
                            <Spinner data-icon="inline-start" />
                          ) : (
                            <Camera data-icon="inline-start" />
                          )}
                          {[' ', t('settings.changeAvatar'), ' ']}</Button>
                        <input
                          ref={avatarInputRef}
                          type="file"
                          accept="image/png,image/jpeg,image/gif,image/webp"
                          className="hidden"
                          onChange={(event) => {
                            const file = event.target.files?.[0]
                            if (file) void changeAvatar(file)
                          }}
                        />
                      </div>
                    </div>
                  </CardContent>
                </Card>

                <AccountSecurityCard
                  notify={notify}
                  onCredentialsChanged={() => void loadImagebed()}
                />
                  </>
                )}

                {section === 'site' && site && (
                  <SiteSettingsCard
                    settings={site}
                    saving={savingSite}
                    onSaving={setSavingSite}
                    onSaved={setSite}
                    notify={notify}
                  />
                )}

                {section === 'storage' && (
                  <>
                <Card>
                  <CardHeader>
                    <div className="flex flex-wrap items-start justify-between gap-3">
                      <div className="flex flex-col gap-1">
                        <CardTitle className="flex items-center gap-2">
                          <HardDrives weight="duotone" />
                          {[' ', t('settings.storageBackend'), ' ']}</CardTitle>
                        <CardDescription>
                          {[' ', t('settings.chooseWhereNewFilesDocumentsAndDerivedMediaObjectsAreWritten'), ' ']}</CardDescription>
                      </div>
                      <Badge variant="secondary">
                        {backend === 's3' ? t('settings.s3CompatibleStorage') : t('settings.localDisk')}
                      </Badge>
                    </div>
                  </CardHeader>
                  <CardContent className="flex flex-col gap-5">
                    <ToggleGroup
                      type="single"
                      variant="outline"
                      value={backend}
                      onValueChange={(value) => {
                        if (value === 'local' || value === 's3') setBackend(value)
                      }}
                      className="w-full sm:w-fit"
                      aria-label={t('settings.chooseStorageBackend')}
                    >
                      <ToggleGroupItem value="local" className="flex-1 gap-2 px-4 sm:flex-none">
                        <HardDrives />
                        {[' ', t('settings.localDisk'), ' ']}</ToggleGroupItem>
                      <ToggleGroupItem value="s3" className="flex-1 gap-2 px-4 sm:flex-none">
                        <CloudArrowUp />
                        {[' ', t('settings.s3CompatibleStorage'), ' ']}</ToggleGroupItem>
                    </ToggleGroup>

                    {backend === 'local' ? (
                      <Alert>
                        <HardDrives />
                        <AlertTitle>{t('settings.useTheServerLocalDisk')}</AlertTitle>
                        <AlertDescription>
                          {[' ', t('settings.newObjectsAreWrittenToTheDataDirectoryConfiguredByRdriveStorage'), ' ']}</AlertDescription>
                      </Alert>
                    ) : (
                      <form
                        id="storage-settings-form"
                        className="flex flex-col gap-5"
                        onSubmit={(event) => {
                          event.preventDefault()
                          if (canSave) void save()
                        }}
                      >
                        {locationLocked && (
                          <Alert>
                            <LockKey />
                            <AlertTitle>{t('settings.s3ObjectsAlreadyExistStorageLocationIsLocked')}</AlertTitle>
                            <AlertDescription>
                              {[' ', t('settings.youCanChangeTheRegionOrRotateTheAccessAndSecretKeysEndpoint'), ' ']}</AlertDescription>
                          </Alert>
                        )}
                        <FieldGroup className="grid gap-5 sm:grid-cols-2">
                          <Field className="sm:col-span-2">
                            <FieldLabel htmlFor="s3-endpoint">Endpoint</FieldLabel>
                            <Input
                              id="s3-endpoint"
                              value={s3.endpoint}
                              disabled={locationLocked}
                              placeholder="https://s3.example.com"
                              autoComplete="off"
                              onChange={(event) => updateS3('endpoint', event.target.value)}
                            />
                            <FieldDescription>
                              {[' ', t('settings.supportsS3CompatibleServicesSuchAsRustfsMinioAwsS3AndCompatible'), ' ']}</FieldDescription>
                          </Field>
                          <Field>
                            <FieldLabel htmlFor="s3-region">Region</FieldLabel>
                            <Input
                              id="s3-region"
                              value={s3.region}
                              placeholder="us-east-1"
                              autoComplete="off"
                              onChange={(event) => updateS3('region', event.target.value)}
                            />
                          </Field>
                          <Field>
                            <FieldLabel htmlFor="s3-bucket">Bucket</FieldLabel>
                            <Input
                              id="s3-bucket"
                              value={s3.bucket}
                              disabled={locationLocked}
                              placeholder="rdrive"
                              autoComplete="off"
                              onChange={(event) => updateS3('bucket', event.target.value)}
                            />
                            <FieldDescription>{t('settings.theBucketMustBeCreatedInAdvance')}</FieldDescription>
                          </Field>
                          <Field>
                            <FieldLabel htmlFor="s3-prefix">Prefix</FieldLabel>
                            <Input
                              id="s3-prefix"
                              value={s3.prefix}
                              disabled={locationLocked}
                              placeholder="objects"
                              autoComplete="off"
                              onChange={(event) => updateS3('prefix', event.target.value)}
                            />
                          </Field>
                          <Field>
                            <FieldLabel htmlFor="s3-access-key">Access Key</FieldLabel>
                            <Input
                              id="s3-access-key"
                              value={s3.access_key}
                              placeholder="access key"
                              autoComplete="off"
                              onChange={(event) => updateS3('access_key', event.target.value)}
                            />
                          </Field>
                          <Field className="sm:col-span-2">
                            <FieldLabel htmlFor="s3-secret-key">Secret Key</FieldLabel>
                            <Input
                              id="s3-secret-key"
                              type="password"
                              value={s3.secret_key}
                              placeholder={
                                settings.s3?.secret_key_configured
                                  ? t('settings.savedLeaveBlankToKeepUnchanged')
                                  : t('settings.enterTheSecretKey')
                              }
                              autoComplete="new-password"
                              onChange={(event) => updateS3('secret_key', event.target.value)}
                            />
                            <FieldDescription>
                              {[' ', t('settings.secretsAreNeverSentBackToTheBrowserOnlyAConfiguredStatusIsShown'), ' ']}</FieldDescription>
                          </Field>
                        </FieldGroup>
                        <Alert>
                          <WarningCircle />
                          <AlertTitle>{t('settings.serverProxyMode')}</AlertTitle>
                          <AlertDescription>
                            {[' ', t('settings.uploadsAndReadsAreProxiedThroughTheRdriveServerToS3Presigned'), ' ']}</AlertDescription>
                        </Alert>
                      </form>
                    )}
                  </CardContent>
                  <CardFooter className="flex-wrap justify-between gap-3">
                    <span className="text-xs text-muted-foreground">
                      {[' ', t('settings.changesApplyToSubsequentWritesImmediatelyWithoutRestartingThe'), ' ']}</span>
                    <div className="flex items-center gap-2">
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        onClick={() => void loadSettings(false)}
                        disabled={saving}
                      >
                        {[' ', t('settings.restore'), ' ']}</Button>
                      <Button type="button" size="sm" onClick={() => void save()} disabled={!canSave}>
                        {saving ? (
                          <Spinner data-icon="inline-start" />
                        ) : (
                          <FloppyDisk data-icon="inline-start" />
                        )}
                        {[' ', t('settings.saveSettings'), ' ']}</Button>
                    </div>
                  </CardFooter>
                </Card>

                <StorageOperationsCard
                  storage={settings}
                  notify={notify}
                  onMigrated={() => void loadSettings(false)}
                />

                <BackupCard notify={notify} />
                  </>
                )}

                {section === 'imagebed' && imagebed && (
                  <Card>
                    <CardHeader>
                      <div className="flex flex-wrap items-center justify-between gap-3">
                        <CardTitle className="flex items-center gap-2">
                          <ImageSquare weight="duotone" />
                          {[' ', t('settings.imageBed'), ' ']}</CardTitle>
                        <div className="flex items-center gap-2">
                          <span id="imagebed-switch-label" className="text-sm text-muted-foreground">
                            {[' ', t('settings.enableImageBed'), ' ']}</span>
                          {togglingImagebed && <Spinner />}
                          <Switch
                            checked={imagebed.enabled}
                            disabled={togglingImagebed || savingImagebed}
                            aria-labelledby="imagebed-switch-label"
                            onCheckedChange={(checked) => void toggleImagebed(checked)}
                          />
                        </div>
                      </div>
                    </CardHeader>
                    <CardContent>
                      <form className="flex flex-col gap-4" onSubmit={(event) => {
                        event.preventDefault()
                        void saveImagebedConfig()
                      }}>
                        <div className="grid gap-4 sm:grid-cols-2">
                          <Field>
                            <FieldLabel htmlFor="imagebed-url">{t('settings.publicUrl')}</FieldLabel>
                            <Input id="imagebed-url" type="url" value={imagebedUrl}
                              placeholder={imagebed.defaults.public_base_url ?? window.location.origin}
                              onChange={(event) => setImagebedUrl(event.target.value)} disabled={savingImagebed} />
                          </Field>
                          <Field>
                            <FieldLabel htmlFor="imagebed-max-size">{t('settings.perImageLimitMib')}</FieldLabel>
                            <Input id="imagebed-max-size" type="number" step="any" min={1 / (1024 * 1024)}
                              value={imagebedSize} placeholder={String((imagebed.defaults.max_imagebed_bytes ?? imagebed.max_upload_bytes) / (1024 * 1024))}
                              onChange={(event) => setImagebedSize(event.target.value)} disabled={savingImagebed} />
                          </Field>
                        </div>
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <FieldDescription>{t('settings.leaveBlankToUseTheDeploymentDefault')}</FieldDescription>
                          <Button type="submit" size="sm" disabled={savingImagebed || togglingImagebed}>
                            {savingImagebed ? <Spinner /> : <FloppyDisk data-icon="inline-start" />}
                            {[' ', t('settings.saveImageBedSettings'), ' ']}</Button>
                        </div>
                      </form>
                    </CardContent>
                    <CardContent className="border-t pt-5">
                      <div className="flex flex-col gap-4">
                        <div className="flex items-start justify-between gap-4">
                          <div>
                            <div className="text-sm font-medium">
                              {t('settings.compressImageBedImages')}
                            </div>
                            <p className="mt-1 text-xs leading-5 text-muted-foreground">
                              {t('settings.compressImageBedImagesDescription')}
                            </p>
                          </div>
                          <div className="flex shrink-0 items-center gap-2">
                            {togglingImagebedCompression && <Spinner />}
                            <Switch
                              checked={imagebed.compression_enabled}
                              disabled={togglingImagebedCompression}
                              aria-label={t('settings.compressImageBedImages')}
                              onCheckedChange={(checked) =>
                                void toggleImagebedCompression(checked)
                              }
                            />
                          </div>
                        </div>
                      </div>
                    </CardContent>
                    {imagebed.enabled && (
                      <CardContent className="flex flex-col gap-5">
                      <div className="grid gap-3 sm:grid-cols-2">
                        <div className="rounded-lg border bg-muted/20 p-3">
                          <div className="mb-1.5 text-xs font-medium text-muted-foreground">
                            {[' ', t('settings.nativeUploadApi'), ' ']}</div>
                          <div className="flex items-center gap-2">
                            <code className="min-w-0 flex-1 break-all text-xs">
                              {imagebedUploadUrl}
                            </code>
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon-sm"
                              aria-label={t('settings.copyNativeUploadUrl')}
                              onClick={() => void copyText(imagebedUploadUrl, t('settings.uploadUrl'))}
                            >
                              <Copy />
                            </Button>
                          </div>
                        </div>
                        <div className="rounded-lg border bg-muted/20 p-3">
                          <div className="mb-1.5 text-xs font-medium text-muted-foreground">
                            {[' ', t('settings.remotePicgoEndpoint'), ' ']}</div>
                          <div className="flex items-center gap-2">
                            <code className="min-w-0 flex-1 break-all text-xs">
                              {imagebedCompatibilityUrl}
                            </code>
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon-sm"
                              aria-label={t('settings.copyRemotePicgoEndpoint')}
                              onClick={() =>
                                void copyText(imagebedCompatibilityUrl, t('settings.remotePicgoEndpoint'))
                              }
                            >
                              <Copy />
                            </Button>
                          </div>
                        </div>
                      </div>

                      <div className="rounded-xl border p-4">
                        <div className="flex flex-wrap items-start justify-between gap-3">
                          <div className="flex items-start gap-3">
                            <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-accent text-accent-foreground">
                              <Key weight="fill" />
                            </span>
                            <div>
                              <div className="font-medium">{t('settings.imageBedApiToken')}</div>
                              <div className="mt-0.5 text-xs text-muted-foreground">
                                {[' ', t('settings.onlyImageUploadsAreAllowedOtherCloudFilesCannotBeBrowsedDeleted'), ' ']}</div>
                            </div>
                          </div>
                          <Badge variant="outline">{imagebed.upload_scope}</Badge>
                        </div>
                        <div className="mt-4 grid gap-3 text-sm sm:grid-cols-2">
                          <div className="flex items-center justify-between gap-3">
                            <span className="text-muted-foreground">{t('settings.tokenFingerprint')}</span>
                            <code className="truncate text-xs">
                              {imagebed.authorization.configured
                                ? `${imagebed.authorization.display_prefix}••••••••${imagebed.authorization.display_suffix}`
                                : t('settings.notGenerated')}
                            </code>
                          </div>
                          <div className="flex items-center justify-between gap-3">
                            <span className="text-muted-foreground">{t('settings.lastUsed')}</span>
                            <span className="text-xs text-muted-foreground">
                              {formatDate(imagebed.authorization.last_used_at)}
                            </span>
                          </div>
                          <div className="flex items-center justify-between gap-3">
                            <span className="text-muted-foreground">{t('settings.perImageLimit')}</span>
                            <span className="text-xs text-muted-foreground">
                              {formatBytes(imagebed.max_upload_bytes)}
                            </span>
                          </div>
                          <div className="flex items-center justify-between gap-3">
                            <span className="text-muted-foreground">{t('settings.created')}</span>
                            <span className="text-xs text-muted-foreground">
                              {formatDate(imagebed.authorization.created_at)}
                            </span>
                          </div>
                        </div>
                      </div>

                      {issuedAuthorization && (
                        <Alert>
                          <ShieldCheck />
                          <AlertTitle>{t('settings.thisNewTokenIsShownOnlyOnce')}</AlertTitle>
                          <AlertDescription>
                            <p>{t('settings.copyThisTokenIntoPicgoAfterRefreshingYouCanOnlySeeIts')}</p>
                            <div className="mt-2 flex items-start gap-2 rounded-lg bg-background/70 p-2">
                              <code className="min-w-0 flex-1 break-all text-xs">
                                {issuedAuthorization.token}
                              </code>
                              <Button
                                type="button"
                                variant="outline"
                                size="sm"
                                onClick={() =>
                                  void copyText(issuedAuthorization.token, t('settings.imageBedToken'))
                                }
                              >
                                <Copy data-icon="inline-start" />
                                {[' ', t('settings.copy'), ' ']}</Button>
                            </div>
                          </AlertDescription>
                        </Alert>
                      )}

                      {resetImagebed ? (
                        <form
                          className="flex flex-col gap-3 rounded-xl border p-4"
                          onSubmit={(event) => {
                            event.preventDefault()
                            if (!resettingImagebed) void resetImagebedAuthorization()
                          }}
                        >
                          <div>
                            <div className="text-sm font-medium">{t('settings.confirmCurrentAccountPassword')}</div>
                            <div className="mt-0.5 text-xs text-muted-foreground">
                              {[' ', t('settings.resettingImmediatelyRevokesTheOldTokenPicgoAndNoteAppsUsingIt'), ' ']}</div>
                          </div>
                          <Field>
                            <FieldLabel htmlFor="imagebed-current-password">{t('settings.currentPassword')}</FieldLabel>
                            <Input
                              id="imagebed-current-password"
                              type="password"
                              value={imagebedPassword}
                              autoComplete="current-password"
                              onChange={(event) => setImagebedPassword(event.target.value)}
                            />
                          </Field>
                          <div className="flex justify-end gap-2">
                            <Button
                              type="button"
                              variant="ghost"
                              size="sm"
                              disabled={resettingImagebed}
                              onClick={() => {
                                setResetImagebed(false)
                                setImagebedPassword('')
                              }}
                            >
                              {[' ', t('settings.cancel'), ' ']}</Button>
                            <Button
                              type="submit"
                              size="sm"
                              disabled={resettingImagebed || !imagebedPassword.trim()}
                            >
                              {resettingImagebed ? (
                                <Spinner data-icon="inline-start" />
                              ) : (
                                <Key data-icon="inline-start" />
                              )}
                              {[' ', t('settings.confirmReset'), ' ']}</Button>
                          </div>
                        </form>
                      ) : (
                        <div className="flex flex-wrap items-center justify-between gap-3">
                          <span className="text-xs text-muted-foreground">
                            {[' ', t('settings.plaintextTokensAreNeverStoredInTheDatabaseIfYouLoseOneResetIt'), ' ']}</span>
                          <Button
                            type="button"
                            variant="outline"
                            size="sm"
                            onClick={() => {
                              setIssuedAuthorization(null)
                              setResetImagebed(true)
                            }}
                          >
                            <Key data-icon="inline-start" />
                            {imagebed.authorization.configured ? t('settings.resetToken') : t('settings.generateToken')}
                          </Button>
                        </div>
                      )}

                      </CardContent>
                    )}
                  </Card>
                )}

                {section === 'storage' && (
                <div className="grid gap-4 md:grid-cols-2">
                  <Card>
                    <CardHeader>
                      <CardTitle className="flex items-center gap-2">
                        <CheckCircle weight="fill" />
                        {[' ', t('settings.currentStatus'), ' ']}</CardTitle>
                      <CardDescription>{t('settings.theCurrentlyActiveStorageConfigurationAndItsSource')}</CardDescription>
                    </CardHeader>
                    <CardContent className="flex flex-col gap-3 text-sm">
                      <div className="flex items-center justify-between gap-3">
                        <span className="text-muted-foreground">{t('settings.activeBackend')}</span>
                        <Badge variant="secondary">
                          {settings.backend === 's3' ? t('settings.s3CompatibleStorage') : t('settings.localDisk')}
                        </Badge>
                      </div>
                      <Separator />
                      <div className="flex items-center justify-between gap-3">
                        <span className="text-muted-foreground">{t('settings.configurationSource')}</span>
                        <Badge variant="outline">{t(SOURCE_LABEL[settings.source])}</Badge>
                      </div>
                      <Separator />
                      <div className="flex items-center justify-between gap-3">
                        <span className="text-muted-foreground">{t('settings.lastSaved')}</span>
                        <span className="text-xs text-muted-foreground">
                          {formatDate(settings.updated_at)}
                        </span>
                      </div>
                      {settings.s3 && (
                        <>
                          <Separator />
                          <div className="flex items-center justify-between gap-3">
                            <span className="text-muted-foreground">Secret Key</span>
                            <Badge
                              variant="secondary"
                              className={cn(
                                settings.s3.secret_key_configured
                                  ? 'bg-success/15 text-success'
                                  : 'text-muted-foreground',
                              )}
                            >
                              {settings.s3.secret_key_configured ? t('settings.configured') : t('settings.notConfigured')}
                            </Badge>
                          </div>
                        </>
                      )}
                    </CardContent>
                  </Card>

                  <Card>
                    <CardHeader>
                      <CardTitle className="flex items-center gap-2">
                        <CloudArrowUp weight="duotone" />
                        {[' ', t('settings.switchingNotes'), ' ']}</CardTitle>
                      <CardDescription>{t('settings.compatibilityAndBoundariesWhenSwitchingStorageBackends')}</CardDescription>
                    </CardHeader>
                    <CardContent>
                      <ul className="flex flex-col gap-2.5 text-sm text-muted-foreground">
                        <li>{t('settings.newUploadsDocumentsAndDerivedMediaObjectsAreWrittenToThe')}</li>
                        <li>{t('settings.eachObjectRetainsItsStorageIdSoExistingObjectsRemainAvailable')}</li>
                        <li>{t('settings.existingObjectsAreNotMigratedAutomaticallyAndDuplicatesAreNot')}</li>
                        <li>{t('settings.environmentVariablesAreUsedOnlyAsStartupDefaultsUntilAdmin')}</li>
                      </ul>
                    </CardContent>
                  </Card>
                </div>
                )}
              </>
            )}
          </div>
        </div>
        </div>
      </Surface>
    </ViewShell>
  )
}
