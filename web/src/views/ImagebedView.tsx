import { t } from '@/i18n'
import {
  ArrowSquareOut,
  ArrowsClockwise,
  ClockCounterClockwise,
  Copy,
  ImageSquare,
  LinkSimple,
  Trash,
  UploadSimple,
} from '@phosphor-icons/react'
import { useEffect, useRef, useState } from 'react'
import { api, uploadImagebedImage } from '@/api'
import { EmptyState } from '@/components/EmptyState'
import { Modal } from '@/components/Modal'
import { NodeVersionHistoryModal } from '@/components/NodeVersionHistoryModal'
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
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field'
import { Input } from '@/components/ui/input'
import { Skeleton } from '@/components/ui/skeleton'
import { Spinner } from '@/components/ui/spinner'
import { uploadDropHandlers } from '@/lib/upload-drop'
import { useServerEvents } from '@/lib/server-events'
import type { ImagebedImageView } from '@/types'
import { errorMessage, formatBytes, relativeTime } from '@/utils'

interface ImagebedViewProps {
  notify: (message: string, tone?: 'success' | 'error') => void
}

interface UploadStatus {
  current: number
  total: number
  name: string
}

export function ImagebedView({ notify }: ImagebedViewProps) {
  const [images, setImages] = useState<ImagebedImageView[]>([])
  const [loading, setLoading] = useState(true)
  const [uploading, setUploading] = useState<UploadStatus | null>(null)
  const [preview, setPreview] = useState<ImagebedImageView | null>(null)
  const [deleteTarget, setDeleteTarget] = useState<ImagebedImageView | null>(null)
  const [versionTarget, setVersionTarget] = useState<{ id: string; name: string } | null>(null)
  const [deleting, setDeleting] = useState(false)
  const fileInput = useRef<HTMLInputElement>(null)

  useServerEvents(['imagebed'], () => {
    void loadImages(false)
  })

  async function loadImages(showSpinner = true) {
    if (showSpinner) setLoading(true)
    try {
      const result = await api.get<{ items: ImagebedImageView[] }>('/imagebed/images')
      setImages(result.items)
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      if (showSpinner) setLoading(false)
    }
  }

  useEffect(() => {
    void loadImages()
  }, [])

  async function uploadImages(files: FileList | null) {
    if (!files || files.length === 0) return
    const selected = Array.from(files)
    let uploaded = 0
    try {
      for (const [index, file] of selected.entries()) {
        setUploading({ current: index + 1, total: selected.length, name: file.name })
        await uploadImagebedImage(file)
        uploaded += 1
      }
      notify(uploaded === 1 ? t('imagebed.imageUploaded') : t('imagebed.uploadedImages', [uploaded]))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      if (uploaded > 0) await loadImages(false)
      setUploading(null)
      if (fileInput.current) fileInput.current.value = ''
    }
  }

  async function deleteImage() {
    if (!deleteTarget) return
    setDeleting(true)
    try {
      await api.delete(`/imagebed/images/${deleteTarget.id}`)
      if (preview?.id === deleteTarget.id) setPreview(null)
      setDeleteTarget(null)
      await loadImages(false)
      notify(t('imagebed.imageMovedToTrashAndItsShortLinkIsNowInactive'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setDeleting(false)
    }
  }

  async function copyText(value: string, label: string) {
    try {
      await navigator.clipboard.writeText(value)
      notify(t('imagebed.copied', [label]))
    } catch {
      notify(t('imagebed.theBrowserBlockedClipboardAccessCopyItManually'), 'error')
    }
  }

  const totalSize = images.reduce((sum, image) => sum + image.size_bytes, 0)
  const uploadDrop = uploadDropHandlers(
    (files) => void uploadImages(files),
    Boolean(uploading),
  )

  return (
    <ViewShell>
      <ToolbarRow>
        <ToolbarCard>
          <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-accent text-accent-foreground">
            <ImageSquare weight="fill" size={18} />
          </span>
          <h1 className="shrink-0 text-sm font-semibold">{t('imagebed.imageBed')}</h1>
          {!loading && (
            <span className="truncate text-xs text-muted-foreground">
              {images.length} {[' ', t('imagebed.images'), ' ']}{formatBytes(totalSize)}
            </span>
          )}
        </ToolbarCard>
        <ToolbarActions>
          <Button
            variant="ghost"
            size="sm"
            disabled={loading || Boolean(uploading)}
            onClick={() => void loadImages(false)}
          >
            <ArrowsClockwise data-icon="inline-start" />
            <span className="hidden sm:inline">{t('imagebed.refresh')}</span>
          </Button>
          <Button
            size="sm"
            disabled={Boolean(uploading)}
            onClick={() => fileInput.current?.click()}
            {...uploadDrop}
          >
            {uploading ? (
              <Spinner data-icon="inline-start" />
            ) : (
              <UploadSimple data-icon="inline-start" />
            )}
            <span className="hidden sm:inline">{uploading ? t('imagebed.uploading') : t('imagebed.uploadImages')}</span>
          </Button>
          <input
            ref={fileInput}
            type="file"
            accept="image/png,image/jpeg,image/gif,image/webp,image/avif"
            multiple
            hidden
            onChange={(event) => void uploadImages(event.target.files)}
          />
        </ToolbarActions>
      </ToolbarRow>

      <Surface>
        {uploading && (
          <div className="flex shrink-0 items-center gap-3 border-b border-border bg-accent/50 px-4 py-2.5">
            <Spinner className="text-primary" />
            <span className="min-w-0 flex-1 truncate text-xs">
              {[' ', t('imagebed.uploading'), ' ']}{uploading.current}/{uploading.total} · {uploading.name}
            </span>
            <span className="text-xs tabular-nums text-muted-foreground">
              {Math.round(((uploading.current - 1) / uploading.total) * 100)}%
            </span>
          </div>
        )}

        {loading ? (
          <div className="grid grid-cols-2 content-start gap-x-4 gap-y-6 p-4 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
            {[0, 1, 2, 3, 4, 5].map((value) => (
              <div key={value} className="flex flex-col gap-2">
                <Skeleton className="aspect-[4/3] w-full rounded-2xl" />
                <Skeleton className="h-3 w-2/3" />
              </div>
            ))}
          </div>
        ) : images.length === 0 ? (
          <EmptyState
            icon={ImageSquare}
            title={t('imagebed.noImagesYet')}
            description={t('imagebed.uploadedImagesAutomaticallyReceiveAPublicShortLink')}
            action={(
              <Button size="sm" onClick={() => fileInput.current?.click()} {...uploadDrop}>
                <UploadSimple data-icon="inline-start" />
                {[' ', t('imagebed.uploadImages'), ' ']}</Button>
            )}
          />
        ) : (
          <>
            <div className="flex h-11 shrink-0 items-center justify-between border-b border-border px-4">
              <h2 className="truncate text-sm font-medium">{t('imagebed.allImages')}</h2>
              <span className="shrink-0 text-xs text-muted-foreground">{images.length} {[' ', t('imagebed.images2')]}</span>
            </div>
            <div className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto">
              <div className="grid grid-cols-2 gap-x-4 gap-y-6 p-4 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
                {images.map((image) => (
                  <ContextMenu key={image.id}>
                    <ContextMenuTrigger asChild>
                      <article className="group relative rounded-2xl">
                        <button
                          type="button"
                          className="block w-full text-left outline-none"
                          onClick={() => setPreview(image)}
                        >
                          <div className="relative aspect-[4/3] overflow-hidden rounded-2xl bg-muted/45">
                            <img
                              src={image.url}
                              alt={image.name}
                              loading="lazy"
                              className="size-full object-cover transition-transform duration-300 group-hover:scale-[1.03]"
                            />
                            <div className="pointer-events-none absolute inset-0 bg-gradient-to-t from-black/45 via-transparent to-transparent opacity-0 transition-opacity group-hover:opacity-100" />
                            <div className="pointer-events-none absolute inset-x-3 bottom-3 flex items-end justify-between gap-2 opacity-0 transition-opacity group-hover:opacity-100">
                              <span className="truncate rounded-md bg-background/85 px-1.5 py-0.5 text-[11px] text-foreground backdrop-blur">
                                {image.name}
                              </span>
                              <span className="shrink-0 rounded-md bg-background/85 px-1.5 py-0.5 text-[11px] text-muted-foreground backdrop-blur">
                                {formatBytes(image.size_bytes)}
                              </span>
                            </div>
                          </div>
                          <div className="mt-2 flex items-center justify-between gap-2 px-1">
                            <span className="truncate text-sm font-medium">{image.name}</span>
                            <span className="shrink-0 text-[11px] text-muted-foreground">
                              {relativeTime(image.created_at)}
                            </span>
                          </div>
                        </button>
                        <div className="absolute right-2 top-2 flex items-center gap-1 opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100">
                          <Button
                            variant="secondary"
                            size="icon-xs"
                            aria-label={t('imagebed.copyShortLink')}
                            onClick={() => void copyText(image.url, t('imagebed.shortLink'))}
                          >
                            <LinkSimple />
                          </Button>
                          <Button
                            variant="secondary"
                            size="icon-xs"
                            aria-label={t('imagebed.copyMarkdown')}
                            onClick={() => void copyText(image.markdown, 'Markdown')}
                          >
                            <Copy />
                          </Button>
                          <Button
                            variant="secondary"
                            size="icon-xs"
                            aria-label={t('imagebed.deleteImage')}
                            onClick={() => setDeleteTarget(image)}
                          >
                            <Trash />
                          </Button>
                        </div>
                      </article>
                    </ContextMenuTrigger>
                    <ContextMenuContent className="w-48">
                      <ContextMenuLabel className="max-w-56 truncate">{image.name}</ContextMenuLabel>
                      <ContextMenuSeparator />
                      <ContextMenuGroup>
                        <ContextMenuItem onSelect={() => setPreview(image)}>
                          <ImageSquare data-icon="inline-start" />
                          {[' ', t('imagebed.viewImage'), ' ']}</ContextMenuItem>
                        <ContextMenuItem
                          onSelect={() => setVersionTarget({ id: image.node_id, name: image.name })}
                        >
                          <ClockCounterClockwise data-icon="inline-start" />
                          {[' ', t('files.versions'), ' ']}</ContextMenuItem>
                        <ContextMenuItem onSelect={() => void copyText(image.url, t('imagebed.shortLink'))}>
                          <LinkSimple data-icon="inline-start" />
                          {[' ', t('imagebed.copyShortLink'), ' ']}</ContextMenuItem>
                        <ContextMenuItem onSelect={() => void copyText(image.markdown, 'Markdown')}>
                          <Copy data-icon="inline-start" />
                          {[' ', t('imagebed.copyMarkdown'), ' ']}</ContextMenuItem>
                        <ContextMenuItem asChild>
                          <a href={image.url} target="_blank" rel="noreferrer">
                            <ArrowSquareOut data-icon="inline-start" />
                            {[' ', t('imagebed.openOriginal'), ' ']}</a>
                        </ContextMenuItem>
                      </ContextMenuGroup>
                      <ContextMenuSeparator />
                      <ContextMenuItem
                        variant="destructive"
                        onSelect={() => setDeleteTarget(image)}
                      >
                        <Trash data-icon="inline-start" />
                        {[' ', t('imagebed.moveToTrash'), ' ']}</ContextMenuItem>
                    </ContextMenuContent>
                  </ContextMenu>
                ))}
              </div>
            </div>
          </>
        )}
      </Surface>

      <Modal
        open={Boolean(preview)}
        title={preview?.name ?? t('imagebed.imagePreview')}
        contentClassName="sm:max-w-2xl"
        onOpenAutoFocus={(event) => event.preventDefault()}
        onClose={() => setPreview(null)}
        footer={(
          <div className="flex items-center gap-2">
            {preview && (
              <Button
                variant="outline"
                onClick={() => {
                  setVersionTarget({ id: preview.node_id, name: preview.name })
                  setPreview(null)
                }}
              >
                <ClockCounterClockwise data-icon="inline-start" />
                {[' ', t('files.versions'), ' ']}
              </Button>
            )}
            <Button autoFocus onClick={() => setPreview(null)}>
              {[' ', t('imagebed.done'), ' ']}</Button>
          </div>
        )}
      >
        {preview && (
          <div className="flex flex-col gap-4">
            <div className="overflow-hidden rounded-xl bg-muted/45">
              <img
                src={preview.url}
                alt={preview.name}
                className="max-h-[48vh] w-full object-contain"
              />
            </div>
            <FieldGroup>
              <Field>
                <FieldLabel htmlFor="imagebed-preview-url">{t('imagebed.shortLink')}</FieldLabel>
                <div className="flex items-center gap-2">
                  <Input
                    id="imagebed-preview-url"
                    readOnly
                    value={preview.url}
                    className="font-mono text-xs"
                  />
                  <Button
                    variant="outline"
                    onClick={() => void copyText(preview.url, t('imagebed.shortLink'))}
                  >
                    <Copy data-icon="inline-start" />
                    {[' ', t('imagebed.copy'), ' ']}</Button>
                </div>
              </Field>
              <Field>
                <FieldLabel htmlFor="imagebed-preview-markdown">Markdown</FieldLabel>
                <div className="flex items-center gap-2">
                  <Input
                    id="imagebed-preview-markdown"
                    readOnly
                    value={preview.markdown}
                    className="font-mono text-xs"
                  />
                  <Button
                    variant="outline"
                    onClick={() => void copyText(preview.markdown, 'Markdown')}
                  >
                    <Copy data-icon="inline-start" />
                    {[' ', t('imagebed.copy'), ' ']}</Button>
                </div>
              </Field>
            </FieldGroup>
          </div>
        )}
      </Modal>

      <AlertDialog
        open={Boolean(deleteTarget)}
        onOpenChange={(open) => !open && setDeleteTarget(null)}
      >
        <AlertDialogContent className="sm:max-w-md">
          <AlertDialogHeader>
            <AlertDialogTitle>{t('imagebed.deleteThisImage')}</AlertDialogTitle>
            <AlertDialogDescription>
              {[' ', t('imagebed.theImageMovesToTrashAndItsPublicShortLinkStopsWorkingImmediately'), ' ']}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={deleting}>{t('imagebed.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              disabled={deleting}
              onClick={(event) => {
                event.preventDefault()
                void deleteImage()
              }}
            >
              {deleting && <Spinner />}
              {[' ', t('imagebed.moveToTrash'), ' ']}</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <NodeVersionHistoryModal
        target={versionTarget}
        notify={notify}
        onClose={() => setVersionTarget(null)}
        onChanged={() => void loadImages(false)}
      />
    </ViewShell>
  )
}
