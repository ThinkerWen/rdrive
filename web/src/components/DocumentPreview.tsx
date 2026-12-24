import { Check, Copy, FileText } from '@phosphor-icons/react'
import hljs from 'highlight.js/lib/core'
import bash from 'highlight.js/lib/languages/bash'
import c from 'highlight.js/lib/languages/c'
import cpp from 'highlight.js/lib/languages/cpp'
import csharp from 'highlight.js/lib/languages/csharp'
import css from 'highlight.js/lib/languages/css'
import diff from 'highlight.js/lib/languages/diff'
import dockerfile from 'highlight.js/lib/languages/dockerfile'
import go from 'highlight.js/lib/languages/go'
import ini from 'highlight.js/lib/languages/ini'
import java from 'highlight.js/lib/languages/java'
import javascript from 'highlight.js/lib/languages/javascript'
import json from 'highlight.js/lib/languages/json'
import kotlin from 'highlight.js/lib/languages/kotlin'
import makefile from 'highlight.js/lib/languages/makefile'
import markdown from 'highlight.js/lib/languages/markdown'
import php from 'highlight.js/lib/languages/php'
import plaintext from 'highlight.js/lib/languages/plaintext'
import python from 'highlight.js/lib/languages/python'
import ruby from 'highlight.js/lib/languages/ruby'
import rust from 'highlight.js/lib/languages/rust'
import sql from 'highlight.js/lib/languages/sql'
import swift from 'highlight.js/lib/languages/swift'
import typescript from 'highlight.js/lib/languages/typescript'
import xml from 'highlight.js/lib/languages/xml'
import yaml from 'highlight.js/lib/languages/yaml'
import {
  Children,
  isValidElement,
  useMemo,
  useState,
  type ComponentPropsWithoutRef,
  type ReactElement,
  type ReactNode,
} from 'react'
import ReactMarkdown, { type Components } from 'react-markdown'
import remarkGfm from 'remark-gfm'
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from '@/components/ui/empty'
import { Button } from '@/components/ui/button'
import {
  documentLanguageLabel,
  inferDocumentFormat,
  normalizeCodeLanguage,
} from '@/lib/document-preview'
import { cn } from '@/lib/utils'

hljs.registerLanguage('bash', bash)
hljs.registerLanguage('c', c)
hljs.registerLanguage('cpp', cpp)
hljs.registerLanguage('csharp', csharp)
hljs.registerLanguage('css', css)
hljs.registerLanguage('diff', diff)
hljs.registerLanguage('dockerfile', dockerfile)
hljs.registerLanguage('go', go)
hljs.registerLanguage('ini', ini)
hljs.registerLanguage('java', java)
hljs.registerLanguage('javascript', javascript)
hljs.registerLanguage('json', json)
hljs.registerLanguage('kotlin', kotlin)
hljs.registerLanguage('makefile', makefile)
hljs.registerLanguage('markdown', markdown)
hljs.registerLanguage('php', php)
hljs.registerLanguage('plaintext', plaintext)
hljs.registerLanguage('python', python)
hljs.registerLanguage('ruby', ruby)
hljs.registerLanguage('rust', rust)
hljs.registerLanguage('sql', sql)
hljs.registerLanguage('swift', swift)
hljs.registerLanguage('typescript', typescript)
hljs.registerLanguage('xml', xml)
hljs.registerLanguage('yaml', yaml)

const MAX_HIGHLIGHT_CHARS = 200_000
const MAX_CSV_ROWS = 500
const MAX_CSV_COLUMNS = 80
const MAX_CSV_CELL_CHARS = 4_000

interface DocumentPreviewProps {
  content: string
  name?: string
  language?: string
  mimeType?: string
  emptyLabel?: string
  className?: string
}

interface ParsedCsv {
  rows: string[][]
  delimiter: string
  totalRows: number
  totalColumns: number
  truncatedRows: boolean
  truncatedColumns: boolean
  truncatedCells: boolean
}

function reactNodeText(node: ReactNode): string {
  if (typeof node === 'string' || typeof node === 'number') return String(node)
  if (Array.isArray(node)) return node.map(reactNodeText).join('')
  return ''
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')
}

function CodeBlock({ code, language }: { code: string; language?: string }) {
  const [copied, setCopied] = useState(false)
  const resolvedLanguage = normalizeCodeLanguage(language)
  const label = documentLanguageLabel(language ?? resolvedLanguage)
  const highlighted = useMemo(() => {
    if (code.length > MAX_HIGHLIGHT_CHARS) {
      return { html: escapeHtml(code), limited: true }
    }
    try {
      return {
        html: hljs.highlight(code, {
          language: resolvedLanguage,
          ignoreIllegals: true,
        }).value,
        limited: false,
      }
    } catch {
      return { html: escapeHtml(code), limited: false }
    }
  }, [code, resolvedLanguage])

  async function copy() {
    try {
      await navigator.clipboard.writeText(code)
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1600)
    } catch {
      // Clipboard access can be unavailable in embedded or insecure contexts.
    }
  }

  return (
    <div className="rdrive-code-block">
      <div className="rdrive-code-header">
        <span className="rdrive-code-language">{label}</span>
        <div className="flex items-center gap-2">
          {highlighted.limited && (
            <span className="text-[11px] text-muted-foreground">内容较长，已关闭着色</span>
          )}
          <Button
            type="button"
            size="xs"
            variant="ghost"
            onClick={() => void copy()}
            aria-label="复制代码"
          >
            {copied ? (
              <Check data-icon="inline-start" />
            ) : (
              <Copy data-icon="inline-start" />
            )}
            {copied ? '已复制' : '复制'}
          </Button>
        </div>
      </div>
      <pre className="scrollbar-subtle">
        <code
          className="hljs"
          dangerouslySetInnerHTML={{ __html: highlighted.html }}
        />
      </pre>
    </div>
  )
}

function MarkdownPre({ children }: ComponentPropsWithoutRef<'pre'>) {
  const child = Children.toArray(children).find(isValidElement) as
    | ReactElement<{ className?: string; children?: ReactNode }>
    | undefined
  if (!child) return <pre>{children}</pre>
  const className = typeof child.props.className === 'string' ? child.props.className : ''
  const language = /(?:^|\s)language-([^\s]+)/.exec(className)?.[1]
  const code = reactNodeText(child.props.children).replace(/\n$/, '')
  return <CodeBlock code={code} language={language} />
}

const MARKDOWN_COMPONENTS: Components = {
  pre: MarkdownPre,
  code({ className, children, ...props }) {
    return (
      <code className={className} {...props}>
        {children}
      </code>
    )
  },
  a({ node: _node, href, children, ...props }) {
    const opensInPage = !href || href.startsWith('#')
    return (
      <a
        {...props}
        href={href}
        target={opensInPage ? undefined : '_blank'}
        rel={opensInPage ? undefined : 'noreferrer noopener'}
      >
        {children}
      </a>
    )
  },
  img({ node: _node, alt, ...props }) {
    return (
      <img
        {...props}
        alt={alt ?? ''}
        loading="lazy"
        referrerPolicy="no-referrer"
      />
    )
  },
  table({ node: _node, children, ...props }) {
    return (
      <div className="rdrive-markdown-table scrollbar-subtle">
        <table {...props}>{children}</table>
      </div>
    )
  },
  input({ node: _node, ...props }) {
    return <input {...props} disabled />
  },
}

function detectDelimiter(input: string): string {
  const candidates = [',', '\t', ';', '|']
  const counts = new Map(candidates.map((candidate) => [candidate, 0]))
  let inQuotes = false
  const limit = Math.min(input.length, 16_384)
  for (let index = 0; index < limit; index += 1) {
    const character = input[index]
    if (character === '"') {
      if (inQuotes && input[index + 1] === '"') {
        index += 1
      } else {
        inQuotes = !inQuotes
      }
      continue
    }
    if (inQuotes) continue
    if (character === '\n' || character === '\r') break
    if (counts.has(character)) {
      counts.set(character, (counts.get(character) ?? 0) + 1)
    }
  }
  let delimiter = ','
  let highest = 0
  for (const candidate of candidates) {
    const count = counts.get(candidate) ?? 0
    if (count > highest) {
      highest = count
      delimiter = candidate
    }
  }
  return delimiter
}

function parseCsv(input: string): ParsedCsv {
  const normalized = input.replace(/^\uFEFF/, '')
  const delimiter = detectDelimiter(normalized)
  const rows: string[][] = []
  let row: string[] = []
  let field = ''
  let fieldTouched = false
  let cellOverflow = false
  let inQuotes = false
  let rowColumnCount = 0
  let totalRows = 0
  let totalColumns = 0
  let truncatedRows = false
  let truncatedColumns = false
  let truncatedCells = false

  function appendField() {
    rowColumnCount += 1
    if (rowColumnCount <= MAX_CSV_COLUMNS) {
      let value = field
      if (value.length > MAX_CSV_CELL_CHARS || cellOverflow) {
        value = `${value.slice(0, MAX_CSV_CELL_CHARS)}…`
        truncatedCells = true
      }
      row.push(value)
    } else {
      truncatedColumns = true
    }
    field = ''
    fieldTouched = false
    cellOverflow = false
  }

  function finishRow() {
    if (!fieldTouched && rowColumnCount === 0) return
    appendField()
    totalRows += 1
    totalColumns = Math.max(totalColumns, rowColumnCount)
    if (totalRows <= MAX_CSV_ROWS) {
      rows.push(row)
    } else {
      truncatedRows = true
    }
    row = []
    rowColumnCount = 0
  }

  for (let index = 0; index < normalized.length; index += 1) {
    const character = normalized[index]
    if (inQuotes) {
      if (character === '"') {
        if (normalized[index + 1] === '"') {
          field += '"'
          index += 1
        } else {
          inQuotes = false
        }
      } else {
        fieldTouched = true
        if (field.length < MAX_CSV_CELL_CHARS) field += character
        else cellOverflow = true
      }
      continue
    }
    if (character === '"' && field.length === 0) {
      inQuotes = true
      fieldTouched = true
    } else if (character === delimiter) {
      fieldTouched = true
      appendField()
    } else if (character === '\n' || character === '\r') {
      if (character === '\r' && normalized[index + 1] === '\n') index += 1
      finishRow()
    } else {
      fieldTouched = true
      if (field.length < MAX_CSV_CELL_CHARS) field += character
      else cellOverflow = true
    }
  }
  if (inQuotes || fieldTouched || rowColumnCount > 0) finishRow()

  return {
    rows,
    delimiter,
    totalRows,
    totalColumns,
    truncatedRows,
    truncatedColumns,
    truncatedCells,
  }
}

function delimiterLabel(delimiter: string): string {
  if (delimiter === '\t') return 'Tab'
  if (delimiter === ';') return '分号'
  if (delimiter === '|') return '竖线'
  return '逗号'
}

function CsvPreview({ content }: { content: string }) {
  const parsed = useMemo(() => parseCsv(content), [content])
  const [header, ...body] = parsed.rows
  if (!header?.length) {
    return (
      <Empty className="h-full min-h-48 border-0 p-8">
        <EmptyHeader>
          <EmptyMedia variant="icon">
            <FileText />
          </EmptyMedia>
          <EmptyTitle>CSV 没有可显示的数据</EmptyTitle>
          <EmptyDescription>添加表头和数据行后再预览。</EmptyDescription>
        </EmptyHeader>
      </Empty>
    )
  }
  const columnCount = Math.max(
    header.length,
    ...body.map((row) => row.length),
  )
  const columns = Array.from(
    { length: columnCount },
    (_, index) => header[index] ?? `列 ${index + 1}`,
  )
  const notices = [
    `${parsed.totalRows} 行`,
    `${parsed.totalColumns} 列`,
    `${delimiterLabel(parsed.delimiter)}分隔`,
    parsed.truncatedRows ? `仅显示前 ${MAX_CSV_ROWS} 行` : '',
    parsed.truncatedColumns ? `仅显示前 ${MAX_CSV_COLUMNS} 列` : '',
    parsed.truncatedCells ? '超长单元格已截断' : '',
  ].filter(Boolean)

  return (
    <div className="rdrive-csv">
      <div className="rdrive-preview-meta">
        {notices.map((notice) => (
          <span key={notice}>{notice}</span>
        ))}
      </div>
      <div className="rdrive-csv-scroll scrollbar-subtle">
        <table aria-label="CSV 表格预览">
          <thead>
            <tr>
              <th scope="col">#</th>
              {columns.map((cell, index) => (
                <th scope="col" key={index}>{cell || '—'}</th>
              ))}
            </tr>
          </thead>
          <tbody>
            {body.map((cells, rowIndex) => (
              <tr key={rowIndex}>
                <th scope="row">{rowIndex + 2}</th>
                {columns.map((_, columnIndex) => {
                  const value = cells[columnIndex] ?? ''
                  return (
                    <td key={columnIndex}>
                      {value || <span className="text-muted-foreground">—</span>}
                    </td>
                  )
                })}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  )
}

export function DocumentPreview({
  content,
  name,
  language,
  mimeType,
  emptyLabel = '文件内容为空',
  className,
}: DocumentPreviewProps) {
  const format = useMemo(
    () => inferDocumentFormat({ name, language, mimeType }),
    [language, mimeType, name],
  )

  if (!content.trim()) {
    return (
      <Empty className={cn('h-full min-h-48 border-0 p-8', className)}>
        <EmptyHeader>
          <EmptyMedia variant="icon">
            <FileText />
          </EmptyMedia>
          <EmptyTitle>暂无可预览内容</EmptyTitle>
          <EmptyDescription>{emptyLabel}</EmptyDescription>
        </EmptyHeader>
      </Empty>
    )
  }

  return (
    <div
      className={cn('rdrive-document-preview scrollbar-subtle', className)}
      data-kind={format.kind}
      data-language={format.language}
    >
      {format.kind === 'markdown' && (
        <article className="rdrive-markdown">
          <ReactMarkdown
            remarkPlugins={[remarkGfm]}
            skipHtml
            components={MARKDOWN_COMPONENTS}
          >
            {content}
          </ReactMarkdown>
        </article>
      )}
      {format.kind === 'csv' && <CsvPreview content={content} />}
      {(format.kind === 'code' || format.kind === 'text') && (
        <CodeBlock code={content} language={format.language} />
      )}
    </div>
  )
}
