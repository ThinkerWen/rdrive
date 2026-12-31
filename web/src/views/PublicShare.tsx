import { t } from '@/i18n'
import {
  ArrowLeft,
  ArrowRight,
  CaretRight,
  Cloud,
  DownloadSimple,
  FolderOpen,
  LockSimple,
  ShieldCheck,
  UploadSimple,
  WarningCircle,
} from '@phosphor-icons/react'
import { useEffect, useRef, useState, type FormEvent } from 'react'
import { ApiError, request } from '@/api'
import { DocumentPreview } from '@/components/DocumentPreview'
import { FileTypeIcon } from '@/components/FileIcon'
import { LanguageSwitch } from '@/components/LanguageSwitch'
import { Modal } from '@/components/Modal'
import { PlyrMedia } from '@/components/PlyrMedia'
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field'
import { Input } from '@/components/ui/input'
import { Spinner } from '@/components/ui/spinner'
import { isTextPreviewable } from '@/lib/document-preview'
import type { PublicLinkInfo, PublicShareItem } from '@/types'
import { errorMessage, formatBytes, formatDate } from '@/utils'

function kindLabel(kind: PublicLinkInfo['kind']) {
  if (kind === 'folder') return t('share.kindFolder')
  if (kind === 'multi') return t('share.kindMulti')
  if (kind === 'collection') return t('share.kindCollection')
  if (kind === 'upload') return t('share.kindUpload')
  return t('share.sharedFile')
}

export function PublicShare({ token }: { token: string }) {
  const [info, setInfo] = useState<PublicLinkInfo | null>(null)
  const [items, setItems] = useState<PublicShareItem[]>([])
  const [path, setPath] = useState<PublicShareItem[]>([])
  const [password, setPassword] = useState('')
  const [grant, setGrant] = useState('')
  const [unlocked, setUnlocked] = useState(false)
  const [error, setError] = useState('')
  const [itemsError, setItemsError] = useState('')
  const [busy, setBusy] = useState(false)
  const [itemsBusy, setItemsBusy] = useState(false)
  const [previewItem, setPreviewItem] = useState<PublicShareItem | null>(null)
  const [previewUrl, setPreviewUrl] = useState('')
  const [textPreview, setTextPreview] = useState<string | null>(null)
  const [previewLoading, setPreviewLoading] = useState(false)
  const [previewError, setPreviewError] = useState('')
  const [uploadFile, setUploadFile] = useState<File | null>(null)
  const [uploadBusy, setUploadBusy] = useState(false)
  const [uploadError, setUploadError] = useState('')
  const [uploadMessage, setUploadMessage] = useState('')

  async function loadInfo(currentGrant = '') {
    const result = await request<PublicLinkInfo>(`/public/links/${token}`, {
      headers: currentGrant ? { 'X-RDrive-Grant': currentGrant } : undefined,
    })
    setInfo(result)
    setItems(result.items)
    setUnlocked(!result.locked)
    setPath([])
    setItemsError('')
    return result
  }

  useEffect(() => {
    let active = true
    loadInfo()
      .catch((cause) => active && setError(errorMessage(cause)))
    return () => {
      active = false
    }
  }, [token])

  const singleItem = info?.kind === 'file' ? info.items[0] ?? null : null
  const previewTarget = previewItem ?? singleItem
  const previewIsText = previewTarget
    ? isTextPreviewable(previewTarget.name, previewTarget.mime_type)
    : false
  const previewIsImage = Boolean(previewTarget?.mime_type.startsWith('image/'))
  const previewIsVideo = Boolean(previewTarget?.mime_type.startsWith('video/'))
  const previewIsAudio = Boolean(previewTarget?.mime_type.startsWith('audio/'))

  useEffect(() => {
    if (!info || !unlocked || !previewTarget || !info.permissions.includes('preview')) {
      setPreviewUrl('')
      setTextPreview(null)
      setPreviewLoading(false)
      setPreviewError('')
      return
    }
    let active = true
    let objectUrl = ''
    setPreviewUrl('')
    setTextPreview(null)
    setPreviewError('')
    const isText = isTextPreviewable(previewTarget.name, previewTarget.mime_type)
    const isImage = previewTarget.mime_type.startsWith('image/')
    const isVideo = previewTarget.mime_type.startsWith('video/')
    const isAudio = previewTarget.mime_type.startsWith('audio/')
    if ((!isText && !isImage && !isVideo && !isAudio) || (isText && previewTarget.size_bytes > 256 * 1024)) {
      setPreviewLoading(false)
      return
    }
    setPreviewLoading(true)
    fetch(`/api/v1/public/links/${token}/items/${encodeURIComponent(previewTarget.id)}/content`, {
      credentials: 'include',
      headers: grant ? { 'X-RDrive-Grant': grant } : undefined,
    })
      .then(async (response) => {
        if (!response.ok) {
          const payload = await response.json().catch(() => null)
          throw new ApiError(
            payload?.error?.message ?? t('share.unableToLoadPreview'),
            payload?.error?.code,
            response.status,
          )
        }
        if (isText) {
          const text = await response.text()
          if (active) setTextPreview(text)
        } else {
          objectUrl = URL.createObjectURL(await response.blob())
          if (active) setPreviewUrl(objectUrl)
        }
      })
      .catch((cause) => active && setPreviewError(errorMessage(cause)))
      .finally(() => active && setPreviewLoading(false))
    return () => {
      active = false
      if (objectUrl) URL.revokeObjectURL(objectUrl)
    }
  }, [info, unlocked, previewTarget, grant, token])

  async function unlock(event: FormEvent) {
    event.preventDefault()
    setBusy(true)
    setError('')
    try {
      const result = await request<{ grant: string }>(`/public/links/${token}/unlock`, {
        method: 'POST',
        body: JSON.stringify({ password }),
      })
      setGrant(result.grant)
      await loadInfo(result.grant)
    } catch (cause) {
      setError(errorMessage(cause))
    } finally {
      setBusy(false)
    }
  }

  async function loadItems(nodeId?: string) {
    setItemsBusy(true)
    setItemsError('')
    try {
      const query = nodeId ? `?node_id=${encodeURIComponent(nodeId)}` : ''
      const result = await request<{ items: PublicShareItem[] }>(
        `/public/links/${token}/items${query}`,
        { headers: grant ? { 'X-RDrive-Grant': grant } : undefined },
      )
      setItems(result.items)
    } catch (cause) {
      setItemsError(errorMessage(cause))
    } finally {
      setItemsBusy(false)
    }
  }

  function openFolder(item: PublicShareItem) {
    if (item.kind !== 'folder') {
      setPreviewItem(item)
      return
    }
    setPreviewItem(null)
    setPath((current) => [...current, item])
    void loadItems(item.id)
  }

  function openRoot() {
    setPath([])
    setPreviewItem(null)
    void loadItems()
  }

  function jumpTo(index: number) {
    const nextPath = index < 0 ? [] : path.slice(0, index + 1)
    setPath(nextPath)
    setPreviewItem(null)
    void loadItems(nextPath.at(-1)?.id)
  }

  async function downloadItem(item: PublicShareItem) {
    setPreviewError('')
    try {
      const response = await fetch(
        `/api/v1/public/links/${token}/items/${encodeURIComponent(item.id)}/content?download=true`,
        {
          credentials: 'include',
          headers: grant ? { 'X-RDrive-Grant': grant } : undefined,
        },
      )
      if (!response.ok) {
        const payload = await response.json().catch(() => null)
        throw new ApiError(
          payload?.error?.message ?? t('share.downloadFailed'),
          payload?.error?.code,
          response.status,
        )
      }
      const url = URL.createObjectURL(await response.blob())
      const anchor = document.createElement('a')
      anchor.href = url
      anchor.download = item.name
      document.body.appendChild(anchor)
      anchor.click()
      anchor.remove()
      window.setTimeout(() => URL.revokeObjectURL(url), 1000)
    } catch (cause) {
      const message = errorMessage(cause)
      if (previewItem) setPreviewError(message)
      else setItemsError(message)
    }
  }

  async function upload(event: FormEvent) {
    event.preventDefault()
    if (!uploadFile) return
    setUploadBusy(true)
    setUploadError('')
    setUploadMessage('')
    try {
      const form = new FormData()
      form.set('file', uploadFile)
      const result = await request<{ name: string; size_bytes: number }>(
        `/public/links/${token}/upload`,
        {
          method: 'POST',
          body: form,
          headers: grant ? { 'X-RDrive-Grant': grant } : undefined,
        },
      )
      setUploadMessage(t('share.uploadComplete', [result.name]))
      setUploadFile(null)
      await loadInfo(grant)
    } catch (cause) {
      setUploadError(errorMessage(cause))
    } finally {
      setUploadBusy(false)
    }
  }

  const listKind = info && info.kind !== 'file' && info.kind !== 'upload'
  const previewModalOpen = Boolean(previewItem)
  const canDownload = Boolean(info?.permissions.includes('download'))

  return (
    <main className="flex min-h-dvh flex-col bg-shell">
      <header className="flex h-16 shrink-0 items-center px-4 sm:px-6">
        <div className="mx-auto flex w-full max-w-5xl items-center justify-between">
          <div className="flex items-center gap-2.5">
            <span className="grid size-8 place-items-center rounded-[10px] bg-primary text-primary-foreground shadow-sm">
              <Cloud weight="fill" size={19} />
            </span>
            <span className="text-lg font-semibold tracking-[-0.02em]">RDrive</span>
          </div>
          <div className="flex items-center gap-2">
            <span className="hidden items-center gap-1.5 text-xs text-muted-foreground sm:flex">
              <ShieldCheck size={15} />
              {t('share.secureShare')}
            </span>
            <LanguageSwitch />
          </div>
        </div>
      </header>

      <div className="flex flex-1 justify-center px-4 pb-10 pt-1 sm:pt-4">
        <section className="h-fit w-full max-w-5xl rounded-2xl border border-border bg-card p-5 shadow-sm sm:p-7">
          {error && !info ? (
            <div className="flex flex-col items-center gap-3 px-4 py-12 text-center">
              <span className="grid size-14 place-items-center rounded-2xl bg-destructive/10 text-destructive">
                <WarningCircle weight="duotone" size={28} />
              </span>
              <h1 className="text-lg font-semibold">{t('share.thisLinkIsUnavailable')}</h1>
              <p className="max-w-md text-sm text-muted-foreground">{error}</p>
            </div>
          ) : !info ? (
            <div className="flex items-center justify-center gap-2 py-16 text-sm text-muted-foreground">
              <Spinner />
              {t('share.loadingShareDetails')}
            </div>
          ) : (
            <>
              <div className="flex flex-col gap-4 sm:flex-row sm:items-center">
                <span className="grid size-16 shrink-0 place-items-center rounded-2xl bg-muted">
                  <FileTypeIcon
                    name={info.file_name}
                    mimeType={info.mime_type}
                    kind={info.kind === 'file' ? 'file' : 'folder'}
                    size={32}
                  />
                </span>
                <div className="min-w-0 flex-1">
                  <span className="text-[11px] font-medium tracking-wide text-muted-foreground">
                    {kindLabel(info.kind)}
                  </span>
                  <h1 className="mt-1 break-words text-xl font-semibold tracking-[-0.02em]">
                    {info.file_name}
                  </h1>
                  <p className="mt-1 text-xs text-muted-foreground">
                    {info.kind === 'file'
                      ? `${formatBytes(info.size_bytes)} · ${info.mime_type}`
                      : info.kind === 'upload'
                        ? t('share.kindUpload')
                        : t('share.itemCount', [String(info.items.length)])}
                  </p>
                </div>
                <Badge
                  variant="secondary"
                  className={info.locked
                    ? 'shrink-0 self-start sm:self-center'
                    : 'shrink-0 self-start bg-success/15 text-success sm:self-center'}
                >
                  {info.locked ? <LockSimple weight="fill" /> : <ShieldCheck weight="fill" />}
                  {info.locked ? t('share.passwordProtected') : t('share.directAccess')}
                </Badge>
              </div>

              <div className="my-5 h-px bg-border" />

              {!unlocked ? (
                <form className="mx-auto flex max-w-sm flex-col gap-4 py-2" onSubmit={unlock}>
                  <div className="flex flex-col items-center gap-2 text-center">
                    <span className="grid size-11 place-items-center rounded-xl bg-accent text-accent-foreground">
                      <LockSimple weight="fill" size={22} />
                    </span>
                    <h2 className="text-base font-semibold">
                      {t('share.thisShareIsPasswordProtected')}
                    </h2>
                    <p className="text-sm text-muted-foreground">
                      {t('share.enterThePasswordFromTheSenderToPreviewOrDownload')}
                    </p>
                  </div>
                  <FieldGroup>
                    <Field>
                      <FieldLabel htmlFor="share-unlock-password">
                        {t('share.accessPassword')}
                      </FieldLabel>
                      <Input
                        id="share-unlock-password"
                        className="h-10"
                        type="password"
                        value={password}
                        onChange={(event) => setPassword(event.target.value)}
                        placeholder={t('share.enterYourPassword')}
                        required
                        autoFocus
                      />
                    </Field>
                    {error && (
                      <Alert variant="destructive">
                        <WarningCircle />
                        <AlertTitle>{t('share.unableToUnlock')}</AlertTitle>
                        <AlertDescription>{error}</AlertDescription>
                      </Alert>
                    )}
                    <Button type="submit" size="lg" className="h-10 w-full" disabled={busy}>
                      {busy ? (
                        <>
                          <Spinner data-icon="inline-start" />
                          {t('share.verifying')}
                        </>
                      ) : (
                        <>
                          {t('share.unlockShare')}
                          <ArrowRight data-icon="inline-end" />
                        </>
                      )}
                    </Button>
                  </FieldGroup>
                </form>
              ) : info.kind === 'upload' ? (
                <UploadCollection
                  info={info}
                  file={uploadFile}
                  busy={uploadBusy}
                  error={uploadError}
                  message={uploadMessage}
                  onFileChange={setUploadFile}
                  onSubmit={upload}
                />
              ) : info.kind === 'file' && singleItem ? (
                <SingleFileShare
                  token={token}
                  info={info}
                  item={singleItem}
                  previewUrl={previewUrl}
                  textPreview={textPreview}
                  loading={previewLoading}
                  error={previewError || error}
                  canDownload={canDownload}
                  onDownload={() => void downloadItem(singleItem)}
                />
              ) : listKind ? (
                <>
                  <div className="mb-3 flex flex-wrap items-center gap-1 text-sm">
                    <button
                      type="button"
                      className="rounded-md px-2 py-1 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
                      onClick={openRoot}
                    >
                      {info.file_name}
                    </button>
                    {path.map((entry, index) => (
                      <span key={entry.id} className="flex items-center gap-1">
                        <CaretRight size={13} className="text-muted-foreground" />
                        <button
                          type="button"
                          className="rounded-md px-2 py-1 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
                          onClick={() => jumpTo(index)}
                        >
                          {entry.name}
                        </button>
                      </span>
                    ))}
                  </div>
                  {(itemsError || error) && (
                    <Alert variant="destructive" className="mb-3">
                      <WarningCircle />
                      <AlertTitle>{t('share.somethingWentWrong')}</AlertTitle>
                      <AlertDescription>{itemsError || error}</AlertDescription>
                    </Alert>
                  )}
                  {itemsBusy ? (
                    <div className="flex items-center justify-center gap-2 py-14 text-sm text-muted-foreground">
                      <Spinner />
                      {t('share.loadingShareDetails')}
                    </div>
                  ) : items.length === 0 ? (
                    <div className="flex flex-col items-center gap-2 rounded-xl border border-dashed border-border px-4 py-14 text-center">
                      <FolderOpen size={30} className="text-file-folder" />
                      <p className="text-sm text-muted-foreground">{t('share.emptyFolder')}</p>
                    </div>
                  ) : (
                    <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-3">
                      {items.map((item) => (
                        <button
                          key={item.id}
                          type="button"
                          className="flex min-w-0 items-center gap-3 rounded-xl border border-border/70 bg-background/40 p-3 text-left transition-colors hover:bg-muted/60"
                          onClick={() => openFolder(item)}
                        >
                          <span className="grid size-10 shrink-0 place-items-center rounded-lg bg-muted">
                            <FileTypeIcon
                              name={item.name}
                              mimeType={item.mime_type}
                              kind={item.kind}
                              size={21}
                            />
                          </span>
                          <span className="min-w-0 flex-1">
                            <span className="block truncate text-sm font-medium">{item.name}</span>
                            <span className="mt-0.5 block text-[11px] text-muted-foreground">
                              {item.kind === 'folder'
                                ? t('share.folder')
                                : formatBytes(item.size_bytes)}
                            </span>
                          </span>
                          {item.kind === 'file' && canDownload && (
                            <span
                              role="button"
                              tabIndex={0}
                              aria-label={t('share.download')}
                              className="grid size-8 shrink-0 place-items-center rounded-lg text-muted-foreground transition-colors hover:bg-background hover:text-foreground"
                              onClick={(event) => {
                                event.stopPropagation()
                                void downloadItem(item)
                              }}
                              onKeyDown={(event) => {
                                if (event.key === 'Enter' || event.key === ' ') {
                                  event.preventDefault()
                                  event.stopPropagation()
                                  void downloadItem(item)
                                }
                              }}
                            >
                              <DownloadSimple size={16} />
                            </span>
                          )}
                        </button>
                      ))}
                    </div>
                  )}
                  <ShareFooter info={info} />
                </>
              ) : null}
            </>
          )}
        </section>
      </div>

      <Modal
        open={previewModalOpen}
        title={previewItem?.name ?? ''}
        onClose={() => setPreviewItem(null)}
        contentClassName="sm:max-w-4xl"
        footer={(
          <div className="flex w-full items-center justify-end gap-2">
            {previewItem && canDownload && (
              <Button onClick={() => void downloadItem(previewItem)}>
                <DownloadSimple data-icon="inline-start" />
                {t('share.download')}
              </Button>
            )}
            <Button variant="ghost" onClick={() => setPreviewItem(null)}>
              {t('share.closePreview')}
            </Button>
          </div>
        )}
      >
        {previewItem && (
          <PreviewBody
            token={token}
            item={previewItem}
            url={previewUrl}
            text={textPreview}
            loading={previewLoading}
            error={previewError}
            isImage={previewIsImage}
            isVideo={previewIsVideo}
            isAudio={previewIsAudio}
            isText={previewIsText}
          />
        )}
      </Modal>

      <footer className="shrink-0 pb-5 text-center text-[11px] text-muted-foreground">
        {t('share.fileSharingByRdrivePasswordsNeverAppearInTheLink')}
      </footer>
    </main>
  )
}

function SingleFileShare({
  token,
  info,
  item,
  previewUrl,
  textPreview,
  loading,
  error,
  canDownload,
  onDownload,
}: {
  token: string
  info: PublicLinkInfo
  item: PublicShareItem
  previewUrl: string
  textPreview: string | null
  loading: boolean
  error: string
  canDownload: boolean
  onDownload: () => void
}) {
  const isImage = item.mime_type.startsWith('image/')
  const isVideo = item.mime_type.startsWith('video/')
  const isAudio = item.mime_type.startsWith('audio/')
  const isText = isTextPreviewable(item.name, item.mime_type)
  return (
    <div className="flex flex-col gap-4">
      {loading ? (
        <div className="flex items-center justify-center gap-2 rounded-xl border border-border bg-muted/25 py-14 text-sm text-muted-foreground">
          <Spinner />
          {t('share.loadingShareDetails')}
        </div>
      ) : (
        <PreviewBody
          token={token}
          item={item}
          url={previewUrl}
          text={textPreview}
          loading={false}
          error={error}
          isImage={isImage}
          isVideo={isVideo}
          isAudio={isAudio}
          isText={isText}
        />
      )}
      {error && (
        <Alert variant="destructive">
          <WarningCircle />
          <AlertTitle>{t('share.somethingWentWrong')}</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
      <div className="flex flex-col-reverse items-stretch gap-3 border-t border-border pt-4 sm:flex-row sm:items-center sm:justify-between">
        <span className="text-xs text-muted-foreground">
          {info.expires_at
            ? t('share.expires', [formatDate(info.expires_at)])
            : t('share.linkDoesNotExpire')}
        </span>
        {canDownload && (
          <Button size="lg" className="h-10" onClick={onDownload}>
            <DownloadSimple data-icon="inline-start" />
            {t('share.downloadFile')}
          </Button>
        )}
      </div>
    </div>
  )
}

function SharedMotionPhoto({ item, cover, token }: { item: PublicShareItem; cover: string; token: string }) {
  const video = useRef<HTMLVideoElement>(null)
  const [playing, setPlaying] = useState(false)
  const [failed, setFailed] = useState(false)
  const active = useRef(false)
  const motionUrl = `/api/v1/public/links/${encodeURIComponent(token)}/items/${encodeURIComponent(item.id)}/motion`
  const animated = /Android/i.test(navigator.userAgent)
  const [animation, setAnimation] = useState('')

  function stop() {
    active.current = false
    video.current?.pause()
    setPlaying(false)
  }

  useEffect(() => {
    window.addEventListener('blur', stop)
    document.addEventListener('visibilitychange', stop)
    return () => {
      window.removeEventListener('blur', stop)
      document.removeEventListener('visibilitychange', stop)
    }
  }, [])

  useEffect(() => {
    if (!animated || !playing || animation) return
    const abort = new AbortController()
    void fetch(motionUrl + '?animated=true', { signal: abort.signal })
      .then(async (response) => {
        if (!response.ok) throw new Error()
        const data = await response.blob()
        if (!abort.signal.aborted) setAnimation(URL.createObjectURL(data))
      })
      .catch(() => { if (!abort.signal.aborted) setFailed(true) })
    return () => abort.abort()
  }, [animated, animation, motionUrl, playing])

  useEffect(() => () => { if (animation) URL.revokeObjectURL(animation) }, [animation])

  function start() {
    if (active.current) return
    active.current = true
    if (animated) {
      setPlaying(true)
      return
    }
    const clip = video.current
    if (!clip) return
    clip.currentTime = 0
    void clip.play().catch((error) => {
      if (error.name !== 'AbortError' && active.current) stop()
    })
  }

  return (
    <div className="flex max-h-[65vh] justify-center overflow-hidden rounded-xl border border-border bg-muted">
      <div className="relative max-w-full">
        <img className="block max-h-[65vh] w-auto max-w-full object-contain" src={cover} alt={item.name} draggable={false} />
        {!failed && (
          <button
            type="button"
            className="absolute inset-0 touch-none select-none overflow-hidden"
            style={{ WebkitTouchCallout: 'none' }}
            aria-label={t('gallery.holdToPlayLivePhoto', [item.name])}
            onContextMenu={(event) => event.preventDefault()}
            onPointerDown={(event) => {
              if (!event.isPrimary || event.button !== 0) return
              event.currentTarget.setPointerCapture(event.pointerId)
              start()
            }}
            onPointerUp={stop}
            onPointerCancel={stop}
            onLostPointerCapture={stop}
            onKeyDown={(event) => {
              if (event.key === ' ' || event.key === 'Enter') {
                event.preventDefault()
                if (!event.repeat) start()
              }
            }}
            onKeyUp={stop}
            onBlur={stop}
            onClick={(event) => { if (event.detail === 0) start() }}
          >
            {animated ? (
              playing && animation && <img src={animation} alt="" draggable={false} className="pointer-events-none absolute inset-0 h-full w-full object-cover" />
            ) : (
              <video
                ref={video}
                muted
                playsInline
                preload="metadata"
                disablePictureInPicture
                className={`pointer-events-none absolute inset-0 h-full w-full object-cover transition-opacity duration-150 ${playing ? 'opacity-100' : 'opacity-0'}`}
                src={motionUrl}
                onPlaying={() => setPlaying(active.current)}
                onEnded={stop}
                onError={() => { stop(); setFailed(true) }}
              />
            )}
            <span className="pointer-events-none absolute left-3 top-3 rounded-full bg-black/45 px-2.5 py-1 text-xs font-semibold tracking-wide text-white backdrop-blur">◎ LIVE</span>
          </button>
        )}
      </div>
    </div>
  )
}

function PreviewBody({
  token,
  item,
  url,
  text,
  loading,
  error,
  isImage,
  isVideo,
  isAudio,
  isText,
}: {
  token: string
  item: PublicShareItem
  url: string
  text: string | null
  loading: boolean
  error: string
  isImage: boolean
  isVideo: boolean
  isAudio: boolean
  isText: boolean
}) {
  if (loading) {
    return (
      <div className="flex min-h-48 items-center justify-center gap-2 text-sm text-muted-foreground">
        <Spinner />
        {t('share.loadingShareDetails')}
      </div>
    )
  }
  if (error) return null
  if (isImage && url && item.has_motion) {
    return <SharedMotionPhoto key={url} item={item} cover={url} token={token} />
  }
  if (isImage && url) {
    return (
      <div className="flex max-h-[65vh] items-center justify-center overflow-hidden rounded-xl border border-border bg-muted">
        <img className="max-h-[65vh] w-auto max-w-full object-contain" src={url} alt={item.name} />
      </div>
    )
  }
  if (isVideo && url) {
    return (
      <div className="overflow-hidden rounded-xl border border-border bg-black shadow-sm">
        <PlyrMedia src={url} title={item.name} className="aspect-video max-h-[65vh] w-full" />
      </div>
    )
  }
  if (isAudio && url) {
    return (
      <div className="flex flex-col items-center gap-4 rounded-xl border border-border bg-muted/30 px-4 py-8">
        <FileTypeIcon name={item.name} mimeType={item.mime_type} size={44} />
        <PlyrMedia kind="audio" src={url} title={item.name} className="w-full max-w-lg" />
      </div>
    )
  }
  if (isText && text !== null) {
    return (
      <div className="h-[58vh] min-h-64 overflow-hidden rounded-xl border border-border bg-card">
        <DocumentPreview content={text} name={item.name} mimeType={item.mime_type} className="h-full" />
      </div>
    )
  }
  return (
    <div className="flex flex-col items-center gap-2 rounded-xl border border-dashed border-border bg-muted/25 px-4 py-12 text-center">
      <FileTypeIcon name={item.name} mimeType={item.mime_type} size={34} />
      <strong className="text-sm">{t('share.yourFileIsReady')}</strong>
      <p className="text-xs text-muted-foreground">{t('share.useTheButtonBelowToGetTheFile')}</p>
    </div>
  )
}

function UploadCollection({
  info,
  file,
  busy,
  error,
  message,
  onFileChange,
  onSubmit,
}: {
  info: PublicLinkInfo
  file: File | null
  busy: boolean
  error: string
  message: string
  onFileChange: (file: File | null) => void
  onSubmit: (event: FormEvent) => void
}) {
  const policy = info.upload
  const accept = policy?.allowed_extensions.map((extension) => `.${extension}`).join(',')
  return (
    <form className="mx-auto flex max-w-xl flex-col gap-4" onSubmit={onSubmit}>
      <div className="rounded-xl border border-border/70 bg-muted/25 p-4">
        <div className="flex items-center gap-2 text-sm font-medium">
          <UploadSimple className="text-primary" />
          {t('share.uploadToCollection')}
        </div>
        <div className="mt-3 flex flex-wrap gap-2 text-xs text-muted-foreground">
          {policy?.allowed_extensions.length ? (
            <Badge variant="secondary">
              {t('share.allowedTypes')}: {policy.allowed_extensions.join(', ')}
            </Badge>
          ) : null}
          {policy?.max_files ? (
            <Badge variant="secondary">{t('share.maxFiles', [String(policy.max_files)])}</Badge>
          ) : null}
          {policy?.max_file_size ? (
            <Badge variant="secondary">
              {t('share.maxFileSize', [formatBytes(policy.max_file_size)])}
            </Badge>
          ) : null}
          {policy?.max_total_size ? (
            <Badge variant="secondary">
              {t('share.maxTotalSize', [formatBytes(policy.max_total_size)])}
            </Badge>
          ) : null}
        </div>
      </div>
      <Field>
        <FieldLabel htmlFor="public-upload-file">{t('share.chooseFile')}</FieldLabel>
        <Input
          id="public-upload-file"
          type="file"
          accept={accept || undefined}
          onChange={(event) => onFileChange(event.target.files?.[0] ?? null)}
        />
      </Field>
      {error && (
        <Alert variant="destructive">
          <WarningCircle />
          <AlertTitle>{t('share.uploadFailed')}</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
      {message && (
        <Alert className="border-success/20 bg-success/10">
          <ShieldCheck className="text-success" />
          <AlertDescription>{message}</AlertDescription>
        </Alert>
      )}
      <Button type="submit" size="lg" disabled={!file || busy}>
        {busy ? <Spinner data-icon="inline-start" /> : <UploadSimple data-icon="inline-start" />}
        {busy ? t('share.uploadingFile') : t('share.uploadFiles')}
      </Button>
      <ShareFooter info={info} />
    </form>
  )
}

function ShareFooter({ info }: { info: PublicLinkInfo }) {
  return (
    <div className="flex items-center justify-between gap-3 border-t border-border pt-4 text-xs text-muted-foreground">
      <span className="flex items-center gap-1.5">
        <ArrowLeft size={13} />
        {info.expires_at
          ? t('share.expires', [formatDate(info.expires_at)])
          : t('share.linkDoesNotExpire')}
      </span>
    </div>
  )
}
