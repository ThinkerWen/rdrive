import { t } from '@/i18n'
import type { MediaAsset, MediaMetadata } from '@/types'
import { formatBytes, formatDate } from '@/utils'
import { formatBitrate, formatDecimal, formatDuration, formatTime, hasLiveMotion } from './media'

export interface DetailRow {
  label: string
  value: string
}


export function mediaStageFacts(asset: MediaAsset) {
  const facts: string[] = []
  const width = asset.metadata?.width ?? asset.width
  const height = asset.metadata?.height ?? asset.height
  if (width && height) facts.push(`${width} × ${height}`)
  const duration =
    asset.metadata?.duration_ms ??
    (hasLiveMotion(asset) ? asset.motion_duration_ms ?? undefined : undefined)
  if (duration) facts.push(formatDuration(duration))
  return facts
}

export function mediaContainerType(asset: MediaAsset) {
  const subtype =
    asset.mime_type.split('/')[1]?.split('+')[0]?.split(';')[0]?.toLowerCase() ?? ''
  const labels: Record<string, string> = {
    jpeg: 'JPEG',
    jpg: 'JPEG',
    png: 'PNG',
    webp: 'WEBP',
    heic: 'HEIC',
    heif: 'HEIF',
    avif: 'AVIF',
    quicktime: 'MOV',
    mp4: 'MP4',
    webm: 'WEBM',
    'x-matroska': 'MKV',
    mpeg: 'MP3',
    wav: 'WAV',
    'x-wav': 'WAV',
    flac: 'FLAC',
    ogg: 'OGG',
  }
  const codec = labels[subtype] ?? subtype.toUpperCase()
  const kind =
    asset.asset_kind === 'photo'
      ? t('gallery.image')
      : asset.asset_kind === 'video'
        ? t('gallery.videos')
        : t('gallery.audio')
  return `${codec || asset.mime_type} ${kind}`
}

export function mediaFileRows(asset: MediaAsset, metadata?: MediaMetadata): DetailRow[] {
  const rows: DetailRow[] = [
    { label: t('gallery.size'), value: formatBytes(asset.size_bytes) },
    { label: t('gallery.type'), value: asset.mime_type },
  ]
  const width = metadata?.width ?? asset.width ?? asset.metadata?.width
  const height = metadata?.height ?? asset.height ?? asset.metadata?.height
  if (width && height) rows.push({ label: t('gallery.dimensions'), value: `${width} × ${height}` })
  const duration =
    metadata?.duration_ms ??
    asset.metadata?.duration_ms ??
    (hasLiveMotion(asset) ? asset.motion_duration_ms ?? undefined : undefined)
  if (duration) rows.push({ label: t('gallery.duration'), value: formatDuration(duration) })
  const bitrate = metadata?.bitrate ?? asset.metadata?.bitrate
  if (bitrate) rows.push({ label: t('gallery.bitrate'), value: formatBitrate(bitrate) })
  const format = metadata?.format_long_name ?? metadata?.format ?? asset.metadata?.format
  if (format) rows.push({ label: t('gallery.format'), value: format })
  rows.push({ label: t('gallery.uploaded'), value: formatDate(asset.created_at) })
  return rows
}

export function mediaCaptureRows(metadata: MediaMetadata): DetailRow[] {
  const rows: DetailRow[] = []
  const capturedAt = metadata.captured_at_local
    ? `${metadata.captured_at_local}${metadata.timezone ? ` ${metadata.timezone}` : ''}`
    : metadata.captured_at
      ? formatDate(metadata.captured_at)
      : undefined
  if (capturedAt) rows.push({ label: t('gallery.captured'), value: capturedAt })
  const camera = [metadata.make, metadata.model].filter(Boolean).join(' ')
  if (camera) rows.push({ label: t('gallery.camera'), value: camera })
  const lens = [metadata.lens_make, metadata.lens_model].filter(Boolean).join(' ')
  if (lens) rows.push({ label: t('gallery.lens'), value: lens })
  if (metadata.exposure_time_text) {
    rows.push({ label: t('gallery.shutter'), value: metadata.exposure_time_text })
  }
  if (metadata.f_number !== undefined) {
    rows.push({ label: t('gallery.aperture'), value: `f/${formatDecimal(metadata.f_number, 1)}` })
  }
  if (metadata.iso !== undefined) rows.push({ label: 'ISO', value: String(metadata.iso) })
  if (metadata.focal_length_mm !== undefined) {
    rows.push({
      label: t('gallery.focalLength'),
      value: `${formatDecimal(metadata.focal_length_mm, 1)} mm`,
    })
  }
  if (metadata.focal_length_35mm !== undefined) {
    rows.push({ label: t('gallery.n35mmEquivalent'), value: `${metadata.focal_length_35mm} mm` })
  }
  if (metadata.exposure_bias_ev !== undefined) {
    const value = metadata.exposure_bias_ev
    rows.push({
      label: t('gallery.exposureCompensation'),
      value: `${value > 0 ? '+' : ''}${formatDecimal(value, 2)} EV`,
    })
  }
  if (metadata.exposure_program) rows.push({ label: t('gallery.exposureMode'), value: metadata.exposure_program })
  if (metadata.metering_mode) rows.push({ label: t('gallery.metering'), value: metadata.metering_mode })
  if (metadata.white_balance) rows.push({ label: t('gallery.whiteBalance'), value: metadata.white_balance })
  if (metadata.flash) rows.push({ label: t('gallery.flash'), value: metadata.flash })
  return rows
}

export function mediaAttributionRows(metadata: MediaMetadata): DetailRow[] {
  const rows: DetailRow[] = []
  if (metadata.creator) rows.push({ label: t('gallery.creator'), value: metadata.creator })
  if (metadata.copyright) rows.push({ label: t('gallery.copyright'), value: metadata.copyright })
  if (metadata.software) rows.push({ label: t('gallery.software'), value: metadata.software })
  if (metadata.description) rows.push({ label: t('gallery.description'), value: metadata.description })
  return rows
}

export function mediaMusicRows(metadata: MediaMetadata): DetailRow[] {
  const rows: DetailRow[] = []
  if (metadata.title) rows.push({ label: t('gallery.title'), value: metadata.title })
  if (metadata.artist) rows.push({ label: t('gallery.artist'), value: metadata.artist })
  if (metadata.album) rows.push({ label: t('gallery.album'), value: metadata.album })
  if (metadata.album_artist) rows.push({ label: t('gallery.albumArtist'), value: metadata.album_artist })
  if (metadata.composer) rows.push({ label: t('gallery.composer'), value: metadata.composer })
  if (metadata.genre) rows.push({ label: t('gallery.genre'), value: metadata.genre })
  if (metadata.track_number !== undefined) {
    rows.push({ label: t('gallery.track'), value: String(metadata.track_number) })
  }
  if (metadata.disc_number !== undefined) {
    rows.push({ label: t('gallery.disc'), value: String(metadata.disc_number) })
  }
  return rows
}

export function mediaTechnicalRows(
  metadata: MediaMetadata,
  kind: MediaAsset['asset_kind'],
): DetailRow[] {
  const rows: DetailRow[] = []
  if (metadata.video_codec || metadata.video_codec_long) {
    const codec = [metadata.video_codec, metadata.profile].filter(Boolean).join(' · ')
    rows.push({
      label: kind === 'photo' ? t('gallery.imageCodec') : t('gallery.videoCodec'),
      value: codec || metadata.video_codec_long || '',
    })
  }
  if (kind === 'video' && metadata.video_bitrate) {
    rows.push({ label: t('gallery.videoBitrate'), value: formatBitrate(metadata.video_bitrate) })
  }
  if (kind === 'video' && metadata.frame_rate !== undefined) {
    rows.push({ label: t('gallery.frameRate'), value: `${formatDecimal(metadata.frame_rate, 2)} fps` })
  }
  if (metadata.audio_codec || metadata.audio_codec_long) {
    rows.push({
      label: t('gallery.audioCodec'),
      value: metadata.audio_codec_long ?? metadata.audio_codec ?? '',
    })
  }
  if (metadata.audio_bitrate) {
    rows.push({ label: t('gallery.audioBitrate'), value: formatBitrate(metadata.audio_bitrate) })
  }
  if (metadata.sample_rate !== undefined) {
    rows.push({
      label: t('gallery.sampleRate'),
      value: `${formatDecimal(metadata.sample_rate / 1000, 1)} kHz`,
    })
  }
  if (metadata.channels !== undefined) {
    rows.push({
      label: t('gallery.channels'),
      value: `${metadata.channels}${metadata.channel_layout ? ` · ${metadata.channel_layout}` : ''}`,
    })
  }
  const color = [metadata.color_space, metadata.color_transfer, metadata.color_primaries]
    .filter(Boolean)
    .filter((value, index, values) => values.indexOf(value) === index)
    .join(' / ')
  if (color) rows.push({ label: t('gallery.color'), value: color })
  if (metadata.pixel_format) rows.push({ label: t('gallery.pixelFormat'), value: metadata.pixel_format })
  if (metadata.rotation) rows.push({ label: t('gallery.rotation'), value: `${metadata.rotation}°` })
  return rows.filter((row) => row.value)
}
