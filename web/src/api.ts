import { createSHA256 } from 'hash-wasm'
import type {
  ImagebedUploadResponse,
  UploadCheck,
  UploadConflictPolicy,
  UploadFinalizeResult,
  UploadSession,
  User,
} from './types'

async function sha256File(file: File): Promise<string> {
  const hasher = await createSHA256()
  hasher.init()
  const chunkSize = 4 * 1024 * 1024
  for (let offset = 0; offset < file.size; offset += chunkSize) {
    const chunk = file.slice(offset, Math.min(file.size, offset + chunkSize))
    hasher.update(new Uint8Array(await chunk.arrayBuffer()))
  }
  return hasher.digest('hex')
}

export class ApiError extends Error {
  code: string
  status: number

  constructor(message: string, code = 'request_failed', status = 500) {
    super(message)
    this.name = 'ApiError'
    this.code = code
    this.status = status
  }
}

interface RequestOptions extends RequestInit {
  body?: BodyInit | null
}

const API_ROOT = '/api/v1'

export async function request<T>(path: string, options: RequestOptions = {}): Promise<T> {
  const headers = new Headers(options.headers)
  if (options.body && !(options.body instanceof FormData) && !(options.body instanceof Blob)) {
    headers.set('Content-Type', 'application/json')
  }
  const response = await fetch(`${API_ROOT}${path}`, {
    ...options,
    headers,
    credentials: 'include',
  })
  if (!response.ok) {
    let message = `请求失败 (${response.status})`
    let code = 'request_failed'
    try {
      const payload = await response.json()
      message = payload?.error?.message ?? message
      code = payload?.error?.code ?? code
    } catch {
      // Preserve the status fallback when a proxy returns a non-JSON error.
    }
    throw new ApiError(message, code, response.status)
  }
  if (response.status === 204) return undefined as T
  return response.json() as Promise<T>
}

export const api = {
  get: <T>(path: string) => request<T>(path),
  post: <T>(path: string, body?: unknown) =>
    request<T>(path, { method: 'POST', body: body === undefined ? undefined : JSON.stringify(body) }),
  put: <T>(path: string, body?: unknown, headers?: HeadersInit) =>
    request<T>(path, {
      method: 'PUT',
      body: body === undefined ? undefined : JSON.stringify(body),
      headers,
    }),
  patch: <T>(path: string, body: unknown) =>
    request<T>(path, { method: 'PATCH', body: JSON.stringify(body) }),
  delete: <T>(path: string) => request<T>(path, { method: 'DELETE' }),
}

export function uploadImagebedImage(file: File): Promise<ImagebedUploadResponse> {
  const form = new FormData()
  form.set('file', file)
  return request<ImagebedUploadResponse>('/imagebed/images', {
    method: 'POST',
    body: form,
  })
}

export function uploadAvatar(file: File): Promise<{ user: User }> {
  const form = new FormData()
  form.set('file', file)
  return request<{ user: User }>('/auth/avatar', {
    method: 'PUT',
    body: form,
  })
}

function uploadPolicy(policy: UploadConflictPolicy, check: UploadCheck) {
  const params = new URLSearchParams({ policy })
  if (policy === 'overwrite' && check.overwrite_target) {
    params.set('expected_id', check.overwrite_target.id)
    params.set('expected_version', String(check.overwrite_target.version))
  }
  return params
}

export async function uploadFile(
  file: File,
  parentId: string | null,
  onProgress: (value: number) => void,
  options: {
    basePath?: string
    onConflict?: (file: File, check: UploadCheck) => Promise<UploadConflictPolicy>
  } = {},
): Promise<UploadFinalizeResult | null> {
  const basePath = options.basePath ?? '/uploads'
  const mimeType = inferMimeType(file)
  let checksum = ''
  try {
    checksum = await sha256File(file)
    onProgress(2)
    const lookup = {
      parent_id: parentId,
      name: file.name,
      size_bytes: file.size,
      mime_type: mimeType,
      checksum_sha256: checksum,
    }
    const preflight = await api.post<UploadCheck>(`${basePath}/preflight`, lookup)
    if (preflight.content_duplicate) {
      const policy: UploadConflictPolicy = options.onConflict
        ? await options.onConflict(file, preflight)
        : 'reuse'
      if (policy === 'skip') return null
      try {
        const result = await api.post<UploadFinalizeResult>(
          `${basePath}/instant?${uploadPolicy(policy, preflight)}`,
          lookup,
        )
        onProgress(100)
        return result
      } catch (cause) {
        if (
          !(cause instanceof ApiError && (cause.status === 404 || cause.status === 409))
        ) {
          throw cause
        }
      }
    }
  } catch (cause) {
    if (cause instanceof ApiError && cause.status === 412) throw cause
  }
  const session = await api.post<UploadSession>(basePath, {
    parent_id: parentId,
    name: file.name,
    size_bytes: file.size,
    mime_type: mimeType,
  })
  let finished = false
  try {
    for (let part = 1; part <= session.part_count; part += 1) {
      const start = (part - 1) * session.chunk_size
      const end = Math.min(file.size, start + session.chunk_size)
      const chunk = file.slice(start, end)
      const response = await fetch(`${API_ROOT}${basePath}/${session.id}/parts/${part}`, {
        method: 'PUT',
        credentials: 'include',
        body: chunk,
      })
      if (!response.ok) {
        const payload = await response.json().catch(() => null)
        throw new ApiError(
          payload?.error?.message ?? '分片上传失败',
          payload?.error?.code,
          response.status,
        )
      }
      onProgress(Math.round((part / session.part_count) * 88))
    }
    for (let attempt = 0; attempt < 3; attempt += 1) {
      const check = await api.post<UploadCheck>(`${basePath}/${session.id}/check`)
      onProgress(95)
      const hasConflict = Boolean(check.name_conflict || check.content_duplicate)
      const policy: UploadConflictPolicy = hasConflict
        ? options.onConflict
          ? await options.onConflict(file, check)
          : check.name_conflict
            ? 'strict'
            : 'reuse'
        : 'strict'
      if (policy === 'skip') {
        await api.delete(`${basePath}/${session.id}`)
        finished = true
        return null
      }
      try {
        const result = await api.post<UploadFinalizeResult>(
          `${basePath}/${session.id}/complete?${uploadPolicy(policy, check)}`,
        )
        onProgress(100)
        finished = true
        return result
      } catch (cause) {
        if (
          cause instanceof ApiError
          && cause.status === 409
          && cause.code === 'conflict'
          && attempt < 2
        ) {
          continue
        }
        throw cause
      }
    }
    throw new ApiError('上传冲突状态已变化，请重试', 'conflict', 409)
  } catch (cause) {
    if (!finished) {
      try {
        await api.delete(`${basePath}/${session.id}`)
      } catch {
        // 会话过期时由后台清理释放预留。
      }
    }
    throw cause
  }
}

function inferMimeType(file: File) {
  if (file.type && file.type !== 'application/octet-stream') return file.type
  const lowerName = file.name.toLowerCase()
  const baseName = lowerName.split(/[\\/]/).pop() ?? lowerName
  const special: Record<string, string> = {
    dockerfile: 'text/plain',
    makefile: 'text/plain',
    gnumakefile: 'text/plain',
    license: 'text/plain',
    '.gitignore': 'text/plain',
    '.dockerignore': 'text/plain',
    '.editorconfig': 'text/plain',
    '.env': 'text/plain',
    readme: 'text/markdown',
  }
  if (special[baseName]) return special[baseName]
  const extension = baseName.split('.').pop() ?? ''
  const inferred: Record<string, string> = {
    md: 'text/markdown',
    markdown: 'text/markdown',
    mdx: 'text/markdown',
    csv: 'text/csv',
    tsv: 'text/tab-separated-values',
    txt: 'text/plain',
    log: 'text/plain',
    json: 'application/json',
    jsonc: 'application/json',
    yaml: 'application/yaml',
    yml: 'application/yaml',
    toml: 'application/toml',
    xml: 'application/xml',
    html: 'text/html',
    htm: 'text/html',
    css: 'text/css',
    js: 'text/javascript',
    jsx: 'text/javascript',
    mjs: 'text/javascript',
    cjs: 'text/javascript',
    ts: 'text/typescript',
    tsx: 'text/typescript',
    mts: 'text/typescript',
    cts: 'text/typescript',
    rs: 'text/x-rust',
    py: 'text/x-python',
    sql: 'application/sql',
    sh: 'text/x-shellscript',
    bash: 'text/x-shellscript',
    zsh: 'text/x-shellscript',
    go: 'text/plain',
    java: 'text/plain',
    kt: 'text/plain',
    kts: 'text/plain',
    swift: 'text/plain',
    c: 'text/plain',
    h: 'text/plain',
    cc: 'text/plain',
    cpp: 'text/plain',
    cxx: 'text/plain',
    hpp: 'text/plain',
    cs: 'text/plain',
    rb: 'text/plain',
    php: 'text/plain',
    scss: 'text/plain',
    less: 'text/plain',
    diff: 'text/plain',
    patch: 'text/plain',
    heic: 'image/heic',
    heif: 'image/heif',
    jpg: 'image/jpeg',
    jpeg: 'image/jpeg',
    png: 'image/png',
    webp: 'image/webp',
    gif: 'image/gif',
    avif: 'image/avif',
    mov: 'video/quicktime',
    mp4: 'video/mp4',
    m4v: 'video/mp4',
    mp3: 'audio/mpeg',
    m4a: 'audio/mp4',
    flac: 'audio/flac',
    wav: 'audio/wav',
  }
  return inferred[extension] ?? (file.type || 'application/octet-stream')
}
