import { t } from '@/i18n'
import type { ImagebedUploadResponse, User } from './types'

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
    let message = t('common.requestFailed', [response.status])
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

export function inferMimeType(file: File) {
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
