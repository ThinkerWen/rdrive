import type { Icon } from '@phosphor-icons/react'
import type { ReactNode } from 'react'
import {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from '@/components/ui/empty'
import { cn } from '@/lib/utils'

interface EmptyStateProps {
  icon: Icon
  title: string
  description: string
  action?: ReactNode
  className?: string
}

export function EmptyState({ icon: EmptyIcon, title, description, action, className }: EmptyStateProps) {
  return (
    <Empty className={cn('min-h-72 flex-1 border-0 p-8', className)}>
      <EmptyHeader>
        <EmptyMedia
          variant="icon"
          className="mb-3 size-14 rounded-2xl bg-accent text-accent-foreground [&_svg:not([class*='size-'])]:size-7"
        >
          <EmptyIcon weight="duotone" />
        </EmptyMedia>
        <EmptyTitle className="text-base font-semibold">{title}</EmptyTitle>
        <EmptyDescription className="max-w-sm">{description}</EmptyDescription>
      </EmptyHeader>
      {action && <EmptyContent>{action}</EmptyContent>}
    </Empty>
  )
}
