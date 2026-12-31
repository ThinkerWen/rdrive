import { t } from '@/i18n'
import type { MediaAsset } from '@/types'
import { formatBytes, formatDate } from '@/utils'
import type { MediaKind } from './config'

export function formatTime(seconds: number) {
  if (!Number.isFinite(seconds) || seconds < 0) return '0:00'
  const total = Math.floor(seconds)
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, '0')}`
}

const BROWSER_IMAGE_MIMES = new Set([
  'image/jpeg',
  'image/jpg',
  'image/png',
  'image/webp',
  'image/gif',
  'image/avif',
  'image/svg+xml',
])

export function isAcceptedMediaFile(file: File, kind: MediaKind, prefix: string) {
  if (file.type.startsWith(prefix)) return true
  const name = file.name.toLowerCase()
  if (kind === 'photo') return name.endsWith('.heic') || name.endsWith('.heif')
  if (kind === 'video') return /\.(mov|mp4|m4v|webm|mkv)$/.test(name)
  return /\.(mp3|m4a|aac|flac|wav|ogg|opus)$/.test(name)
}

export function derivativeUrl(asset: MediaAsset, profile: string) {
  return `/api/v1/nodes/${asset.primary_file_id}/derivatives/${profile}`
}

export function hasProfile(asset: MediaAsset, profile: string) {
  return asset.available_profiles?.includes(profile) ?? false
}

export function hasLiveMotion(asset: MediaAsset) {
  return Boolean(asset.subtype) && hasProfile(asset, 'motion_preview')
}

export function isPendingMedia(asset: MediaAsset) {
  return asset.processing_status === 'pending' || asset.processing_status === 'processing'
}

export function isBrowserImage(asset: MediaAsset) {
  return BROWSER_IMAGE_MIMES.has(asset.mime_type.toLowerCase())
}

export function imageSource(asset: MediaAsset, variant: 'thumb' | 'preview') {
  if (variant === 'thumb') {
    if (hasProfile(asset, 'thumb_md')) return derivativeUrl(asset, 'thumb_md')
    if (hasProfile(asset, 'thumb_sm')) return derivativeUrl(asset, 'thumb_sm')
    if (hasProfile(asset, 'preview_web')) return derivativeUrl(asset, 'preview_web')
  } else if (hasProfile(asset, 'preview_web')) {
    return derivativeUrl(asset, 'preview_web')
  }
  return `/api/v1/nodes/${asset.primary_file_id}/content`
}

export function hasThumbnail(asset: MediaAsset) {
  return hasProfile(asset, 'thumb_md')
    || hasProfile(asset, 'thumb_sm')
    || hasProfile(asset, 'preview_web')
}

export function thumbnailSrcSet(asset: MediaAsset) {
  const candidates: string[] = []
  if (hasProfile(asset, 'thumb_sm')) candidates.push(`${derivativeUrl(asset, 'thumb_sm')} 1x`)
  if (hasProfile(asset, 'thumb_md')) candidates.push(`${derivativeUrl(asset, 'thumb_md')} 2x`)
  return candidates.length > 1 ? candidates.join(', ') : undefined
}

export function mediaDescription(asset: MediaAsset) {
  const parts = [formatBytes(asset.size_bytes)]
  if (asset.width && asset.height) parts.push(`${asset.width} × ${asset.height}`)
  if (hasLiveMotion(asset) && asset.motion_duration_ms) {
    parts.push(t('gallery.livePhotoSeconds', [(asset.motion_duration_ms / 1000).toFixed(1)]))
  }
  parts.push(formatDate(asset.capture_time ?? asset.created_at))
  return parts.join(' · ')
}


export function formatDuration(milliseconds: number) {
  const seconds = Math.max(0, milliseconds / 1000)
  if (seconds >= 60) return formatTime(seconds)
  return t('gallery.seconds', [formatDecimal(seconds, 1)])
}

export function formatBitrate(bitsPerSecond: number) {
  if (bitsPerSecond >= 1_000_000) {
    return `${formatDecimal(bitsPerSecond / 1_000_000, 2)} Mbps`
  }
  if (bitsPerSecond >= 1_000) {
    return `${formatDecimal(bitsPerSecond / 1_000, 1)} Kbps`
  }
  return `${bitsPerSecond} bps`
}

export function formatDecimal(value: number, digits: number) {
  return value.toFixed(digits).replace(/\.?0+$/, '')
}
