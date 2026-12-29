import { api } from '@/api'
import type { TimelinePeriod } from '@/components/MediaTimeline'
import type { MediaAsset } from '@/types'
import type { MediaKind } from './config'

export interface MediaPage {
  items: MediaAsset[]
  next_cursor?: string | null
  has_more?: boolean
}

export function mediaPage(kind: MediaKind, period: TimelinePeriod | null, cursor?: string | null) {
  const query = new URLSearchParams({ kind, limit: '100' })
  if (period) {
    query.set('from', period.from)
    query.set('to', period.to)
  }
  if (cursor) query.set('cursor', cursor)
  return api.get<MediaPage>(`/media?${query}`)
}

