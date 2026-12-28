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
import { api, uploadAvatar } from '@/api'
import { UserAvatar } from '@/components/UserAvatar'
import { useTranslation } from '@/i18n/react'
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
import { SiteSettingsCard, type SiteSettings } from './SiteSettingsCard'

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

const SOURCE_LABEL: Record<StorageSettingsView['source'], string> = {
  database: '后台设置',
  environment: '环境变量',
  default: '默认配置',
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
  const [issuedAuthorization, setIssuedAuthorization] =
    useState<IssuedImagebedAuthorization | null>(null)
  const [avatarBusy, setAvatarBusy] = useState(false)
  const avatarInputRef = useRef<HTMLInputElement>(null)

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
      notify('单张图片上限必须换算为正整数个字节', 'error')
      return
    }
    setSavingImagebed(true)
    try {
      const result = await api.put<ImagebedSettingsView>('/admin/settings/imagebed/config', {
        public_base_url: imagebedUrl.trim() || null,
        max_imagebed_bytes: imagebedSize ? bytes : null,
      })
      applyImagebed(result)
      notify('图床设置已保存')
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
      notify(backend === 's3' ? '存储设置已保存，新对象将写入 S3' : '存储设置已保存，新对象将写入本地磁盘')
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
      notify('图床授权已更新，旧 Token 已立即失效')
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
      notify(result.enabled ? '图床功能已开启' : '图床功能已关闭')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setTogglingImagebed(false)
    }
  }

  async function copyText(value: string, label: string) {
    try {
      await navigator.clipboard.writeText(value)
      notify(`${label}已复制`)
    } catch {
      notify('浏览器不允许访问剪贴板，请手动复制', 'error')
    }
  }

  async function changeAvatar(file: File) {
    if (!['image/png', 'image/jpeg', 'image/gif', 'image/webp'].includes(file.type)) {
      notify('仅支持 PNG、JPEG、GIF 与 WebP 图片', 'error')
      return
    }
    setAvatarBusy(true)
    try {
      const result = await uploadAvatar(file)
      onUserUpdated(result.user)
      notify('头像已更新')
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
      notify('头像已移除')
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
          <h1 className="shrink-0 text-sm font-semibold">设置</h1>
          <span className="truncate text-xs text-muted-foreground">账户、站点与存储</span>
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
            <span className="hidden sm:inline">刷新</span>
          </Button>
        </ToolbarActions>
      </ToolbarRow>

      <Surface>
        <div className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto">
          <div className="mx-auto flex w-full max-w-4xl flex-col gap-4 p-3 sm:p-4 lg:p-6">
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
                <Card>
                  <CardHeader>
                    <CardTitle className="flex items-center gap-2">
                      <UserCircle weight="duotone" />
                      个人资料
                    </CardTitle>
                    <CardDescription>头像仅用于账户展示，不会出现在云盘文件中。</CardDescription>
                  </CardHeader>
                  <CardContent>
                    <div className="flex flex-wrap items-center gap-4">
                      <UserAvatar user={user} className="size-16" />
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-base font-semibold">{user.username}</div>
                        <div className="mt-1 text-xs text-muted-foreground">
                          所有者 · 个人工作台
                        </div>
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
                            <span className="hidden sm:inline">移除</span>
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
                          更换头像
                        </Button>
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

                {site && (
                  <SiteSettingsCard
                    settings={site}
                    saving={savingSite}
                    onSaving={setSavingSite}
                    onSaved={setSite}
                    notify={notify}
                  />
                )}

                <Card>
                  <CardHeader>
                    <div className="flex flex-wrap items-start justify-between gap-3">
                      <div className="flex flex-col gap-1">
                        <CardTitle className="flex items-center gap-2">
                          <HardDrives weight="duotone" />
                          存储后端
                        </CardTitle>
                        <CardDescription>
                          决定新上传文件、文档和媒体派生对象的写入位置，已有对象继续按原位置读取。
                        </CardDescription>
                      </div>
                      <Badge variant="secondary">
                        {backend === 's3' ? 'S3 兼容存储' : '本地磁盘'}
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
                      aria-label="选择存储后端"
                    >
                      <ToggleGroupItem value="local" className="flex-1 gap-2 px-4 sm:flex-none">
                        <HardDrives />
                        本地磁盘
                      </ToggleGroupItem>
                      <ToggleGroupItem value="s3" className="flex-1 gap-2 px-4 sm:flex-none">
                        <CloudArrowUp />
                        S3 兼容存储
                      </ToggleGroupItem>
                    </ToggleGroup>

                    {backend === 'local' ? (
                      <Alert>
                        <HardDrives />
                        <AlertTitle>使用服务器本地磁盘</AlertTitle>
                        <AlertDescription>
                          新对象写入 RDRIVE_STORAGE_PATH 对应的数据目录。如果此前使用过 S3，已有 S3
                          对象仍会按记录的后端继续读取，不会被自动搬迁。
                        </AlertDescription>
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
                            <AlertTitle>已有 S3 对象，存储位置已锁定</AlertTitle>
                            <AlertDescription>
                              可以修改 Region 或轮换 Access Key / Secret Key；Endpoint、Bucket 与
                              Prefix 暂不支持直接更换，避免已有对象失去关联。
                            </AlertDescription>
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
                              支持 S3 兼容服务，例如 RustFS、MinIO、AWS S3 或兼容网关。
                            </FieldDescription>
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
                            <FieldDescription>Bucket 需要预先创建。</FieldDescription>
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
                                  ? '已保存，留空表示保持不变'
                                  : '请输入 Secret Key'
                              }
                              autoComplete="new-password"
                              onChange={(event) => updateS3('secret_key', event.target.value)}
                            />
                            <FieldDescription>
                              密钥不会回传到浏览器；保存后仅显示“已配置”状态。
                            </FieldDescription>
                          </Field>
                        </FieldGroup>
                        <Alert>
                          <WarningCircle />
                          <AlertTitle>当前为服务端代理模式</AlertTitle>
                          <AlertDescription>
                            上传和读取经由 rdrive 服务端转发到 S3，暂不包含预签名直传与自动迁移；
                            rdrive 与 rdrive-worker 会共同读取这里保存的配置。
                          </AlertDescription>
                        </Alert>
                      </form>
                    )}
                  </CardContent>
                  <CardFooter className="flex-wrap justify-between gap-3">
                    <span className="text-xs text-muted-foreground">
                      保存后立即对后续写入生效，无需重启服务。
                    </span>
                    <div className="flex items-center gap-2">
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        onClick={() => void loadSettings(false)}
                        disabled={saving}
                      >
                        还原
                      </Button>
                      <Button type="button" size="sm" onClick={() => void save()} disabled={!canSave}>
                        {saving ? (
                          <Spinner data-icon="inline-start" />
                        ) : (
                          <FloppyDisk data-icon="inline-start" />
                        )}
                        保存设置
                      </Button>
                    </div>
                  </CardFooter>
                </Card>

                {imagebed && (
                  <Card>
                    <CardHeader>
                      <div className="flex flex-wrap items-center justify-between gap-3">
                        <CardTitle className="flex items-center gap-2">
                          <ImageSquare weight="duotone" />
                          图床
                        </CardTitle>
                        <div className="flex items-center gap-2">
                          <span id="imagebed-switch-label" className="text-sm text-muted-foreground">
                            启用图床功能
                          </span>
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
                            <FieldLabel htmlFor="imagebed-url">公网地址</FieldLabel>
                            <Input id="imagebed-url" type="url" value={imagebedUrl}
                              placeholder={imagebed.defaults.public_base_url ?? window.location.origin}
                              onChange={(event) => setImagebedUrl(event.target.value)} disabled={savingImagebed} />
                          </Field>
                          <Field>
                            <FieldLabel htmlFor="imagebed-max-size">单张图片上限（MiB）</FieldLabel>
                            <Input id="imagebed-max-size" type="number" step="any" min={1 / (1024 * 1024)}
                              value={imagebedSize} placeholder={String((imagebed.defaults.max_imagebed_bytes ?? imagebed.max_upload_bytes) / (1024 * 1024))}
                              onChange={(event) => setImagebedSize(event.target.value)} disabled={savingImagebed} />
                          </Field>
                        </div>
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <FieldDescription>留空使用部署默认值。</FieldDescription>
                          <Button type="submit" size="sm" disabled={savingImagebed || togglingImagebed}>
                            {savingImagebed ? <Spinner /> : <FloppyDisk data-icon="inline-start" />}
                            保存图床设置
                          </Button>
                        </div>
                      </form>
                    </CardContent>
                    {imagebed.enabled && (
                      <CardContent className="flex flex-col gap-5">
                      <div className="grid gap-3 sm:grid-cols-2">
                        <div className="rounded-lg border bg-muted/20 p-3">
                          <div className="mb-1.5 text-xs font-medium text-muted-foreground">
                            原生上传 API
                          </div>
                          <div className="flex items-center gap-2">
                            <code className="min-w-0 flex-1 break-all text-xs">
                              {imagebedUploadUrl}
                            </code>
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon-sm"
                              aria-label="复制原生上传地址"
                              onClick={() => void copyText(imagebedUploadUrl, '上传地址')}
                            >
                              <Copy />
                            </Button>
                          </div>
                        </div>
                        <div className="rounded-lg border bg-muted/20 p-3">
                          <div className="mb-1.5 text-xs font-medium text-muted-foreground">
                            远程 PicGo 客户端地址
                          </div>
                          <div className="flex items-center gap-2">
                            <code className="min-w-0 flex-1 break-all text-xs">
                              {imagebedCompatibilityUrl}
                            </code>
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon-sm"
                              aria-label="复制远程 PicGo 客户端地址"
                              onClick={() =>
                                void copyText(imagebedCompatibilityUrl, '远程 PicGo 客户端地址')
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
                              <div className="font-medium">图床 API Token</div>
                              <div className="mt-0.5 text-xs text-muted-foreground">
                                仅允许上传图片，不能浏览、删除或分享网盘中的其他文件。
                              </div>
                            </div>
                          </div>
                          <Badge variant="outline">{imagebed.upload_scope}</Badge>
                        </div>
                        <div className="mt-4 grid gap-3 text-sm sm:grid-cols-2">
                          <div className="flex items-center justify-between gap-3">
                            <span className="text-muted-foreground">Token 指纹</span>
                            <code className="truncate text-xs">
                              {imagebed.authorization.configured
                                ? `${imagebed.authorization.display_prefix}••••••••${imagebed.authorization.display_suffix}`
                                : '未生成'}
                            </code>
                          </div>
                          <div className="flex items-center justify-between gap-3">
                            <span className="text-muted-foreground">最近使用</span>
                            <span className="text-xs text-muted-foreground">
                              {formatDate(imagebed.authorization.last_used_at)}
                            </span>
                          </div>
                          <div className="flex items-center justify-between gap-3">
                            <span className="text-muted-foreground">单张上限</span>
                            <span className="text-xs text-muted-foreground">
                              {formatBytes(imagebed.max_upload_bytes)}
                            </span>
                          </div>
                          <div className="flex items-center justify-between gap-3">
                            <span className="text-muted-foreground">创建时间</span>
                            <span className="text-xs text-muted-foreground">
                              {formatDate(imagebed.authorization.created_at)}
                            </span>
                          </div>
                        </div>
                      </div>

                      {issuedAuthorization && (
                        <Alert>
                          <ShieldCheck />
                          <AlertTitle>新 Token 只显示这一次</AlertTitle>
                          <AlertDescription>
                            <p>复制并配置到 PicGo。刷新页面后只能查看指纹，丢失后需要再次重置。</p>
                            <div className="mt-2 flex items-start gap-2 rounded-lg bg-background/70 p-2">
                              <code className="min-w-0 flex-1 break-all text-xs">
                                {issuedAuthorization.token}
                              </code>
                              <Button
                                type="button"
                                variant="outline"
                                size="sm"
                                onClick={() =>
                                  void copyText(issuedAuthorization.token, '图床 Token')
                                }
                              >
                                <Copy data-icon="inline-start" />
                                复制
                              </Button>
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
                            <div className="text-sm font-medium">确认当前账号密码</div>
                            <div className="mt-0.5 text-xs text-muted-foreground">
                              重置会立即撤销旧 Token，正在使用它的 PicGo 和笔记工具需要更新配置。
                            </div>
                          </div>
                          <Field>
                            <FieldLabel htmlFor="imagebed-current-password">当前密码</FieldLabel>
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
                              取消
                            </Button>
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
                              确认重置
                            </Button>
                          </div>
                        </form>
                      ) : (
                        <div className="flex flex-wrap items-center justify-between gap-3">
                          <span className="text-xs text-muted-foreground">
                            Token 明文不保存在数据库中；忘记后只能重置。
                          </span>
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
                            {imagebed.authorization.configured ? '重置 Token' : '生成 Token'}
                          </Button>
                        </div>
                      )}

                      </CardContent>
                    )}
                  </Card>
                )}

                <div className="grid gap-4 md:grid-cols-2">
                  <Card>
                    <CardHeader>
                      <CardTitle className="flex items-center gap-2">
                        <CheckCircle weight="fill" />
                        当前状态
                      </CardTitle>
                      <CardDescription>当前生效的存储配置来源与状态。</CardDescription>
                    </CardHeader>
                    <CardContent className="flex flex-col gap-3 text-sm">
                      <div className="flex items-center justify-between gap-3">
                        <span className="text-muted-foreground">生效后端</span>
                        <Badge variant="secondary">
                          {settings.backend === 's3' ? 'S3 兼容存储' : '本地磁盘'}
                        </Badge>
                      </div>
                      <Separator />
                      <div className="flex items-center justify-between gap-3">
                        <span className="text-muted-foreground">配置来源</span>
                        <Badge variant="outline">{t(SOURCE_LABEL[settings.source])}</Badge>
                      </div>
                      <Separator />
                      <div className="flex items-center justify-between gap-3">
                        <span className="text-muted-foreground">最近保存</span>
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
                              {settings.s3.secret_key_configured ? '已配置' : '未配置'}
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
                        切换说明
                      </CardTitle>
                      <CardDescription>存储后端切换的边界与兼容行为。</CardDescription>
                    </CardHeader>
                    <CardContent>
                      <ul className="flex flex-col gap-2.5 text-sm text-muted-foreground">
                        <li>· 新上传、文档与媒体派生对象写入当前选择的存储后端。</li>
                        <li>· 每个对象保留 storage_id，切换后旧对象仍可正常预览与下载。</li>
                        <li>· 暂不支持自动搬迁已有对象，也不会跨后端合并重复内容。</li>
                        <li>· 环境变量仅作为未保存后台设置时的启动默认值。</li>
                      </ul>
                    </CardContent>
                  </Card>
                </div>
              </>
            )}
          </div>
        </div>
      </Surface>
    </ViewShell>
  )
}
