import {
  Copy,
  File as FileIcon,
  Folder,
  WarningCircle,
} from '@phosphor-icons/react'
import { useCallback, useState } from 'react'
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
  const resolveConflict = useCallback((file: File, check: UploadCheck) => {
    return new Promise<UploadConflictPolicy>((resolve) => {
      setPending({ file, check, resolve })
    })
  }, [])
  const choose = useCallback(
    (policy: UploadConflictPolicy) => {
      if (!pending) return
      pending.resolve(policy)
      setPending(null)
    },
    [pending],
  )
  return { pending, resolveConflict, choose }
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
          {node.kind === 'folder' ? '文件夹' : formatBytes(node.size_bytes)} · {label}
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
      ? '检测到同名与重复内容'
      : nameConflict
        ? isFolderConflict
          ? '已存在同名文件夹'
          : '已存在同名文件'
        : '发现内容重复的文件'
  const description =
    nameConflict && duplicate
      ? '目标位置已有同名项目，并且云端已有内容完全一致的文件。'
      : isFolderConflict
        ? '同名文件夹不能被文件覆盖，可以跳过或使用自动重命名保留。'
        : nameConflict
          ? '目标位置已有同名文件，请选择跳过、保留两项或覆盖原文件。'
          : '云端已存在内容完全相同的文件。引用只会在当前目录增加入口，不会重复上传或占用额外空间。'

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
            跳过
          </Button>
          <Button variant="outline" onClick={() => onChoose('keep_both')}>
            {duplicate
              ? nameConflict
                ? '引用并保留'
                : '引用到当前目录'
              : '仍然保留'}
          </Button>
          {check.overwrite_target && (
            <Button variant="destructive" onClick={() => onChoose('overwrite')}>
              覆盖原文件
            </Button>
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
              同名冲突
            </div>
            <ConflictItem node={nameConflict} label="目标位置已存在" />
            {check.suggested_name && (
              <p className="mt-3 text-xs leading-5 text-muted-foreground">
                选择“仍然保留”时，将自动保存为
                <span className="mx-1 font-medium text-foreground">{check.suggested_name}</span>
              </p>
            )}
          </div>
        )}

        {duplicate && (
          <div className="rounded-xl border border-border p-3.5">
            <div className="mb-2.5 flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
              <Copy size={15} />
              内容重复 · SHA-256 与大小一致
            </div>
            <ConflictItem node={duplicate} label="已有相同内容" />
            <p className="mt-3 text-xs leading-5 text-muted-foreground">
              引用已有文件不会重新上传数据，多个目录共享同一份文件内容。
            </p>
          </div>
        )}
      </div>
    </Modal>
  )
}
