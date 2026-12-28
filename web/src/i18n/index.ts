import { useSyncExternalStore } from 'react'
import { english } from './en'

export type Locale = 'zh-CN' | 'en'

const STORAGE_KEY = 'rdrive-locale'
const listeners = new Set<() => void>()

function storedLocale(): Locale {
  try {
    return localStorage.getItem(STORAGE_KEY) === 'en' ? 'en' : 'zh-CN'
  } catch {
    return 'zh-CN'
  }
}

let locale: Locale = storedLocale()

function syncDocumentLanguage() {
  document.documentElement.lang = locale
}

syncDocumentLanguage()

export function currentLocale(): Locale {
  return locale
}

export function subscribeLocale(listener: () => void) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function useLocale(): Locale {
  return useSyncExternalStore(subscribeLocale, currentLocale, currentLocale)
}

export function setLocale(next: Locale) {
  if (next === locale) return
  locale = next
  try {
    localStorage.setItem(STORAGE_KEY, next)
  } catch {
    // The choice still applies for the current browser session.
  }
  syncDocumentLanguage()
  listeners.forEach((listener) => listener())
}

const patterns: Array<[RegExp, (...groups: string[]) => string]> = [
  [/^(.+?) 的地理位置地图$/, (label) => `${label} location map`],
  [/^(.+?) 的头像$/, (name) => `${name}'s avatar`],
  [/^(.+?) 的播放器$/, (title) => `${title} player`],
  [/^(.+?) 已跳过$/, (name) => `${name} skipped`],
  [/^(.+?) 已复制$/, (label) => `${t(label)} copied`],
  [/^(.+?) 已上传$/, (name) => `${name} uploaded`],
  [/^(.+?) 上传完成$/, (name) => `${name} uploaded`],
  [/^(.+?) 已覆盖原文件$/, (name) => `${name} replaced the original file`],
  [/^(.+?) 已保存（同名已自动重命名）$/, (name) => `${name} saved with a new name`],
  [/^(.+?) 已保存，已引用云端已有文件$/, (name) => `${name} saved by referencing an existing cloud file`],
  [/^(.+?) 已存入私密空间$/, (name) => `${name} saved to the vault`],
  [/^(.+?)[：:](.+)$/, (label, detail) => `${t(label)}: ${detail}`],
  [/^已将 (\d+) 项加入集合$/, (count) => `Added ${count} ${count === '1' ? 'item' : 'items'} to the collection`],
  [/^已上传 (\d+) 张图片$/, (count) => `Uploaded ${count} ${count === '1' ? 'image' : 'images'}`],
  [/^已永久删除 (\d+) 个项目$/, (count) => `Permanently deleted ${count} ${count === '1' ? 'item' : 'items'}`],
  [/^已将 (\d+) 个项目移入回收站$/, (count) => `Moved ${count} ${count === '1' ? 'item' : 'items'} to Trash`],
  [/^已将 (\d+) 项加入集合$/, (count) => `Added ${count} ${count === '1' ? 'item' : 'items'} to the collection`],
  [/^维护完成：清理 (\d+) 个上传会话、(\d+) 个对象$/, (uploads, objects) => `Maintenance complete: cleaned up ${uploads} upload sessions and ${objects} objects`],
  [/^正在上传 (.+)$/, (name) => `Uploading ${name}`],
  [/^播放 (.+)$/, (name) => `Play ${name}`],
  [/^开启实况声音$/, () => 'Unmute Live Photo'],
  [/^静音实况$/, () => 'Mute Live Photo'],
  [/^(\d+) 分钟前$/, (count) => `${count} ${count === '1' ? 'minute' : 'minutes'} ago`],
  [/^(\d+) 小时前$/, (count) => `${count} ${count === '1' ? 'hour' : 'hours'} ago`],
  [/^(\d+) 天前$/, (count) => `${count} ${count === '1' ? 'day' : 'days'} ago`],
  [/^有效期至 (.+)$/, (value) => `Expires ${value}`],
  [/^已用 (.+)$/, (value) => `${value} used`],
  [/^其中 (.+) 为上传预留$/, (value) => `of which ${value} is reserved for uploads`],
  [/^最近活跃：$/, () => 'Last active: '],
]

export function t(
  source: string,
  values?: readonly unknown[],
): string {
  const interpolated = (template: string) => values
    ? template.replace(/\{(\d+)\}/g, (match, index) => (
        index < values.length ? String(values[Number(index)]) : match
      ))
    : template

  if (locale === 'zh-CN') return interpolated(source)

  const direct = english[source]
  if (direct) return interpolated(direct)

  for (const [pattern, render] of patterns) {
    const match = source.match(pattern)
    if (match) return interpolated(render(...match.slice(1)))
  }
  return interpolated(source)
}

export function useT() {
  useLocale()
  return t
}
