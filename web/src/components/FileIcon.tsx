import {
  File,
  FileAudio,
  FileCode,
  FileImage,
  FileMd,
  FilePdf,
  FileText,
  FileVideo,
  FileZip,
  Folder,
  FolderOpen,
} from '@phosphor-icons/react'
import type { Node } from '@/types'
import { cn } from '@/lib/utils'

interface FileIconProps {
  name?: string
  mimeType?: string
  kind?: Node['kind']
  open?: boolean
  size?: number
  className?: string
}

export function FileTypeIcon({
  name = '',
  mimeType = '',
  kind = 'file',
  open = false,
  size = 24,
  className,
}: FileIconProps) {
  if (kind === 'folder') {
    const Icon = open ? FolderOpen : Folder
    return <Icon weight="fill" size={size} className={cn('text-file-folder', className)} />
  }

  const lower = name.toLowerCase()
  const mime = mimeType.toLowerCase()
  let Icon = File
  let color = 'text-file-default'

  if (mime.startsWith('image/') || /\.(png|jpe?g|gif|webp|heic|avif|svg)$/.test(lower)) {
    Icon = FileImage
    color = 'text-file-image'
  } else if (mime.startsWith('video/') || /\.(mp4|mov|mkv|webm|avi)$/.test(lower)) {
    Icon = FileVideo
    color = 'text-file-video'
  } else if (mime.startsWith('audio/') || /\.(mp3|flac|wav|m4a|ogg|aac)$/.test(lower)) {
    Icon = FileAudio
    color = 'text-file-audio'
  } else if (mime === 'application/pdf' || lower.endsWith('.pdf')) {
    Icon = FilePdf
    color = 'text-file-image'
  } else if (mime.includes('zip') || mime.includes('archive') || /\.(zip|rar|7z|tar|gz)$/.test(lower)) {
    Icon = FileZip
    color = 'text-file-archive'
  } else if (lower.endsWith('.md') || lower.endsWith('.mdx')) {
    Icon = FileMd
    color = 'text-file-doc'
  } else if (
    mime.includes('json') ||
    mime.includes('javascript') ||
    mime.includes('xml') ||
    /\.(ts|tsx|js|jsx|rs|py|go|c|cpp|h|toml|ya?ml|css|scss|html|sql|sh)$/.test(lower)
  ) {
    Icon = FileCode
    color = 'text-file-code'
  } else if (mime.startsWith('text/')) {
    Icon = FileText
    color = 'text-file-doc'
  }

  return <Icon weight="fill" size={size} className={cn(color, className)} />
}

export function NodeFileIcon({ node, size = 24, className }: { node: Node; size?: number; className?: string }) {
  return (
    <FileTypeIcon
      name={node.name}
      mimeType={node.mime_type}
      kind={node.kind}
      size={size}
      className={className}
    />
  )
}
