import { t } from '@/i18n'
import {
  ArrowSquareOut,
  Clock,
  Copy,
  Key,
  LinkSimple,
  LockSimple,
  ShareNetwork,
  ShieldCheck,
  Trash,
} from '@phosphor-icons/react'
import { useEffect, useState } from 'react'
import { api } from '@/api'
import { EmptyState } from '@/components/EmptyState'
import { IconAction } from '@/components/IconAction'
import { Modal } from '@/components/Modal'
import { Surface, ToolbarCard, ToolbarRow, ViewShell } from '@/components/Workspace'
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuGroup,
  ContextMenuItem,
  ContextMenuLabel,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from '@/components/ui/context-menu'
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field'
import { Input } from '@/components/ui/input'
import { Skeleton } from '@/components/ui/skeleton'
import { Spinner } from '@/components/ui/spinner'
import { useServerEvents } from '@/lib/server-events'
import { cn } from '@/lib/utils'
import type { AccessLink } from '@/types'
import { errorMessage, formatDate } from '@/utils'

interface SharesViewProps {
  notify: (message: string, tone?: 'success' | 'error') => void
}

export function SharesView({ notify }: SharesViewProps) {
  const [links, setLinks] = useState<AccessLink[]>([])
  const [loading, setLoading] = useState(true)
  const [reload, setReload] = useState(0)
  const [passwordTarget, setPasswordTarget] = useState<AccessLink | null>(null)
  const [passwordValue, setPasswordValue] = useState('')
  const [passwordBusy, setPasswordBusy] = useState(false)

  useServerEvents(['share'], () => {
    setReload((value) => value + 1)
  })

  useEffect(() => {
    let active = true
    api.get<{ items: AccessLink[] }>('/shares')
      .then((result) => active && setLinks(result.items))
      .catch((cause) => active && notify(errorMessage(cause), 'error'))
      .finally(() => active && setLoading(false))
    return () => {
      active = false
    }
  }, [reload])

  async function revoke(link: AccessLink) {
    try {
      await api.delete(`/shares/${link.id}`)
      setReload((value) => value + 1)
      notify(t('shares.shareLinkRevoked'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  function copyLink(link: AccessLink) {
    void navigator.clipboard.writeText(`${window.location.origin}/s/${link.token}`)
    notify(t('shares.linkCopied'))
  }

  function beginPasswordUpdate(link: AccessLink) {
    setPasswordTarget(link)
    setPasswordValue('')
  }

  function closePasswordDialog() {
    setPasswordTarget(null)
    setPasswordValue('')
  }

  async function updatePassword() {
    if (!passwordTarget) return
    setPasswordBusy(true)
    try {
      const password = passwordValue.trim().length > 0 ? passwordValue : null
      const updated = await api.put<AccessLink>(
        `/shares/${passwordTarget.id}/password`,
        { password },
      )
      setLinks((items) =>
        items.map((item) => (item.id === updated.id ? updated : item)),
      )
      notify(updated.locked ? t('shares.accessPasswordUpdated') : t('shares.passwordProtectionRemoved'))
      closePasswordDialog()
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setPasswordBusy(false)
    }
  }

  return (
    <ViewShell>
      <ToolbarRow>
        <ToolbarCard>
          <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-accent text-accent-foreground">
            <ShareNetwork weight="fill" size={18} />
          </span>
          <h1 className="shrink-0 text-sm font-semibold">{t('shares.shares')}</h1>
          <span className="truncate text-xs text-muted-foreground">{t('shares.unifiedAccessLink')}</span>
          <Badge variant="secondary" className="ml-auto h-5 shrink-0 text-[11px] text-muted-foreground">
            {links.length}
          </Badge>
        </ToolbarCard>
      </ToolbarRow>

      <Surface>
        <div className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto">
          <div className="p-3 pb-0 sm:p-4 sm:pb-0">
            <Alert className="border-primary/15 bg-accent/45">
              <ShieldCheck className="text-primary" />
              <AlertTitle>{t('shares.unifiedAccessControl')}</AlertTitle>
              <AlertDescription>
                {[' ', t('shares.createShareLinksFromAnyFileInMySpacePasswordsAreStoredWithArgon2'), ' ']}</AlertDescription>
            </Alert>
          </div>

          {loading ? (
            <div className="flex flex-col gap-2 p-3 sm:p-4">
              {[0, 1, 2].map((value) => (
                <div key={value} className="flex items-center gap-3 rounded-xl border border-border p-4">
                  <Skeleton className="size-10 rounded-xl" />
                  <div className="flex flex-1 flex-col gap-2">
                    <Skeleton className="h-3.5 w-44 max-w-[45%]" />
                    <Skeleton className="h-3 w-60 max-w-[65%]" />
                  </div>
                </div>
              ))}
            </div>
          ) : links.length === 0 ? (
            <EmptyState
              icon={LinkSimple}
              title={t('shares.noShareLinksYet')}
              description={t('shares.chooseAFileInMySpaceAndClickShareToCreateAControlledAccessLink')}
              className="min-h-64"
            />
          ) : (
            <div className="flex flex-col gap-2 p-3 sm:p-4">
              {links.map((link) => (
                <ContextMenu key={link.id}>
                  <ContextMenuTrigger asChild>
                    <article className="flex flex-col gap-3 rounded-xl border border-border bg-card p-3 transition-colors hover:bg-muted/35 sm:flex-row sm:items-center sm:p-4">
                      <span className="grid size-10 shrink-0 place-items-center rounded-xl bg-accent text-accent-foreground">
                        <LinkSimple weight="fill" size={20} />
                      </span>
                      <div className="min-w-0 flex-1">
                        <div className="flex min-w-0 items-center gap-2">
                          <strong className="truncate text-sm font-medium" title={link.target_name}>
                            {link.target_name}
                          </strong>
                          <Badge variant="outline" className="shrink-0">
                            {kindLabel(link)}
                          </Badge>
                          {link.locked && (
                            <Badge
                              variant="secondary"
                              className="shrink-0 gap-1 bg-warning/15 text-warning"
                            >
                              <LockSimple size={11} weight="fill" />
                              {[' ', t('shares.passwordProtected'), ' ']}</Badge>
                          )}
                          <Badge
                            variant="secondary"
                            className={cn(
                              'shrink-0',
                              link.status === 'active'
                                ? 'bg-success/15 text-success'
                                : 'text-muted-foreground',
                            )}
                          >
                            {statusLabel(link.status)}
                          </Badge>
                        </div>
                        <code className="mt-1 block truncate text-xs text-muted-foreground">
                          /s/{link.token}
                        </code>
                        <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-muted-foreground">
                          {link.expires_at && (
                            <span className="flex items-center gap-1">
                              <Clock size={12} />
                              {formatDate(link.expires_at)}
                            </span>
                          )}
                          <span className="flex items-center gap-1">
                            <Key size={12} />
                            {link.view_count} {[' ', t('shares.views'), ' ']}</span>
                          <span>{link.download_count} {[' ', t('shares.downloads')]}</span>
                        </div>
                      </div>
                      <div className="flex shrink-0 items-center gap-1 self-end sm:self-center">
                        <IconAction
                          label={link.locked ? t('shares.resetPassword') : t('shares.setPassword')}
                          onClick={() => beginPasswordUpdate(link)}
                          disabled={link.status !== 'active'}
                        >
                          <LockSimple />
                        </IconAction>
                        <IconAction label={t('shares.copyLink')} onClick={() => copyLink(link)}>
                          <Copy />
                        </IconAction>
                        <IconAction
                          label={t('shares.revokeShare')}
                          variant="ghost"
                          className="text-destructive hover:bg-destructive/10 hover:text-destructive"
                          onClick={() => void revoke(link)}
                          disabled={link.status !== 'active'}
                        >
                          <Trash />
                        </IconAction>
                      </div>
                    </article>
                  </ContextMenuTrigger>
                  <ContextMenuContent className="w-44">
                    <ContextMenuLabel className="max-w-56 truncate">{link.target_name}</ContextMenuLabel>
                    <ContextMenuSeparator />
                    <ContextMenuGroup>
                      <ContextMenuItem onSelect={() => copyLink(link)}>
                        <Copy data-icon="inline-start" />
                        {[' ', t('shares.copyLink'), ' ']}</ContextMenuItem>
                      <ContextMenuItem
                        disabled={link.status !== 'active'}
                        onSelect={() => window.open(`${window.location.origin}/s/${link.token}`, '_blank', 'noopener,noreferrer')}
                      >
                        <ArrowSquareOut data-icon="inline-start" />
                        {[' ', t('shares.openSharePage'), ' ']}</ContextMenuItem>
                      <ContextMenuItem
                        disabled={link.status !== 'active'}
                        onSelect={() => beginPasswordUpdate(link)}
                      >
                        <LockSimple data-icon="inline-start" />
                        {link.locked ? t('shares.resetPassword') : t('shares.setPassword')}
                      </ContextMenuItem>
                    </ContextMenuGroup>
                    <ContextMenuSeparator />
                    <ContextMenuItem
                      variant="destructive"
                      disabled={link.status !== 'active'}
                      onSelect={() => void revoke(link)}
                    >
                      <Trash data-icon="inline-start" />
                      {[' ', t('shares.revokeShare'), ' ']}</ContextMenuItem>
                  </ContextMenuContent>
                </ContextMenu>
              ))}
            </div>
          )}
        </div>
      </Surface>

      <Modal
        open={Boolean(passwordTarget)}
        title={passwordTarget?.locked ? t('shares.resetAccessPassword') : t('shares.setAccessPassword')}
        description={
          passwordTarget
            ? passwordTarget.locked
              ? t('shares.savingANewPasswordImmediatelyInvalidatesExistingUnlocks', [passwordTarget.target_name])
              : t('shares.visitorsMustEnterThePasswordToPreviewOrDownload', [passwordTarget.target_name])
            : undefined
        }
        onClose={closePasswordDialog}
        footer={
          <>
            <Button variant="ghost" onClick={closePasswordDialog} disabled={passwordBusy}>
              {[' ', t('shares.cancel'), ' ']}</Button>
            <Button onClick={() => void updatePassword()} disabled={passwordBusy}>
              {passwordBusy && <Spinner data-icon="inline-start" />}
              {passwordTarget?.locked && passwordValue.trim().length === 0
                ? t('shares.removePasswordProtection')
                : t('shares.savePassword')}
            </Button>
          </>
        }
      >
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor="share-reset-password">{t('shares.newPassword')}</FieldLabel>
            <Input
              id="share-reset-password"
              type="password"
              value={passwordValue}
              onChange={(event) => setPasswordValue(event.target.value)}
              placeholder={passwordTarget?.locked ? t('shares.leaveBlankToRemovePasswordProtection') : t('shares.enterAccessPassword')}
              autoFocus
            />
            <p className="text-[11px] text-muted-foreground">
              {passwordTarget?.locked
                ? t('shares.leaveBlankToRemovePasswordProtectionChangingItImmediately')
                : t('shares.afterSettingAPasswordVisitorsMustUnlockItBeforePreviewingOr')}
            </p>
          </Field>
        </FieldGroup>
      </Modal>
    </ViewShell>
  )
}

function statusLabel(status: string) {
  if (status === 'active') return t('shares.active')
  if (status === 'revoked') return t('shares.revoked')
  if (status === 'expired') return t('shares.expired')
  return status
}

function kindLabel(link: AccessLink) {
  if (link.kind === 'folder') return t('shares.kindFolder')
  if (link.kind === 'multi') return t('shares.kindMulti', [String(link.target_count)])
  if (link.kind === 'collection') return t('shares.kindCollection')
  if (link.kind === 'upload') return t('shares.kindUpload')
  return t('shares.kindFile')
}
