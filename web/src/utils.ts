import type { UploadFinalizeResult } from './types'
import { currentLocale, t } from './i18n'

export function formatBytes(bytes: number): string {
  if (bytes === 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1)
  const value = bytes / 1024 ** index
  return `${value >= 10 || index === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[index]}`
}

export function formatDate(value: string | null | undefined): string {
  if (!value) return '—'
  return new Intl.DateTimeFormat(currentLocale(), {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  }).format(new Date(value))
}

export function relativeTime(value: string | null | undefined): string {
  if (!value) return t('common.never')
  const seconds = Math.floor((Date.now() - new Date(value).getTime()) / 1000)
  if (seconds < 60) return t('common.justNow')
  if (seconds < 3600) return t('common.minutesAgo', [Math.floor(seconds / 60)])
  if (seconds < 86400) return t('common.hoursAgo', [Math.floor(seconds / 3600)])
  return t('common.daysAgo', [Math.floor(seconds / 86400)])
}

export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : t('common.somethingWentWrongPleaseTryAgain')
}

export function uploadSuccessMessage(
  result: UploadFinalizeResult,
  completedMessage: string,
): string {
  if (result.overwritten) return t('common.replacedTheOriginalFile', [result.node.name])
  if (result.renamed) return t('common.savedWithANewName', [result.node.name])
  if (result.blob_reused) return t('common.savedByReferencingAnExistingCloudFile', [result.node.name])
  return completedMessage
}
