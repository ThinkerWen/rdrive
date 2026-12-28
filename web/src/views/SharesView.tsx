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
      notify('访问链接已撤销')
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  function copyLink(link: AccessLink) {
    void navigator.clipboard.writeText(`${window.location.origin}/s/${link.token}`)
    notify('链接已复制')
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
      notify(updated.locked ? '访问密码已更新' : '已取消密码保护')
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
          <h1 className="shrink-0 text-sm font-semibold">分享</h1>
          <span className="truncate text-xs text-muted-foreground">统一访问链接</span>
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
              <AlertTitle>统一的访问控制</AlertTitle>
              <AlertDescription>
                在“我的空间”中为任意文件创建分享；密码经 Argon2id 保存，解锁后签发短期授权，不会进入 URL。
              </AlertDescription>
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
              title="还没有分享链接"
              description="从“我的空间”文件列表选择一个文件并点击分享按钮，即可生成受控的访问链接。"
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
                          {link.locked && (
                            <Badge
                              variant="secondary"
                              className="shrink-0 gap-1 bg-warning/15 text-warning"
                            >
                              <LockSimple size={11} weight="fill" />
                              密码保护
                            </Badge>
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
                            {link.view_count} 次访问
                          </span>
                          <span>{link.download_count} 次下载</span>
                        </div>
                      </div>
                      <div className="flex shrink-0 items-center gap-1 self-end sm:self-center">
                        <IconAction
                          label={link.locked ? '重置密码' : '设置密码'}
                          onClick={() => beginPasswordUpdate(link)}
                          disabled={link.status !== 'active'}
                        >
                          <LockSimple />
                        </IconAction>
                        <IconAction label="复制链接" onClick={() => copyLink(link)}>
                          <Copy />
                        </IconAction>
                        <IconAction
                          label="撤销分享"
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
                        复制链接
                      </ContextMenuItem>
                      <ContextMenuItem
                        disabled={link.status !== 'active'}
                        onSelect={() => window.open(`${window.location.origin}/s/${link.token}`, '_blank', 'noopener,noreferrer')}
                      >
                        <ArrowSquareOut data-icon="inline-start" />
                        打开分享页
                      </ContextMenuItem>
                      <ContextMenuItem
                        disabled={link.status !== 'active'}
                        onSelect={() => beginPasswordUpdate(link)}
                      >
                        <LockSimple data-icon="inline-start" />
                        {link.locked ? '重置密码' : '设置密码'}
                      </ContextMenuItem>
                    </ContextMenuGroup>
                    <ContextMenuSeparator />
                    <ContextMenuItem
                      variant="destructive"
                      disabled={link.status !== 'active'}
                      onSelect={() => void revoke(link)}
                    >
                      <Trash data-icon="inline-start" />
                      撤销分享
                    </ContextMenuItem>
                  </ContextMenuContent>
                </ContextMenu>
              ))}
            </div>
          )}
        </div>
      </Surface>

      <Modal
        open={Boolean(passwordTarget)}
        title={passwordTarget?.locked ? '重置访问密码' : '设置访问密码'}
        description={
          passwordTarget
            ? passwordTarget.locked
              ? `${passwordTarget.target_name} · 新密码保存后，旧的解锁授权会立即失效。`
              : `${passwordTarget.target_name} · 设置后访问者需输入密码解锁才能预览或下载。`
            : undefined
        }
        onClose={closePasswordDialog}
        footer={
          <>
            <Button variant="ghost" onClick={closePasswordDialog} disabled={passwordBusy}>
              取消
            </Button>
            <Button onClick={() => void updatePassword()} disabled={passwordBusy}>
              {passwordBusy && <Spinner data-icon="inline-start" />}
              {passwordTarget?.locked && passwordValue.trim().length === 0
                ? '取消密码保护'
                : '保存密码'}
            </Button>
          </>
        }
      >
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor="share-reset-password">新密码</FieldLabel>
            <Input
              id="share-reset-password"
              type="password"
              value={passwordValue}
              onChange={(event) => setPasswordValue(event.target.value)}
              placeholder={passwordTarget?.locked ? '留空则取消密码保护' : '输入访问密码'}
              autoFocus
            />
            <p className="text-[11px] text-muted-foreground">
              {passwordTarget?.locked
                ? '留空保存将取消密码保护；修改后已解锁的访问授权会立即失效。'
                : '设置密码后，访问者需要输入密码解锁才能预览或下载。'}
            </p>
          </Field>
        </FieldGroup>
      </Modal>
    </ViewShell>
  )
}

function statusLabel(status: string) {
  if (status === 'active') return '有效'
  if (status === 'revoked') return '已撤销'
  if (status === 'expired') return '已过期'
  return status
}
