import type { ComponentProps, ReactNode } from 'react'
import { Button } from '@/components/ui/button'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'

interface IconActionProps extends Omit<ComponentProps<typeof Button>, 'children'> {
  label: string
  children: ReactNode
}

export function IconAction({
  label,
  children,
  variant = 'ghost',
  size = 'icon-sm',
  ...props
}: IconActionProps) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button aria-label={label} variant={variant} size={size} {...props}>
          {children}
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  )
}
