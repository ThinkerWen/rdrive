import { t } from '@/i18n'
import { Button } from '@/components/ui/button'
import { Progress } from '@/components/ui/progress'
import { UploadConflictDialog } from '@/components/UploadConflictDialog'
import type { useFileUploader } from '@/lib/use-file-uploader'

export function UploadStatus({ uploader, uploadLabel }: {
  uploader: ReturnType<typeof useFileUploader>
  uploadLabel: (name: string) => string
}) {
  function statusText(reason?: string) {
    if (reason === 'offline') return t('upload.networkUnavailableUploadProgressIsSaved')
    if (reason === 'network') return t('upload.networkErrorUploadProgressIsSaved')
    if (reason === 'interrupted') return t('upload.uploadInterruptedPleaseChooseTheOriginalFileAgain')
    return t('upload.paused')
  }

  return (
    <>
      {uploader.active && (
        <div className="flex shrink-0 items-center gap-3 border-b border-border bg-accent/50 px-4 py-2.5">
          <span className="size-4 animate-spin rounded-full border-2 border-primary border-t-transparent" />
          <span className="min-w-0 flex-1 truncate text-xs">
            {uploader.pending
              ? t('upload.waitingToResolveTheConflictFor', [uploader.pending.file.name])
              : uploadLabel(uploader.active.name)}
          </span>
          <Progress value={uploader.active.progress} className="hidden w-40 sm:flex" />
          <span className="w-8 text-right text-xs tabular-nums text-muted-foreground">
            {uploader.active.progress}%
          </span>
          {uploader.active.sessionId && (
            <div className="flex shrink-0 items-center gap-0.5">
              <Button
                variant="ghost"
                size="sm"
                className="h-7 px-2 text-xs"
                onClick={() => uploader.pause(uploader.active?.sessionId)}
              >
                {[' ', t('upload.pause'), ' ']}</Button>
              <Button
                variant="ghost"
                size="sm"
                className="h-7 px-2 text-xs text-destructive hover:text-destructive"
                onClick={() => void uploader.cancel(uploader.active?.sessionId)}
              >
                {[' ', t('upload.cancel'), ' ']}</Button>
            </div>
          )}
        </div>
      )}
      {uploader.queue.map(record => (
        <div
          key={record.key}
          className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 border-b border-border bg-muted/20 px-4 py-2.5"
        >
          <div className="min-w-0 flex-1 basis-52">
            <div className="flex items-center gap-2 text-xs">
              <span className="truncate font-medium">{record.displayName}</span>
              {record.status !== 'cancelling' && (
                <span className="shrink-0 text-[11px] tabular-nums text-muted-foreground">
                  {record.progress}%
                </span>
              )}
            </div>
            <p className="mt-0.5 truncate text-[11px] text-muted-foreground">
              {record.status === 'cancelling'
                ? t('upload.cancellingAndReleasingTheReservation')
                : record.status === 'needs_file'
                  ? t('upload.uploadInterruptedPleaseChooseTheOriginalFileAgain')
                  : statusText(record.reason)}
            </p>
          </div>
          <div className="flex shrink-0 items-center gap-1">
            {record.status === 'paused' && (
              <Button
                variant="outline"
                size="sm"
                className="h-7 px-2.5 text-xs"
                onClick={() => void uploader.resume(record.sessionId)}
              >
                {[' ', t('upload.continue'), ' ']}</Button>
            )}
            {record.status === 'needs_file' && (
              <Button
                variant="outline"
                size="sm"
                className="h-7 px-2.5 text-xs"
                onClick={() => uploader.openPicker(record.sessionId)}
              >
                {[' ', t('upload.chooseFile'), ' ']}</Button>
            )}
            {record.status === 'cancelling' && (
              <Button
                variant="outline"
                size="sm"
                className="h-7 px-2.5 text-xs"
                onClick={() => uploader.retryCancel(record.sessionId)}
              >
                {[' ', t('upload.retryCancel'), ' ']}</Button>
            )}
            {record.status !== 'cancelling' && (
              <Button
                variant="ghost"
                size="sm"
                className="h-7 px-2 text-xs text-destructive hover:text-destructive"
                onClick={() => void uploader.cancel(record.sessionId)}
              >
                {[' ', t('upload.cancelUpload'), ' ']}</Button>
            )}
          </div>
        </div>
      ))}
      <UploadConflictDialog pending={uploader.pending} onChoose={uploader.choose} />
    </>
  )
}
