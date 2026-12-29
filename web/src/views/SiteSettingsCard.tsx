import { FloppyDisk, Globe } from '@phosphor-icons/react'
import { useState, type FormEvent } from 'react'
import { api } from '@/api'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card'
import { Field, FieldLabel } from '@/components/ui/field'
import { Input } from '@/components/ui/input'
import { Spinner } from '@/components/ui/spinner'
import { errorMessage } from '@/utils'
import { t } from '@/i18n'

const MiB = 1024 * 1024
const limits = [
  ['default_chunk_size', 'settings.defaultChunkSize'],
  ['max_part_size', 'settings.maximumChunkSize'],
  ['max_media_bytes', 'settings.mediaUploadLimit'],
] as const

type Limit = typeof limits[number][0]
type SiteValues = Record<Limit, number | null> & {
  title: string | null
  trash_retention_days: number | null
}
const inherited: SiteValues = {
  title: null,
  default_chunk_size: null,
  max_part_size: null,
  max_media_bytes: null,
  trash_retention_days: null,
}
export interface SiteSettings {
  defaults: SiteValues
  overrides: SiteValues
}

interface Props {
  settings: SiteSettings
  saving: boolean
  onSaving: (saving: boolean) => void
  onSaved: (result: SiteSettings) => void
  notify: (message: string, tone?: 'success' | 'error') => void
}

function toDraft(values: SiteValues) {
  const sizes = {} as Record<Limit, string>
  for (const [key] of limits) {
    sizes[key] = values[key] == null ? '' : String(values[key] / MiB)
  }
  return {
    title: values.title ?? '',
    ...sizes,
    trash_retention_days: values.trash_retention_days == null
      ? ''
      : String(values.trash_retention_days),
  }
}

export function SiteSettingsCard({ settings, saving, onSaving, onSaved, notify }: Props) {
  const [draft, setDraft] = useState(() => toDraft(settings.overrides))
  const defaults = toDraft(settings.defaults)
  const original = toDraft(settings.overrides)
  const dirty = draft.title !== original.title ||
    limits.some(([key]) => draft[key] !== original[key]) ||
    draft.trash_retention_days !== original.trash_retention_days

  async function save(event: FormEvent) {
    event.preventDefault()
    if (saving || !dirty) return
    const input: SiteValues = {
      ...inherited,
      title: draft.title.trim() || null,
    }
    for (const [key, label] of limits) {
      const bytes = Number(draft[key]) * MiB
      const minimum = key === 'max_media_bytes' ? 0 : 65536
      if (draft[key] && (!Number.isSafeInteger(bytes) || bytes < minimum)) {
        notify(t('settings.andMustConvertToAWholeNumberOfBytes', [
          t(label),
          minimum ? t('settings.mustBeAtLeast64Kib') : t('settings.cannotBeNegative'),
        ]), 'error')
        return
      }
      input[key] = draft[key] ? bytes : null
    }
    const trashDays = draft.trash_retention_days
      ? Number(draft.trash_retention_days)
      : null
    if (trashDays !== null && (!Number.isInteger(trashDays) || trashDays < 1 || trashDays > 365)) {
      notify(t('settings.trashRetentionRange'), 'error')
      return
    }
    input.trash_retention_days = trashDays
    onSaving(true)
    try {
      const result = await api.put<SiteSettings>('/admin/settings/site', input)
      document.title = result.overrides.title ?? result.defaults.title ?? 'RDrive'
      setDraft(toDraft(result.overrides))
      onSaved(result)
      notify(t('settings.siteSettingsSaved'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      onSaving(false)
    }
  }

  return (
    <Card>
      <form onSubmit={save} className="flex flex-col gap-5">
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            <Globe weight="duotone" />
            {[' ', t('settings.siteUploads'), ' ']}</CardTitle>
          <CardDescription>{t('settings.theMediaLimitAppliesToEachImageVideoOrAudioFileUse0ForUnlimited')}</CardDescription>
        </CardHeader>
        <CardContent className="grid gap-4 sm:grid-cols-2">
          <Field>
            <FieldLabel htmlFor="site-title">{t('settings.siteTitle')}</FieldLabel>
            <Input id="site-title" maxLength={80} placeholder={defaults.title}
              disabled={saving} value={draft.title}
              onChange={(event) => setDraft({ ...draft, title: event.target.value })} />
          </Field>
          {limits.map(([key, label]) => (
            <Field key={key}>
              <FieldLabel htmlFor={key}>{t(label)}</FieldLabel>
              <div className="relative">
                <Input id={key} type="number" min={key === 'max_media_bytes' ? 0 : 65536 / MiB} step="any" inputMode="decimal"
                  placeholder={defaults[key]} className="pr-14" disabled={saving} value={draft[key]}
                  onChange={(event) => setDraft({ ...draft, [key]: event.target.value })} />
                <span className="pointer-events-none absolute inset-y-0 right-3 flex items-center text-xs text-muted-foreground">MiB</span>
              </div>
            </Field>
          ))}
          <Field>
            <FieldLabel htmlFor="trash-retention-days">{t('settings.trashRetentionDays')}</FieldLabel>
            <div className="relative">
              <Input
                id="trash-retention-days"
                type="number"
                min={1}
                max={365}
                step={1}
                inputMode="numeric"
                placeholder={defaults.trash_retention_days}
                className="pr-14"
                disabled={saving}
                value={draft.trash_retention_days}
                onChange={(event) => setDraft({
                  ...draft,
                  trash_retention_days: event.target.value,
                })}
              />
              <span className="pointer-events-none absolute inset-y-0 right-3 flex items-center text-xs text-muted-foreground">
                {t('settings.days')}
              </span>
            </div>
          </Field>
        </CardContent>
        <CardFooter className="justify-end gap-2">
          <Button type="button" variant="outline" size="sm" disabled={saving}
            onClick={() => setDraft(toDraft(inherited))}>
            {[' ', t('settings.restoreDefaults'), ' ']}</Button>
          <Button type="submit" size="sm" disabled={saving || !dirty}>
            {saving ? <Spinner /> : <FloppyDisk data-icon="inline-start" />}
            {[' ', t('settings.saveSettings'), ' ']}</Button>
        </CardFooter>
      </form>
    </Card>
  )
}
