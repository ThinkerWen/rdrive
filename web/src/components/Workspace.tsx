import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'

export function ViewShell({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cn('flex min-h-0 flex-1 flex-col gap-2', className)}>{children}</div>
}

export function ToolbarRow({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cn('flex shrink-0 flex-wrap items-center gap-2', className)}>{children}</div>
}

export function ToolbarCard({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <div
      className={cn(
        'flex h-11 min-w-0 flex-1 items-center gap-1.5 rounded-xl border border-border bg-card px-2',
        className,
      )}
    >
      {children}
    </div>
  )
}

export function ToolbarActions({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <div
      className={cn(
        'flex h-11 shrink-0 items-center gap-1 rounded-xl border border-border bg-card p-1',
        className,
      )}
    >
      {children}
    </div>
  )
}

export function Surface({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <section
      className={cn(
        'flex min-h-0 flex-1 flex-col overflow-hidden rounded-xl border border-border bg-card',
        className,
      )}
    >
      {children}
    </section>
  )
}
