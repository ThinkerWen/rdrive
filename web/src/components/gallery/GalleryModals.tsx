import { t } from '@/i18n'
import {
  Archive,
  Broadcast,
  DownloadSimple,
  PencilSimple,
  Star,
  Trash,
} from '@phosphor-icons/react'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field'
import { Input } from '@/components/ui/input'
import { Textarea } from '@/components/ui/textarea'
import { Modal } from '@/components/Modal'
import { MediaMetadataPanel } from '@/components/gallery/MediaMetadataPanel'
import { MediaStage } from '@/components/gallery/MediaStage'
import { derivativeUrl, hasLiveMotion, mediaDescription } from '@/lib/gallery/media'
import type { AssetReferences, MediaAsset } from '@/types'

interface CreateCollectionModalProps {
  open: boolean
  name: string
  description: string
  onNameChange: (value: string) => void
  onDescriptionChange: (value: string) => void
  onClose: () => void
  onCreate: () => void
  title?: string
  submitLabel?: string
}

export function CreateCollectionModal({
  open,
  name,
  description,
  onNameChange,
  onDescriptionChange,
  onClose,
  onCreate,
  title,
  submitLabel,
}: CreateCollectionModalProps) {
  return (
    <Modal
      open={open}
      title={title ?? t('gallery.newCollection')}
      description={t('gallery.collectionsOrganizeMediaAssetsWithoutOwningSeparateFiles')}
      onClose={onClose}
      footer={(
        <>
          <Button variant="ghost" onClick={onClose}>
            {[' ', t('gallery.cancel'), ' ']}</Button>
          <Button onClick={() => void onCreate()} disabled={!name.trim()}>
            {[' ', submitLabel ?? t('gallery.createCollection'), ' ']}</Button>
        </>
      )}
    >
      <FieldGroup>
        <Field>
          <FieldLabel htmlFor="collection-name">{t('gallery.collectionName')}</FieldLabel>
          <Input
            id="collection-name"
            value={name}
            onChange={(event) => onNameChange(event.target.value)}
            placeholder={t('gallery.forExample2026Trip')}
            autoFocus
          />
        </Field>
        <Field>
          <FieldLabel htmlFor="collection-description">{t('gallery.descriptionOptional')}</FieldLabel>
          <Textarea
            id="collection-description"
            rows={3}
            value={description}
            onChange={(event) => onDescriptionChange(event.target.value)}
            placeholder={t('gallery.describeWhatThisCollectionIsAbout')}
          />
        </Field>
      </FieldGroup>
    </Modal>
  )
}

interface MediaPreviewModalProps {
  preview: MediaAsset | null
  onClose: () => void
  onToggleFavorite: (asset: MediaAsset) => void
  onToggleArchive: (asset: MediaAsset) => void
  onEditCaptureTime: (asset: MediaAsset) => void
}

export function MediaPreviewModal({
  preview,
  onClose,
  onToggleFavorite,
  onToggleArchive,
  onEditCaptureTime,
}: MediaPreviewModalProps) {
  return (
    <Modal
      open={Boolean(preview)}
      title={preview?.name ?? ''}
      description={
        preview
          ? mediaDescription(preview)
          : undefined
      }
      onClose={onClose}
      contentClassName="max-h-[92vh] overflow-hidden rounded-2xl sm:max-w-6xl"
      footer={preview && (
        <>
          <Button variant="ghost" onClick={() => onToggleFavorite(preview)}>
            <Star
              data-icon="inline-start"
              weight={preview.favorite ? 'fill' : 'regular'}
            />
            {preview.favorite ? t('gallery.unfavorite') : t('gallery.favorite')}
          </Button>
          <Button variant="ghost" onClick={() => onToggleArchive(preview)}>
            <Archive data-icon="inline-start" />
            {preview.archived ? t('gallery.unarchive') : t('gallery.archive')}
          </Button>
          <Button variant="ghost" onClick={() => onEditCaptureTime(preview)}>
            <PencilSimple data-icon="inline-start" />
            {t('gallery.editCaptureTime')}
          </Button>
          {hasLiveMotion(preview) && (
            <Button variant="ghost" asChild>
              <a href={derivativeUrl(preview, 'motion_preview')}>
                <Broadcast data-icon="inline-start" />
                {[' ', t('gallery.downloadMotionClip'), ' ']}</a>
            </Button>
          )}
          <Button variant="outline" asChild>
            <a href={`/api/v1/nodes/${preview.primary_file_id}/content`}>
              <DownloadSimple data-icon="inline-start" />
              {[' ', t('gallery.downloadOriginal'), ' ']}</a>
          </Button>
        </>
      )}
    >
      {preview && (
        <div className="grid h-[min(68vh,700px)] min-h-[420px] grid-rows-[minmax(0,1fr)_minmax(0,44%)] gap-3 overflow-hidden lg:grid-cols-[minmax(0,1fr)_320px] lg:grid-rows-1">
          <MediaStage asset={preview} />
          <MediaMetadataPanel key={preview.primary_file_id} asset={preview} />
        </div>
      )}
    </Modal>
  )
}

interface TrashModalProps {
  target: { asset: MediaAsset; references: AssetReferences } | null
  selection: Set<string>
  busy: boolean
  onToggle: (nodeId: string, checked: boolean) => void
  onClose: () => void
  onConfirm: () => void
}

export function TrashModal({ target, selection, busy, onToggle, onClose, onConfirm }: TrashModalProps) {
  return (
    <Modal
      open={Boolean(target)}
      title={t('gallery.moveToTrash')}
      description={t('gallery.trashReferenceDescription')}
      onClose={() => {
        if (!busy) onClose()
      }}
      footer={(
        <>
          <Button
            variant="ghost"
            disabled={busy}
            onClick={onClose}
          >
            {[' ', t('gallery.cancel'), ' ']}</Button>
          <Button
            variant="destructive"
            disabled={selection.size === 0 || busy}
            onClick={() => void onConfirm()}
          >
            <Trash data-icon="inline-start" />
            {[' ', t('gallery.moveToTrash2')]}{selection.size})
          </Button>
        </>
      )}
    >
      <div className="space-y-1.5">
        {target?.references.references.map((reference) => {
          const checked = selection.has(reference.node_id)
          return (
            <label
              key={reference.node_id}
              className="flex cursor-pointer items-start gap-3 rounded-lg border border-border px-3 py-2.5 transition-colors hover:bg-muted/50"
            >
              <Checkbox
                checked={checked}
                onCheckedChange={(value) => onToggle(reference.node_id, value === true)}
              />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm font-medium">{reference.path}</span>
                <span className="mt-0.5 block text-xs text-muted-foreground">
                  {reference.role === 'motion' ? t('gallery.livePhotoMotionClip') : t('gallery.originalFile')}
                </span>
              </span>
            </label>
          )
        })}
      </div>
    </Modal>
  )
}
