import { t, useLocale, setLocale } from './index'

export function useTranslation() {
  const locale = useLocale()
  return { locale, setLocale, t }
}
