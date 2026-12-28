import {
  ArrowRight,
  Cloud,
  DownloadSimple,
  LockSimple,
  ShieldCheck,
  WarningCircle,
} from '@phosphor-icons/react'
import { useEffect, useState, type FormEvent } from 'react'
import { api, ApiError } from '@/api'
import { DocumentPreview } from '@/components/DocumentPreview'
import { FileTypeIcon } from '@/components/FileIcon'
import { LanguageSwitch } from '@/components/LanguageSwitch'
import { PlyrMedia } from '@/components/PlyrMedia'
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field'
import { Input } from '@/components/ui/input'
import { Separator } from '@/components/ui/separator'
import { Spinner } from '@/components/ui/spinner'
import { isTextPreviewable } from '@/lib/document-preview'
import type { PublicLinkInfo } from '@/types'
import { errorMessage, formatBytes, formatDate } from '@/utils'

export function PublicShare({ token }: { token: string }) {
  const [info, setInfo] = useState<PublicLinkInfo | null>(null)
  const [password, setPassword] = useState('')
  const [grant, setGrant] = useState('')
  const [unlocked, setUnlocked] = useState(false)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [previewUrl, setPreviewUrl] = useState('')
  const [textPreview, setTextPreview] = useState<string | null>(null)

  useEffect(() => {
    api.get<PublicLinkInfo>(`/public/links/${token}`)
      .then((result) => {
        setInfo(result)
        setUnlocked(!result.locked)
      })
      .catch((cause) => setError(errorMessage(cause)))
  }, [token])

  useEffect(() => {
    if (!info || !unlocked) return
    const canPreview = info.permissions.includes('preview')
    const isImage = info.mime_type.startsWith('image/')
    const isVideo = info.mime_type.startsWith('video/')
    const isText = isTextPreviewable(info.file_name, info.mime_type)
    if (!canPreview || (!isImage && !isVideo && !isText)) return
    if (isText && info.size_bytes > 256 * 1024) return
    let active = true
    let objectUrl = ''
    setPreviewUrl('')
    setTextPreview(null)
    fetch(`/api/v1/public/links/${token}/content`, {
      credentials: 'include',
      headers: grant ? { 'X-RDrive-Grant': grant } : undefined,
    })
      .then(async (response) => {
        if (!response.ok) {
          const payload = await response.json().catch(() => null)
          throw new ApiError(
            payload?.error?.message ?? '无法加载预览',
            payload?.error?.code,
            response.status,
          )
        }
        if (isText && info.size_bytes <= 256 * 1024) {
          const text = await response.text()
          if (active) setTextPreview(text)
        } else {
          objectUrl = URL.createObjectURL(await response.blob())
          if (active) setPreviewUrl(objectUrl)
        }
      })
      .catch((cause) => active && setError(errorMessage(cause)))
    return () => {
      active = false
      if (objectUrl) URL.revokeObjectURL(objectUrl)
    }
  }, [info, unlocked, grant, token])

  async function unlock(event: FormEvent) {
    event.preventDefault()
    setBusy(true)
    setError('')
    try {
      const result = await api.post<{ grant: string }>(`/public/links/${token}/unlock`, { password })
      setGrant(result.grant)
      setUnlocked(true)
    } catch (cause) {
      setError(errorMessage(cause))
    } finally {
      setBusy(false)
    }
  }

  async function download() {
    try {
      const response = await fetch(`/api/v1/public/links/${token}/content`, {
        credentials: 'include',
        headers: grant ? { 'X-RDrive-Grant': grant } : undefined,
      })
      if (!response.ok) {
        const payload = await response.json().catch(() => null)
        throw new ApiError(
          payload?.error?.message ?? '下载失败',
          payload?.error?.code,
          response.status,
        )
      }
      const url = URL.createObjectURL(await response.blob())
      const anchor = document.createElement('a')
      anchor.href = url
      anchor.download = info?.file_name ?? 'download'
      document.body.appendChild(anchor)
      anchor.click()
      anchor.remove()
      window.setTimeout(() => URL.revokeObjectURL(url), 1000)
    } catch (cause) {
      setError(errorMessage(cause))
    }
  }

  const image = info?.mime_type.startsWith('image/')
  const video = info?.mime_type.startsWith('video/')
  const text = info ? isTextPreviewable(info.file_name, info.mime_type) : false

  return (
    <main className="flex min-h-dvh flex-col bg-shell">
      <header className="flex h-16 shrink-0 items-center px-4 sm:px-6">
        <div className="mx-auto flex w-full max-w-4xl items-center justify-between">
          <div className="flex items-center gap-2.5">
            <span className="grid size-8 place-items-center rounded-[10px] bg-primary text-primary-foreground shadow-sm">
              <Cloud weight="fill" size={19} />
            </span>
            <span className="text-lg font-semibold tracking-[-0.02em]">RDrive</span>
          </div>
          <div className="flex items-center gap-2">
            <span className="hidden items-center gap-1.5 text-xs text-muted-foreground sm:flex">
              <ShieldCheck size={15} />
              安全分享
            </span>
            <LanguageSwitch />
          </div>
        </div>
      </header>

      <div className="flex flex-1 justify-center px-4 pb-10 pt-1 sm:pt-4">
        <section className="h-fit w-full max-w-3xl rounded-2xl border border-border bg-card p-5 shadow-sm sm:p-7">
          {error && !info ? (
            <div className="flex flex-col items-center gap-3 px-4 py-12 text-center">
              <span className="grid size-14 place-items-center rounded-2xl bg-destructive/10 text-destructive">
                <WarningCircle weight="duotone" size={28} />
              </span>
              <h1 className="text-lg font-semibold">链接无法访问</h1>
              <p className="max-w-md text-sm text-muted-foreground">{error}</p>
            </div>
          ) : !info ? (
            <div className="flex items-center justify-center gap-2 py-16 text-sm text-muted-foreground">
              <Spinner />
              正在读取分享信息…
            </div>
          ) : (
            <>
              <div className="flex flex-col gap-4 sm:flex-row sm:items-center">
                <span className="grid size-16 shrink-0 place-items-center overflow-hidden rounded-2xl bg-muted">
                  {image && previewUrl ? (
                    <img src={previewUrl} alt="" className="size-full object-cover" />
                  ) : (
                    <FileTypeIcon
                      name={info.file_name}
                      mimeType={info.mime_type}
                      size={32}
                    />
                  )}
                </span>
                <div className="min-w-0 flex-1">
                  <span className="text-[11px] font-medium tracking-wide text-muted-foreground">
                    共享文件
                  </span>
                  <h1 className="mt-1 break-words text-xl font-semibold tracking-[-0.02em]">
                    {info.file_name}
                  </h1>
                  <p className="mt-1 text-xs text-muted-foreground">
                    {formatBytes(info.size_bytes)} · {info.mime_type}
                  </p>
                </div>
                <Badge
                  variant="secondary"
                  className={info.locked
                    ? 'shrink-0 self-start sm:self-center'
                    : 'shrink-0 self-start bg-success/15 text-success sm:self-center'}
                >
                  {info.locked ? <LockSimple weight="fill" /> : <ShieldCheck weight="fill" />}
                  {info.locked ? '密码保护' : '可直接访问'}
                </Badge>
              </div>

              <Separator className="my-5" />

              {!unlocked ? (
                <form className="mx-auto flex max-w-sm flex-col gap-4 py-2" onSubmit={unlock}>
                  <div className="flex flex-col items-center gap-2 text-center">
                    <span className="grid size-11 place-items-center rounded-xl bg-accent text-accent-foreground">
                      <LockSimple weight="fill" size={22} />
                    </span>
                    <h2 className="text-base font-semibold">此分享受密码保护</h2>
                    <p className="text-sm text-muted-foreground">
                      输入分享者提供的密码后即可预览或下载。
                    </p>
                  </div>
                  <FieldGroup>
                    <Field>
                      <FieldLabel htmlFor="share-unlock-password">访问密码</FieldLabel>
                      <Input
                        id="share-unlock-password"
                        className="h-10"
                        type="password"
                        value={password}
                        onChange={(event) => setPassword(event.target.value)}
                        placeholder="输入密码"
                        required
                        autoFocus
                      />
                    </Field>
                    {error && (
                      <Alert variant="destructive">
                        <WarningCircle />
                        <AlertTitle>无法解锁</AlertTitle>
                        <AlertDescription>{error}</AlertDescription>
                      </Alert>
                    )}
                    <Button type="submit" size="lg" className="h-10 w-full" disabled={busy}>
                      {busy ? (
                        <>
                          <Spinner data-icon="inline-start" />
                          正在验证…
                        </>
                      ) : (
                        <>
                          解锁分享
                          <ArrowRight data-icon="inline-end" />
                        </>
                      )}
                    </Button>
                  </FieldGroup>
                </form>
              ) : (
                <div className="flex flex-col gap-4">
                  {image && previewUrl && (
                    <div className="flex max-h-[60vh] items-center justify-center overflow-hidden rounded-xl border border-border bg-muted">
                      <img
                        className="max-h-[60vh] w-auto max-w-full object-contain"
                        src={previewUrl}
                        alt={info.file_name}
                      />
                    </div>
                  )}
                  {video && previewUrl && (
                    <div className="overflow-hidden rounded-xl border border-border bg-black shadow-sm">
                      <PlyrMedia
                        src={previewUrl}
                        title={info?.file_name}
                        className="aspect-video max-h-[60vh] w-full"
                      />
                    </div>
                  )}
                  {text && textPreview !== null && (
                    <div className="h-[55vh] min-h-64 overflow-hidden rounded-xl border border-border bg-card">
                      <DocumentPreview
                        content={textPreview}
                        name={info.file_name}
                        mimeType={info.mime_type}
                        className="h-full"
                      />
                    </div>
                  )}
                  {!previewUrl && textPreview === null && !video && (
                    <div className="flex flex-col items-center gap-2 rounded-xl border border-dashed border-border bg-muted/25 px-4 py-10 text-center">
                      <span className="grid size-11 place-items-center rounded-xl bg-success/15 text-success">
                        <ShieldCheck weight="fill" size={22} />
                      </span>
                      <strong className="text-sm">文件已准备好</strong>
                      <p className="text-xs text-muted-foreground">点击下方按钮获取文件内容。</p>
                    </div>
                  )}

                  {error && (
                    <Alert variant="destructive">
                      <WarningCircle />
                      <AlertTitle>操作失败</AlertTitle>
                      <AlertDescription>{error}</AlertDescription>
                    </Alert>
                  )}

                  <div className="flex flex-col-reverse items-stretch gap-3 border-t border-border pt-4 sm:flex-row sm:items-center sm:justify-between">
                    <span className="text-xs text-muted-foreground">
                      {info.expires_at
                        ? `有效期至 ${formatDate(info.expires_at)}`
                        : '链接长期有效'}
                    </span>
                    {info.permissions.includes('download') && (
                      <Button size="lg" className="h-10" onClick={() => void download()}>
                        <DownloadSimple data-icon="inline-start" />
                        下载文件
                      </Button>
                    )}
                  </div>
                </div>
              )}
            </>
          )}
        </section>
      </div>

      <footer className="shrink-0 pb-5 text-center text-[11px] text-muted-foreground">
        由 RDrive 提供文件分享服务 · 密码不会出现在链接中
      </footer>
    </main>
  )
}
