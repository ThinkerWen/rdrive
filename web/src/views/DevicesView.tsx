import { t } from '@/i18n'
import {
  ArrowsClockwise,
  CheckCircle,
  Copy,
  Desktop,
  DeviceMobile,
  Devices,
  Laptop,
  ShieldWarning,
  Wrench,
} from '@phosphor-icons/react'
import { useEffect, useState } from 'react'
import { api } from '@/api'
import { EmptyState } from '@/components/EmptyState'
import { Surface, ToolbarActions, ToolbarCard, ToolbarRow, ViewShell } from '@/components/Workspace'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuGroup,
  ContextMenuItem,
  ContextMenuLabel,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from '@/components/ui/context-menu'
import { Skeleton } from '@/components/ui/skeleton'
import { Spinner } from '@/components/ui/spinner'
import { cn } from '@/lib/utils'
import type { CleanupReport, Device } from '@/types'
import { errorMessage, formatDate, relativeTime } from '@/utils'

interface DevicesViewProps {
  notify: (message: string, tone?: 'success' | 'error') => void
}

export function DevicesView({ notify }: DevicesViewProps) {
  const [devices, setDevices] = useState<Device[]>([])
  const [loading, setLoading] = useState(true)
  const [pairing, setPairing] = useState<{ code: string; expires_at: string } | null>(null)
  const [reload, setReload] = useState(0)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    let active = true
    api.get<{ items: Device[] }>('/devices')
      .then((result) => active && setDevices(result.items))
      .catch((cause) => active && notify(errorMessage(cause), 'error'))
      .finally(() => active && setLoading(false))
    return () => {
      active = false
    }
  }, [reload])

  async function generateCode() {
    try {
      const result = await api.post<{ code: string; expires_at: string }>('/devices/pairing-codes')
      setPairing(result)
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function revoke(device: Device) {
    try {
      await api.delete(`/devices/${device.id}`)
      setReload((value) => value + 1)
      notify(t('devices.deviceCredentialRevoked'))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    }
  }

  async function cleanup() {
    setBusy(true)
    try {
      const report = await api.post<CleanupReport>('/admin/maintenance/cleanup')
      notify(t('devices.maintenanceCompleteCleanedUpUploadSessionsAndObjects', [report.expired_uploads, report.removed_blobs]))
    } catch (cause) {
      notify(errorMessage(cause), 'error')
    } finally {
      setBusy(false)
    }
  }

  const mobileCount = devices.filter((device) => {
    const platform = device.platform.toLowerCase()
    return platform.includes('android') || platform.includes('ios')
  }).length

  return (
    <ViewShell>
      <ToolbarRow>
        <ToolbarCard>
          <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-accent text-accent-foreground">
            <Devices weight="fill" size={18} />
          </span>
          <h1 className="shrink-0 text-sm font-semibold">{t('devices.devicesSync')}</h1>
          <span className="truncate text-xs text-muted-foreground">
            {[' ', t('devices.independentCredentialsIncrementalSyncProtocol'), ' ']}</span>
        </ToolbarCard>
        <ToolbarActions>
          <Button variant="ghost" size="sm" onClick={() => void cleanup()} disabled={busy}>
            {busy ? <Spinner data-icon="inline-start" /> : <Wrench data-icon="inline-start" />}
            <span className="hidden md:inline">{t('devices.runMaintenance')}</span>
          </Button>
          <Button size="sm" onClick={() => void generateCode()}>
            <DeviceMobile data-icon="inline-start" />
            <span className="hidden sm:inline">{t('devices.pairMobileDevice')}</span>
          </Button>
        </ToolbarActions>
      </ToolbarRow>

      <Surface>
        <div className="scrollbar-subtle min-h-0 flex-1 overflow-y-auto">
          <div className="flex flex-col gap-4 p-3 sm:p-4">
            {pairing && (
              <div className="flex flex-col gap-4 rounded-xl border border-primary/25 bg-accent/55 p-4 sm:flex-row sm:items-center">
                <span className="grid size-11 shrink-0 place-items-center rounded-xl bg-primary text-primary-foreground shadow-sm">
                  <DeviceMobile weight="fill" size={22} />
                </span>
                <div className="min-w-0 flex-1">
                  <span className="text-[11px] font-medium text-accent-foreground/85">
                    {[' ', t('devices.enterThePairingCodeInTheFlutterApp'), ' ']}</span>
                  <div className="mt-1 flex flex-wrap items-baseline gap-x-3 gap-y-1">
                    <code className="font-mono text-2xl font-semibold tracking-[0.14em] text-foreground">
                      {pairing.code}
                    </code>
                    <span className="text-[11px] text-muted-foreground">
                      {[' ', t('devices.expires'), ' ']}{formatDate(pairing.expires_at)} {[' ', t('devices.singleUseOnly'), ' ']}</span>
                  </div>
                </div>
                <Button variant="ghost" size="sm" onClick={() => setPairing(null)}>
                  {[' ', t('devices.close'), ' ']}</Button>
              </div>
            )}

            <div className="grid gap-3 sm:grid-cols-3">
              <Card size="sm" className="flex-row items-center gap-3 p-4">
                <span className="grid size-10 shrink-0 place-items-center rounded-xl bg-accent text-accent-foreground">
                  <DeviceMobile weight="fill" size={20} />
                </span>
                <div>
                  <div className="text-xl font-semibold leading-none tracking-tight">{mobileCount}</div>
                  <div className="mt-1.5 text-xs text-muted-foreground">{t('devices.mobileDevices')}</div>
                </div>
              </Card>
              <Card size="sm" className="flex-row items-center gap-3 p-4">
                <span className="grid size-10 shrink-0 place-items-center rounded-xl bg-success/15 text-success">
                  <Laptop weight="fill" size={20} />
                </span>
                <div>
                  <div className="text-xl font-semibold leading-none tracking-tight">{devices.length}</div>
                  <div className="mt-1.5 text-xs text-muted-foreground">{t('devices.allPairedDevices')}</div>
                </div>
              </Card>
              <Card size="sm" className="flex-row items-center gap-3 p-4">
                <span className="grid size-10 shrink-0 place-items-center rounded-xl bg-warning/15 text-warning">
                  <ArrowsClockwise weight="fill" size={20} />
                </span>
                <div>
                  <div className="text-xl font-semibold leading-none tracking-tight">Delta</div>
                  <div className="mt-1.5 text-xs text-muted-foreground">{t('devices.incrementalSyncProtocol')}</div>
                </div>
              </Card>
            </div>

            <section className="flex flex-col gap-3">
              <div className="flex items-center justify-between gap-3 px-1">
                <h2 className="text-sm font-medium">{t('devices.authorizedDevices')}</h2>
                <span className="truncate text-[11px] text-muted-foreground">
                  {[' ', t('devices.browserSessionsAndDeviceCredentialsAreIsolated'), ' ']}</span>
              </div>

              {loading ? (
                <div className="grid gap-3 lg:grid-cols-2">
                  {[0, 1].map((value) => (
                    <div key={value} className="flex items-center gap-3 rounded-xl border border-border p-4">
                      <Skeleton className="size-10 rounded-xl" />
                      <div className="flex flex-1 flex-col gap-2">
                        <Skeleton className="h-3.5 w-32" />
                        <Skeleton className="h-3 w-44" />
                      </div>
                    </div>
                  ))}
                </div>
              ) : devices.length === 0 ? (
                <div className="rounded-xl border border-dashed border-border">
                  <EmptyState
                    icon={DeviceMobile}
                    title={t('devices.waitingForTheFirstSyncDevice')}
                    description={t('devices.clickPairMobileDeviceToGenerateAOneTimeCodeThenAuthorizeItInThe')}
                    className="min-h-60"
                  />
                </div>
              ) : (
                <div className="grid gap-3 lg:grid-cols-2">
                  {devices.map((device) => {
                    const active = device.status === 'active'
                    return (
                      <ContextMenu key={device.id}>
                        <ContextMenuTrigger asChild>
                          <article className="flex items-start gap-3 rounded-xl border border-border bg-card p-4 transition-colors hover:bg-muted/35">
                            <span className="grid size-10 shrink-0 place-items-center rounded-xl bg-muted text-foreground/75">
                              {platformIcon(device.platform)}
                            </span>
                            <div className="min-w-0 flex-1">
                              <div className="flex flex-wrap items-center gap-2">
                                <strong className="truncate text-sm font-medium">{device.name}</strong>
                                <Badge
                                  variant="secondary"
                                  className={cn(
                                    active ? 'bg-success/15 text-success' : 'text-muted-foreground',
                                  )}
                                >
                                  {active ? (
                                    <CheckCircle weight="fill" />
                                  ) : (
                                    <ShieldWarning weight="fill" />
                                  )}
                                  {active ? t('devices.authorized') : t('devices.revoked')}
                                </Badge>
                              </div>
                              <p className="mt-1 text-xs text-muted-foreground">
                                {device.platform} · v{device.app_version}
                              </p>
                              <p className="mt-2 text-[11px] text-muted-foreground">
                                {[' ', t('devices.lastActive')]}{relativeTime(device.last_seen_at)} {[' ', t('devices.paired'), ' ']}{formatDate(device.created_at)}
                              </p>
                            </div>
                            {active && (
                              <Button
                                variant="ghost"
                                size="sm"
                                className="shrink-0 text-destructive hover:bg-destructive/10 hover:text-destructive"
                                onClick={() => void revoke(device)}
                              >
                                {[' ', t('devices.revoke'), ' ']}</Button>
                            )}
                          </article>
                        </ContextMenuTrigger>
                        <ContextMenuContent className="w-44">
                          <ContextMenuLabel className="max-w-56 truncate">{device.name}</ContextMenuLabel>
                          <ContextMenuSeparator />
                          <ContextMenuGroup>
                            <ContextMenuItem
                              onSelect={() => {
                                void navigator.clipboard.writeText(device.name)
                                notify(t('devices.deviceNameCopied'))
                              }}
                            >
                              <Copy data-icon="inline-start" />
                              {[' ', t('devices.copyDeviceName'), ' ']}</ContextMenuItem>
                          </ContextMenuGroup>
                          <ContextMenuSeparator />
                          <ContextMenuItem
                            variant="destructive"
                            disabled={!active}
                            onSelect={() => void revoke(device)}
                          >
                            <ShieldWarning data-icon="inline-start" />
                            {[' ', t('devices.revokeAuthorization'), ' ']}</ContextMenuItem>
                        </ContextMenuContent>
                      </ContextMenu>
                    )
                  })}
                </div>
              )}
            </section>
          </div>
        </div>
      </Surface>
    </ViewShell>
  )
}

function platformIcon(platform: string) {
  const value = platform.toLowerCase()
  if (value.includes('android') || value.includes('ios')) {
    return <DeviceMobile weight="fill" size={21} />
  }
  if (value.includes('macos') || value.includes('windows') || value.includes('linux')) {
    return <Laptop weight="fill" size={21} />
  }
  return <Desktop weight="fill" size={21} />
}
