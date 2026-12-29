import { isMessageKey, t } from '@/i18n'

export type DocumentPreviewKind = 'markdown' | 'csv' | 'code' | 'text'

export interface DocumentFormat {
  kind: DocumentPreviewKind
  language: string
  label: string
}

const LANGUAGE_ALIASES: Record<string, string> = {
  md: 'markdown',
  mdx: 'markdown',
  markdown: 'markdown',
  csv: 'csv',
  tsv: 'csv',
  text: 'plaintext',
  txt: 'plaintext',
  plain: 'plaintext',
  plaintext: 'plaintext',
  js: 'javascript',
  jsx: 'javascript',
  mjs: 'javascript',
  cjs: 'javascript',
  node: 'javascript',
  ts: 'typescript',
  tsx: 'typescript',
  mts: 'typescript',
  cts: 'typescript',
  py: 'python',
  python3: 'python',
  rs: 'rust',
  sh: 'bash',
  shell: 'bash',
  zsh: 'bash',
  console: 'bash',
  yml: 'yaml',
  htm: 'xml',
  html: 'xml',
  xhtml: 'xml',
  svg: 'xml',
  vue: 'xml',
  toml: 'toml',
  ini: 'ini',
  conf: 'ini',
  jsonc: 'json',
  json5: 'json',
  patch: 'diff',
  h: 'c',
  cc: 'cpp',
  cxx: 'cpp',
  hpp: 'cpp',
  hh: 'cpp',
  cs: 'csharp',
  rb: 'ruby',
  kt: 'kotlin',
  kts: 'kotlin',
  docker: 'dockerfile',
  dockerfile: 'dockerfile',
  mak: 'makefile',
  makefile: 'makefile',
  scss: 'css',
  less: 'css',
}

export const HIGHLIGHT_LANGUAGES = new Set([
  'bash',
  'c',
  'cpp',
  'csharp',
  'css',
  'diff',
  'dockerfile',
  'go',
  'ini',
  'java',
  'javascript',
  'json',
  'kotlin',
  'makefile',
  'markdown',
  'php',
  'plaintext',
  'python',
  'ruby',
  'rust',
  'sql',
  'swift',
  'typescript',
  'xml',
  'yaml',
])

const DOCUMENT_LANGUAGES = new Set([
  ...HIGHLIGHT_LANGUAGES,
  'csv',
  'toml',
])

const FORMAT_LABELS: Record<string, string> = {
  bash: 'Shell',
  c: 'C',
  cpp: 'C++',
  csharp: 'C#',
  css: 'CSS',
  csv: 'CSV',
  diff: 'Diff',
  dockerfile: 'Dockerfile',
  go: 'Go',
  ini: 'INI',
  java: 'Java',
  javascript: 'JavaScript',
  json: 'JSON',
  kotlin: 'Kotlin',
  makefile: 'Makefile',
  markdown: 'Markdown',
  php: 'PHP',
  plaintext: 'files.plainText',
  python: 'Python',
  ruby: 'Ruby',
  rust: 'Rust',
  sql: 'SQL',
  swift: 'Swift',
  toml: 'TOML',
  typescript: 'TypeScript',
  xml: 'XML',
  yaml: 'YAML',
}

const EXTENSION_LANGUAGES: Record<string, string> = {
  md: 'markdown',
  markdown: 'markdown',
  mdx: 'markdown',
  csv: 'csv',
  tsv: 'csv',
  txt: 'plaintext',
  text: 'plaintext',
  log: 'plaintext',
  rs: 'rust',
  ts: 'typescript',
  tsx: 'typescript',
  mts: 'typescript',
  cts: 'typescript',
  js: 'javascript',
  jsx: 'javascript',
  mjs: 'javascript',
  cjs: 'javascript',
  py: 'python',
  pyw: 'python',
  go: 'go',
  java: 'java',
  kt: 'kotlin',
  kts: 'kotlin',
  swift: 'swift',
  c: 'c',
  h: 'c',
  cc: 'cpp',
  cpp: 'cpp',
  cxx: 'cpp',
  hpp: 'cpp',
  hh: 'cpp',
  cs: 'csharp',
  rb: 'ruby',
  php: 'php',
  sh: 'bash',
  bash: 'bash',
  zsh: 'bash',
  json: 'json',
  jsonc: 'json',
  json5: 'json',
  yaml: 'yaml',
  yml: 'yaml',
  toml: 'toml',
  ini: 'ini',
  conf: 'ini',
  xml: 'xml',
  html: 'xml',
  htm: 'xml',
  xhtml: 'xml',
  svg: 'xml',
  css: 'css',
  scss: 'css',
  less: 'css',
  sql: 'sql',
  diff: 'diff',
  patch: 'diff',
  dockerfile: 'dockerfile',
  makefile: 'makefile',
  mk: 'makefile',
}

const SPECIAL_FILE_LANGUAGES: Record<string, string> = {
  dockerfile: 'dockerfile',
  makefile: 'makefile',
  gnumakefile: 'makefile',
  'cmakelists.txt': 'plaintext',
  readme: 'markdown',
  license: 'plaintext',
  '.gitignore': 'plaintext',
  '.dockerignore': 'plaintext',
  '.editorconfig': 'ini',
  '.env': 'plaintext',
}

const MIME_LANGUAGES: Record<string, string> = {
  'text/markdown': 'markdown',
  'text/x-markdown': 'markdown',
  'text/csv': 'csv',
  'text/tab-separated-values': 'csv',
  'application/json': 'json',
  'text/json': 'json',
  'application/xml': 'xml',
  'text/xml': 'xml',
  'text/html': 'xml',
  'application/yaml': 'yaml',
  'application/x-yaml': 'yaml',
  'text/yaml': 'yaml',
  'text/x-yaml': 'yaml',
  'application/toml': 'toml',
  'application/x-toml': 'toml',
  'text/x-toml': 'toml',
  'application/javascript': 'javascript',
  'application/x-javascript': 'javascript',
  'text/javascript': 'javascript',
  'application/typescript': 'typescript',
  'application/x-typescript': 'typescript',
  'text/typescript': 'typescript',
  'text/css': 'css',
  'application/sql': 'sql',
  'application/x-sh': 'bash',
  'application/x-shellscript': 'bash',
  'text/x-shellscript': 'bash',
  'application/x-python-code': 'python',
  'text/x-python': 'python',
  'application/x-rust': 'rust',
  'text/x-rust': 'rust',
  'application/x-httpd-php': 'php',
}

const TEXT_MIME_TYPES = new Set([
  'application/json',
  'application/xml',
  'application/yaml',
  'application/x-yaml',
  'application/toml',
  'application/x-toml',
  'application/javascript',
  'application/x-javascript',
  'application/typescript',
  'application/x-typescript',
  'application/sql',
  'application/x-sh',
  'application/x-shellscript',
  'application/x-python-code',
  'application/x-rust',
  'application/x-httpd-php',
])

function baseNameOf(name?: string): string {
  const value = name?.trim() ?? ''
  return (value.split(/[\\/]/).pop() ?? '').toLowerCase()
}

function extensionOf(name?: string): string {
  const baseName = baseNameOf(name)
  const index = baseName.lastIndexOf('.')
  return index > 0 ? baseName.slice(index + 1) : ''
}

function normalizeMimeType(mimeType?: string): string {
  return mimeType?.split(';')[0]?.trim().toLowerCase() ?? ''
}

function canonicalLanguage(language?: string): string | undefined {
  const normalized = language?.trim().toLowerCase().replace(/^language-/, '')
  if (!normalized) return undefined
  const resolved = LANGUAGE_ALIASES[normalized] ?? normalized
  return DOCUMENT_LANGUAGES.has(resolved) ? resolved : undefined
}

export function normalizeCodeLanguage(language?: string): string {
  const canonical = canonicalLanguage(language)
  if (!canonical) return 'plaintext'
  if (canonical === 'toml') return 'ini'
  if (canonical === 'csv') return 'plaintext'
  return HIGHLIGHT_LANGUAGES.has(canonical) ? canonical : 'plaintext'
}

export function documentLanguageLabel(language?: string): string {
  const canonical = canonicalLanguage(language)
  if (!canonical) return language?.trim() || t('files.plainText')
  const label = FORMAT_LABELS[canonical] ?? canonical.toUpperCase()
  return isMessageKey(label) ? t(label) : label
}

export function inferDocumentFormat(input: {
  name?: string
  language?: string
  mimeType?: string
}): DocumentFormat {
  const baseName = baseNameOf(input.name)
  const extension = extensionOf(input.name)
  const mime = normalizeMimeType(input.mimeType)
  const explicit = canonicalLanguage(input.language)
  const inferred = EXTENSION_LANGUAGES[extension]
    ?? SPECIAL_FILE_LANGUAGES[baseName]
    ?? MIME_LANGUAGES[mime]
  const language = explicit && explicit !== 'plaintext'
    ? explicit
    : inferred ?? explicit ?? 'plaintext'
  const kind: DocumentPreviewKind = language === 'markdown'
    ? 'markdown'
    : language === 'csv'
      ? 'csv'
      : language === 'plaintext'
        ? 'text'
        : 'code'
  let label = FORMAT_LABELS[language] ?? language.toUpperCase()
  if (language === 'xml' && ['html', 'htm', 'xhtml'].includes(extension)) {
    label = 'HTML'
  }
  return { kind, language, label: isMessageKey(label) ? t(label) : label }
}

export function isTextPreviewable(name?: string, mimeType?: string): boolean {
  const baseName = baseNameOf(name)
  const extension = extensionOf(name)
  const mime = normalizeMimeType(mimeType)
  if (EXTENSION_LANGUAGES[extension] || SPECIAL_FILE_LANGUAGES[baseName]) return true
  if (mime.startsWith('text/')) return true
  return TEXT_MIME_TYPES.has(mime)
}
