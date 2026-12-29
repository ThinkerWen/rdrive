import { t } from '@/i18n'
import { Avatar, AvatarFallback, AvatarImage } from '@/components/ui/avatar'
import { cn } from '@/lib/utils'
import type { User } from '@/types'

interface UserAvatarProps {
  user: Pick<User, 'username' | 'avatar_updated_at'>
  size?: 'sm' | 'default' | 'lg'
  className?: string
}

export function userAvatarUrl(user: Pick<User, 'avatar_updated_at'>): string | undefined {
  if (!user.avatar_updated_at) return undefined
  return `/api/v1/auth/avatar?v=${encodeURIComponent(user.avatar_updated_at)}`
}

export function UserAvatar({ user, size = 'default', className }: UserAvatarProps) {
  return (
    <Avatar size={size} className={cn(className)}>
      <AvatarImage src={userAvatarUrl(user)} alt={t('common.avatar', [user.username])} />
      <AvatarFallback className="bg-accent text-xs font-semibold text-accent-foreground">
        {user.username.slice(0, 1).toUpperCase() || 'R'}
      </AvatarFallback>
    </Avatar>
  )
}
