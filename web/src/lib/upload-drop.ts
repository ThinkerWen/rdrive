import type { DragEvent } from 'react'

function hasFiles(event: DragEvent<HTMLElement>) {
  return Array.from(event.dataTransfer?.types ?? []).includes('Files')
}

export function uploadDropHandlers(
  onFiles: (files: FileList) => void,
  disabled = false,
) {
  return {
    onDragEnter(event: DragEvent<HTMLElement>) {
      if (disabled || !hasFiles(event)) return
      event.preventDefault()
      event.stopPropagation()
    },
    onDragOver(event: DragEvent<HTMLElement>) {
      if (disabled || !hasFiles(event)) return
      event.preventDefault()
      event.stopPropagation()
      event.dataTransfer.dropEffect = 'copy'
    },
    onDrop(event: DragEvent<HTMLElement>) {
      if (disabled) return
      const files = event.dataTransfer?.files
      if (!files?.length) return
      event.preventDefault()
      event.stopPropagation()
      onFiles(files)
    },
  }
}
