import { Check, Translate } from '@phosphor-icons/react'
import { useTranslation } from '@/i18n/react'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'

export function LanguageSwitch() {
  const { locale, setLocale, t } = useTranslation()
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size="icon"
          className="rounded-full"
          aria-label={t('语言')}
          title={t('语言')}
        >
          <Translate />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="min-w-36">
        <DropdownMenuItem onSelect={() => setLocale('zh-CN')}>
          <span className="flex-1">简体中文</span>
          {locale === 'zh-CN' && <Check weight="bold" />}
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => setLocale('en')}>
          <span className="flex-1">English</span>
          {locale === 'en' && <Check weight="bold" />}
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
