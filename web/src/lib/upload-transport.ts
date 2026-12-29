import { t } from '@/i18n'
import { createSHA256 } from 'hash-wasm'
import { api, ApiError } from '@/api'
import type {
  UploadCheck,
  UploadConflictPolicy,
  UploadFinalizeResult,
  UploadPart,
  UploadSession,
} from '@/types'

export type UploadBasePath = '/uploads' | '/vault/uploads'

export interface UploadLookup {
  parent_id: string | null
  name: string
  size_bytes: number
  mime_type: string
  checksum_sha256: string
}

function aborted() {
  return new DOMException('Upload paused', 'AbortError')
}

export async function hashUploadFile(file: Blob, signal?: AbortSignal) {
  const hasher = await createSHA256()
  hasher.init()
  const chunkSize = 4 * 1024 * 1024
  for (let offset = 0; offset < file.size; offset += chunkSize) {
    if (signal?.aborted) throw aborted()
    hasher.update(new Uint8Array(await file.slice(offset, offset + chunkSize).arrayBuffer()))
  }
  if (signal?.aborted) throw aborted()
  return hasher.digest('hex')
}

export function isRetryableUploadError(cause: unknown) {
  if (cause instanceof DOMException && cause.name === 'AbortError') return false
  if (cause instanceof ApiError) {
    return cause.status === 408
      || cause.status === 425
      || cause.status === 429
      || (cause.status >= 500 && cause.status !== 507)
  }
  return cause instanceof TypeError
}

function uploadPolicy(policy: UploadConflictPolicy, check: UploadCheck) {
  const params = new URLSearchParams({ policy })
  if (policy === 'overwrite' && check.overwrite_target) {
    params.set('expected_id', check.overwrite_target.id)
    params.set('expected_version', String(check.overwrite_target.version))
  }
  return params
}

export function preflightUpload(base: UploadBasePath, lookup: UploadLookup) {
  return api.post<UploadCheck>(`${base}/preflight`, lookup)
}

export function instantUpload(
  base: UploadBasePath,
  lookup: UploadLookup,
  policy: UploadConflictPolicy,
  check: UploadCheck,
) {
  return api.post<UploadFinalizeResult>(`${base}/instant?${uploadPolicy(policy, check)}`, lookup)
}

export async function createUploadSession(base: UploadBasePath, lookup: UploadLookup) {
  return api.post<UploadSession>(base, {
    parent_id: lookup.parent_id,
    name: lookup.name,
    size_bytes: lookup.size_bytes,
    mime_type: lookup.mime_type,
  })
}

export function getUploadSession(base: UploadBasePath, sessionId: string) {
  return api.get<UploadSession>(`${base}/${encodeURIComponent(sessionId)}`)
}

export function getUploadParts(base: UploadBasePath, sessionId: string) {
  return api.get<UploadPart[]>(`${base}/${encodeURIComponent(sessionId)}/parts`)
}

export async function putUploadPart(
  base: UploadBasePath,
  session: UploadSession,
  partNo: number,
  file: Blob,
  signal?: AbortSignal,
) {
  if (signal?.aborted) throw aborted()
  const start = (partNo - 1) * session.chunk_size
  const response = await fetch(
    `/api/v1${base}/${encodeURIComponent(session.id)}/parts/${partNo}`,
    {
      method: 'PUT',
      credentials: 'include',
      body: file.slice(start, Math.min(file.size, start + session.chunk_size)),
      signal,
    },
  )
  if (!response.ok) {
    const payload = await response.json().catch(() => null)
    throw new ApiError(
      payload?.error?.message ?? t('upload.chunkUploadFailed'),
      payload?.error?.code,
      response.status,
    )
  }
  return response.json() as Promise<UploadPart>
}

export function checkUpload(base: UploadBasePath, sessionId: string) {
  return api.post<UploadCheck>(`${base}/${encodeURIComponent(sessionId)}/check`)
}

export function completeUpload(
  base: UploadBasePath,
  sessionId: string,
  policy: UploadConflictPolicy = 'strict',
  check?: UploadCheck,
) {
  const query = check ? `?${uploadPolicy(policy, check)}` : ''
  return api.post<UploadFinalizeResult>(
    `${base}/${encodeURIComponent(sessionId)}/complete${query}`,
  )
}

export function cancelUpload(base: UploadBasePath, sessionId: string) {
  return api.delete<void>(`${base}/${encodeURIComponent(sessionId)}`)
}
