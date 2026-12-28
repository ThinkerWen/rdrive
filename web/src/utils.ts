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
  if (!value) return t('从未')
  const seconds = Math.floor((Date.now() - new Date(value).getTime()) / 1000)
  if (seconds < 60) return t('刚刚')
  if (seconds < 3600) return t('{0} 分钟前', [Math.floor(seconds / 60)])
  if (seconds < 86400) return t('{0} 小时前', [Math.floor(seconds / 3600)])
  return t('{0} 天前', [Math.floor(seconds / 86400)])
}

export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : '操作失败，请稍后重试'
}

export function uploadSuccessMessage(
  result: UploadFinalizeResult,
  completedMessage: string,
): string {
  if (result.overwritten) return `${result.node.name} 已覆盖原文件`
  if (result.renamed) return `${result.node.name} 已保存（同名已自动重命名）`
  if (result.blob_reused) return `${result.node.name} 已保存，已引用云端已有文件`
  return completedMessage
}
