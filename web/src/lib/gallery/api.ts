import { api } from '@/api'
import type { MediaAsset } from '@/types'
import type { MediaKind } from './config'

export interface MediaPage {
  items: MediaAsset[]
  next_cursor?: string | null
  has_more?: boolean
}

export interface MediaPageFilter {
  archived?: boolean
  favorite?: boolean
}

export function mediaPage(
  kind: MediaKind,
  cursor?: string | null,
  filter?: MediaPageFilter,
) {
  const query = new URLSearchParams({ kind, limit: '100' })
  if (cursor) query.set('cursor', cursor)
  if (filter?.archived) query.set('archived', 'true')
  if (filter?.favorite) query.set('favorite', 'true')
  return api.get<MediaPage>(`/media?${query}`)
}

