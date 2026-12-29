import { t } from '@/i18n'
import {
  Copy,
  File as FileIcon,
  Folder,
  WarningCircle,
} from '@phosphor-icons/react'
import { useCallback, useRef, useState } from 'react'
import { Modal } from '@/components/Modal'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import type { UploadCheck, UploadConflictPolicy } from '@/types'
import { formatBytes } from '@/utils'

export interface UploadConflictRequest {
  file: File
  check: UploadCheck
  resolve: (policy: UploadConflictPolicy) => void
}

export function useUploadConflictResolver() {
  const [pending, setPending] = useState<UploadConflictRequest | null>(null)
  const pendingRef = useRef<UploadConflictRequest | null>(null)
  const resolveConflict = useCallback((file: File, check: UploadCheck) => {
    return new Promise<UploadConflictPolicy>((resolve) => {
      const request = { file, check, resolve }
      pendingRef.current = request
      setPending(request)
    })
  }, [])
  const choose = useCallback((policy: UploadConflictPolicy) => {
    if (!pendingRef.current) return
    pendingRef.current.resolve(policy)
    pendingRef.current = null
    setPending(null)
  }, [])
  const discard = useCallback(() => choose('skip'), [choose])
  return { pending, resolveConflict, choose, discard }
}

interface UploadConflictDialogProps {
  pending: UploadConflictRequest | null
  onChoose: (policy: UploadConflictPolicy) => void
}

function ConflictItem({
  node,
  label,
}: {
  node: NonNullable<UploadCheck['name_conflict']>
  label: string
}) {
  const Icon = node.kind === 'folder' ? Folder : FileIcon
  return (
    <div className="flex items-center gap-3 rounded-lg border border-border bg-background px-3 py-2.5">
      <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-muted text-muted-foreground">
        <Icon size={18} />
      </span>
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm font-medium">{node.name}</p>
        <p className="text-[11px] text-muted-foreground">
          {node.kind === 'folder' ? t('upload.folder') : formatBytes(node.size_bytes)} · {label}
        </p>
      </div>
    </div>
  )
}

export function UploadConflictDialog({ pending, onChoose }: UploadConflictDialogProps) {
  if (!pending) return null
  const { file, check } = pending
  const nameConflict = check.name_conflict
  const duplicate = check.content_duplicate
  const isFolderConflict = nameConflict?.kind === 'folder'
  const title =
    nameConflict && duplicate
      ? t('upload.nameConflictsAndDuplicateContentDetected')
      : nameConflict
        ? isFolderConflict
          ? t('upload.aFolderWithThisNameAlreadyExists')
          : t('upload.aFileWithThisNameAlreadyExists')
        : t('upload.filesWithDuplicateContentFound')
  const description =
    nameConflict && duplicate
      ? t('upload.anItemWithThisNameExistsAtTheDestinationAndAnIdenticalFile')
      : isFolderConflict
        ? t('upload.aFolderCannotBeOverwrittenByAFileSkipItOrKeepBothWithAutomatic')
        : nameConflict
          ? t('upload.aFileWithThisNameAlreadyExistsAtTheDestinationSkipItKeepBothOr')
          : t('upload.anIdenticalFileAlreadyExistsInTheCloudReferencingItAddsAnEntry')

  return (
    <Modal
      open
      title={title}
      description={description}
      onClose={() => onChoose('skip')}
      contentClassName="sm:max-w-lg"
      footer={(
        <>
          <Button variant="ghost" onClick={() => onChoose('skip')}>
            {[' ', t('upload.skip'), ' ']}</Button>
          <Button variant="outline" onClick={() => onChoose('keep_both')}>
            {duplicate
              ? nameConflict
                ? t('upload.referenceAndKeepBoth')
                : t('upload.referenceInThisFolder')
              : t('upload.keepBoth')}
          </Button>
          {check.overwrite_target && (
            <Button variant="destructive" onClick={() => onChoose('overwrite')}>
              {[' ', t('upload.replaceOriginal'), ' ']}</Button>
          )}
        </>
      )}
    >
      <div className="space-y-3">
        <div className="flex items-center gap-3 rounded-xl border border-border bg-muted/35 px-3.5 py-3">
          <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-background text-primary shadow-sm">
            <FileIcon size={20} />
          </span>
          <div className="min-w-0 flex-1">
            <p className="truncate text-sm font-medium">{file.name}</p>
            <p className="mt-0.5 truncate font-mono text-[11px] text-muted-foreground">
              SHA-256 {check.checksum_sha256.slice(0, 16)}…
            </p>
          </div>
          <Badge variant="secondary" className="shrink-0 tabular-nums">
            {formatBytes(file.size)}
          </Badge>
        </div>

        {nameConflict && (
          <div className="rounded-xl border border-border p-3.5">
            <div className="mb-2.5 flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
              <WarningCircle size={15} />
              {[' ', t('upload.nameConflicts'), ' ']}</div>
            <ConflictItem node={nameConflict} label={t('upload.destinationAlreadyExists')} />
            {check.suggested_name && (
              <p className="mt-3 text-xs leading-5 text-muted-foreground">
                {[' ', t('upload.choosingKeepBothSavesTheFileAs'), ' ']}<span className="mx-1 font-medium text-foreground">{check.suggested_name}</span>
              </p>
            )}
          </div>
        )}

        {duplicate && (
          <div className="rounded-xl border border-border p-3.5">
            <div className="mb-2.5 flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
              <Copy size={15} />
              {[' ', t('upload.duplicateContentSha256AndSizeMatch'), ' ']}</div>
            <ConflictItem node={duplicate} label={t('upload.identicalContentAlreadyExists')} />
            <p className="mt-3 text-xs leading-5 text-muted-foreground">
              {[' ', t('upload.referencingAnExistingFileDoesNotUploadDataAgainMultipleFolders'), ' ']}</p>
          </div>
        )}
      </div>
    </Modal>
  )
}
