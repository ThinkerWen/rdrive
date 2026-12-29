import { CalendarBlank, CaretLeft, CaretRight, X } from '@phosphor-icons/react'
import { useEffect, useState } from 'react'
import { request } from '@/api'
import { Modal } from '@/components/Modal'
import { Button } from '@/components/ui/button'
import { t, useLocale } from '@/i18n'
import { errorMessage } from '@/utils'

export interface TimelinePeriod {
  period: string
  count: number
  from: string
  to: string
}

interface TimelineProps {
  kind: 'photo' | 'video'
  value: TimelinePeriod | null
  onChange: (period: TimelinePeriod | null) => void
  revision: number
}

function periodLabel(period: string, locale: string) {
  const [year, month, day] = period.split('-').map(Number)
  return new Date(year, month - 1, day || 1).toLocaleDateString(locale, {
    year: 'numeric', month: 'long', day: day ? 'numeric' : undefined,
  })
}

export function MediaTimeline({ kind, value, onChange, revision }: TimelineProps) {
  const locale = useLocale()
  const [open, setOpen] = useState(false)
  const [month, setMonth] = useState<TimelinePeriod | null>(null)
  const [items, setItems] = useState<TimelinePeriod[] | null>(null)
  const [error, setError] = useState('')

  useEffect(() => {
    if (!open) return
    const controller = new AbortController()
    const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'
    const query = new URLSearchParams({ kind, tz })
    if (month) query.set('month', month.period)
    setItems(null)
    setError('')
    request<{ items: TimelinePeriod[] }>(`/media/timeline?${query}`, { signal: controller.signal })
      .then((result) => {
        if (!controller.signal.aborted) setItems(result.items)
      })
      .catch((cause) => {
        if (!controller.signal.aborted) setError(errorMessage(cause))
      })
    return () => controller.abort()
  }, [kind, month, open, revision])

  function choose(period: TimelinePeriod | null) {
    onChange(period)
    setOpen(false)
  }

  return (
    <div className="flex shrink-0 items-center gap-0.5">
      <Button variant="ghost" size="sm" onClick={() => { setMonth(null); setOpen(true) }}>
        <CalendarBlank />
        {value ? periodLabel(value.period, locale) : t('common.timeline')}
      </Button>
      {value && (
        <Button variant="ghost" size="icon" aria-label={t('common.allDates')} onClick={() => choose(null)}>
          <X />
        </Button>
      )}
      <Modal open={open} title={t('common.timeline')} onClose={() => setOpen(false)}>
        <div className="flex items-center justify-between gap-2">
          {month ? (
            <Button variant="ghost" size="sm" onClick={() => setMonth(null)}>
              <CaretLeft />{periodLabel(month.period, locale)}
            </Button>
          ) : (
            <Button variant="ghost" size="sm" onClick={() => choose(null)}>{t('common.allDates')}</Button>
          )}
          {month && (
            <Button variant="outline" size="sm" onClick={() => choose(month)}>{t('common.viewMonth')}</Button>
          )}
        </div>
        <div key={month?.period ?? 'months'} className="max-h-[52dvh] overflow-y-auto py-1">
          {error ? <p role="alert" className="p-3 text-sm text-destructive">{error}</p> :
            !items ? <p className="p-3 text-sm text-muted-foreground">{t('common.loading')}</p> :
            !items.length ? <p className="p-3 text-sm text-muted-foreground">{t('common.noMedia')}</p> :
            items.map((bucket) => (
              <Button
                key={bucket.period}
                data-period={bucket.period}
                variant={value?.period === bucket.period ? 'secondary' : 'ghost'}
                className="w-full justify-between rounded-lg px-3"
                onClick={() => month ? choose(bucket) : setMonth(bucket)}
              >
                {periodLabel(bucket.period, locale)}
                <span className="ml-auto text-xs tabular-nums text-muted-foreground">
                  {bucket.count.toLocaleString(locale)}
                </span>
                {!month && <CaretRight />}
              </Button>
            ))}
        </div>
      </Modal>
    </div>
  )
}
