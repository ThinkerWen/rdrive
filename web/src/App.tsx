import {
  CaretRight,
  Cloud,
  Devices,
  FilmStrip,
  Folders,
  GearSix,
  HardDrives,
  ImageSquare,
  Images,
  LockKey,
  Moon,
  MusicNotes,
  Notebook,
  ShareNetwork,
  SidebarSimple,
  SignOut,
  Sun,
  Trash,
  X,
} from '@phosphor-icons/react'
import type { Icon } from '@phosphor-icons/react'
import { useCallback, useEffect, useState } from 'react'
import { toast } from 'sonner'
import { api, ApiError } from '@/api'
import { IconAction } from '@/components/IconAction'
import { LanguageSwitch } from '@/components/LanguageSwitch'
import { UserAvatar } from '@/components/UserAvatar'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Progress } from '@/components/ui/progress'
import { Spinner } from '@/components/ui/spinner'
import { Toaster } from '@/components/ui/sonner'
import { TooltipProvider } from '@/components/ui/tooltip'
import { cn } from '@/lib/utils'
import { connectServerEvents } from '@/lib/server-events'
import { t, useLocale } from '@/i18n'
import type {
  ImagebedSettingsView,
  StorageBackend,
  StorageSettingsView,
  User,
} from '@/types'
import { formatBytes } from '@/utils'
import { AuthScreen } from '@/views/AuthScreen'
import { DevicesView } from '@/views/DevicesView'
import { FilesView } from '@/views/FilesView'
import { GalleryView } from '@/views/GalleryView'
import { ImagebedView } from '@/views/ImagebedView'
import { PublicShare } from '@/views/PublicShare'
import { SettingsView } from '@/views/SettingsView'
import { SharesView } from '@/views/SharesView'
import { SnippetsView } from '@/views/SnippetsView'
import { TrashView } from '@/views/TrashView'
import { VaultView } from '@/views/VaultView'

type ViewKey =
  | 'files'
  | 'gallery'
  | 'videos'
  | 'music'
  | 'snippets'
  | 'imagebed'
  | 'vault'
  | 'shares'
  | 'trash'
  | 'devices'
  | 'settings'

interface NavItem {
  key: ViewKey
  label: string
  icon: Icon
  group: '空间' | '管理与同步'
  nested?: boolean
}

const NAV_ITEMS: NavItem[] = [
  { key: 'files', label: '我的空间', icon: Folders, group: '空间' },
  { key: 'gallery', label: '相册', icon: Images, group: '空间', nested: true },
  { key: 'videos', label: '视频', icon: FilmStrip, group: '空间', nested: true },
  { key: 'music', label: '音乐', icon: MusicNotes, group: '空间', nested: true },
  { key: 'snippets', label: '文档', icon: Notebook, group: '空间', nested: true },
  { key: 'imagebed', label: '图床', icon: ImageSquare, group: '空间', nested: true },
  { key: 'vault', label: '私密空间', icon: LockKey, group: '空间', nested: true },
  { key: 'shares', label: '分享', icon: ShareNetwork, group: '管理与同步' },
  { key: 'trash', label: '回收站', icon: Trash, group: '管理与同步' },
  { key: 'devices', label: '设备与同步', icon: Devices, group: '管理与同步' },
  { key: 'settings', label: '设置', icon: GearSix, group: '管理与同步' },
]

const VIEW_TITLES: Record<ViewKey, string> = {
  files: '我的空间',
  gallery: '相册',
  videos: '视频',
  music: '音乐',
  snippets: '文档',
  imagebed: '图床',
  vault: '私密空间',
  shares: '分享',
  trash: '回收站',
  devices: '设备与同步',
  settings: '设置',
}

function workspaceRoute(path: string): { view: ViewKey; folderId: string | null } {
  const match = path.match(/^\/files\/([\w-]+)\/?$/)
  if (match) return { view: 'files', folderId: match[1] }
  const view = NAV_ITEMS.find((item) => path.replace(/\/$/, '') === `/${item.key}`)?.key
  return { view: view ?? 'files', folderId: null }
}

function notify(message: string, tone: 'success' | 'error' = 'success') {
  if (tone === 'error') toast.error(message)
  else toast.success(message)
}

export default function App() {
  useLocale()
  const shareMatch = window.location.pathname.match(/^\/s\/([^/]+)\/?$/)
  if (shareMatch) {
    return (
      <TooltipProvider delayDuration={300}>
        <PublicShare token={decodeURIComponent(shareMatch[1])} />
      </TooltipProvider>
    )
  }
  return <WorkbenchApp />
}

function WorkbenchApp() {
  const [user, setUser] = useState<User | null>(null)
  const [checking, setChecking] = useState(true)
  const [path, setPath] = useState(() => window.location.pathname)
  const { view: active, folderId } = workspaceRoute(path)
  const [sidebarOpen, setSidebarOpen] = useState(false)
  const [storageBackend, setStorageBackend] = useState<StorageBackend>('local')
  const [imagebedEnabled, setImagebedEnabled] = useState<boolean | null>(null)
  const [theme, setTheme] = useState<'light' | 'dark'>(
    document.documentElement.classList.contains('dark') ? 'dark' : 'light',
  )

  useEffect(() => {
    const syncLocation = () => setPath(window.location.pathname)
    window.addEventListener('popstate', syncLocation)
    return () => window.removeEventListener('popstate', syncLocation)
  }, [])

  const navigate = useCallback((next: string, replace = false) => {
    if (window.location.pathname !== next) {
      if (replace) window.history.replaceState(null, '', next)
      else window.history.pushState(null, '', next)
    }
    setPath(next)
  }, [])

  const navigateFolder = useCallback((id: string | null, replace = false) => {
    navigate(id ? `/files/${encodeURIComponent(id)}` : '/files', replace)
  }, [navigate])

  useEffect(() => {
    api.get<{ kind: string; user?: User }>('/auth/me')
      .then((result) => {
        if (result.kind === 'user' && result.user) setUser(result.user)
      })
      .catch((cause) => {
        if (!(cause instanceof ApiError) || cause.status !== 401) {
          console.error(cause)
        }
      })
      .finally(() => setChecking(false))
  }, [])

  useEffect(() => {
    if (!user) return
    api.get<StorageSettingsView>('/admin/settings/storage')
      .then((result) => setStorageBackend(result.backend))
      .catch((cause) => console.error(cause))
    api.get<ImagebedSettingsView>('/admin/settings/imagebed')
      .then((result) => setImagebedEnabled(result.enabled))
      .catch((cause) => console.error(cause))
  }, [user])

  useEffect(() => {
    if (!user) return
    return connectServerEvents()
  }, [user?.id])

  useEffect(() => {
    if (user && imagebedEnabled === false && active === 'imagebed') navigate('/files', true)
  }, [active, imagebedEnabled, navigate, user])

  function toggleTheme() {
    const next = theme === 'light' ? 'dark' : 'light'
    setTheme(next)
    document.documentElement.classList.toggle('dark', next === 'dark')
    localStorage.setItem('rdrive-theme', next)
  }

  async function logout() {
    try {
      await api.post('/auth/logout')
    } finally {
      setImagebedEnabled(null)
      setUser(null)
    }
  }

  if (checking) {
    return (
      <div className="flex h-dvh items-center justify-center bg-shell">
        <div className="flex flex-col items-center gap-3 text-sm text-muted-foreground">
          <span className="grid size-11 place-items-center rounded-2xl bg-primary text-primary-foreground shadow-sm">
            <Cloud weight="fill" size={24} />
          </span>
          <span className="flex items-center gap-2">
            <Spinner />
            正在打开 RDrive…
          </span>
        </div>
      </div>
    )
  }
  if (!user) return <AuthScreen onAuthenticated={setUser} />

  const used = user.used_bytes + user.reserved_bytes
  const percent = Math.min(100, Math.round((used / Math.max(1, user.quota_bytes)) * 100))
  const groups = Array.from(new Set(NAV_ITEMS.map((item) => item.group)))

  return (
    <TooltipProvider delayDuration={300}>
      <div className="flex h-dvh overflow-hidden bg-shell text-foreground">
        <aside
          className={cn(
            'fixed inset-y-0 left-0 z-40 flex w-[246px] flex-col bg-shell transition-transform duration-200 ease-out lg:static lg:translate-x-0',
            sidebarOpen ? 'translate-x-0' : '-translate-x-full',
          )}
        >
          <div className="flex h-[60px] shrink-0 items-center justify-between px-5">
            <div className="flex items-center gap-2.5">
              <span className="grid size-8 place-items-center rounded-[10px] bg-primary text-primary-foreground shadow-sm">
                <Cloud weight="fill" size={19} />
              </span>
              <span className="text-[18px] font-semibold tracking-[-0.02em]">RDrive</span>
              <Badge variant="secondary" className="h-4 px-1.5 text-[10px] text-muted-foreground">
                v0.2
              </Badge>
            </div>
            <IconAction label="关闭导航" className="lg:hidden" onClick={() => setSidebarOpen(false)}>
              <X />
            </IconAction>
          </div>

          <nav className="scrollbar-subtle flex-1 overflow-y-auto px-3 pb-3 pt-2">
            {groups.map((group) => (
              <div key={group} className="mb-5">
                <div className="mb-1.5 px-3 text-[11px] font-medium tracking-wide text-muted-foreground">
                  {t(group)}
                </div>
                <div className="flex flex-col gap-0.5">
                  {NAV_ITEMS.filter(
                    (item) =>
                      item.group === group && (item.key !== 'imagebed' || imagebedEnabled),
                  ).map((item) => {
                    const ItemIcon = item.icon
                    const selected = active === item.key
                    return (
                      <a
                        key={item.key}
                        href={`/${item.key}`}
                        aria-current={selected ? 'page' : undefined}
                        className={cn(
                          'flex h-10 items-center gap-3 rounded-full px-3.5 text-left text-sm transition-colors',
                          item.nested ? 'ml-3 w-[calc(100%-0.75rem)]' : 'w-full',
                          selected
                            ? 'bg-sidebar-accent font-medium text-sidebar-accent-foreground'
                            : 'text-sidebar-foreground/80 hover:bg-secondary hover:text-sidebar-foreground',
                        )}
                        onClick={(event) => {
                          if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
                          event.preventDefault()
                          navigate(`/${item.key}`)
                          setSidebarOpen(false)
                        }}
                      >
                        <ItemIcon weight={selected ? 'fill' : 'regular'} size={20} />
                        <span>{t(item.label)}</span>
                      </a>
                    )
                  })}
                </div>
              </div>
            ))}
          </nav>

          <div className="shrink-0 p-3 pt-1">
            <div className="rounded-xl border border-border bg-card p-3.5">
              <div className="mb-2 flex items-center justify-between text-xs">
                <span className="flex items-center gap-1.5 font-medium text-foreground/85">
                  <HardDrives weight="duotone" size={16} />
                  存储空间
                </span>
                <span className="text-muted-foreground">{percent}%</span>
              </div>
              <Progress value={percent} className="h-1.5" />
              <p className="mt-2 text-[11px] text-muted-foreground">
                {formatBytes(used)} / {formatBytes(user.quota_bytes)}
              </p>
              {user.reserved_bytes > 0 && (
                <p className="mt-0.5 text-[11px] text-muted-foreground">
                  其中 {formatBytes(user.reserved_bytes)} 为上传预留
                </p>
              )}
            </div>
          </div>
        </aside>

        {sidebarOpen && (
          <button
            type="button"
            className="fixed inset-0 z-30 bg-black/20 backdrop-blur-[2px] lg:hidden"
            aria-label="关闭导航遮罩"
            onClick={() => setSidebarOpen(false)}
          />
        )}

        <div className="flex min-w-0 flex-1 flex-col">
          <header className="flex h-[60px] shrink-0 items-center gap-2 px-3 md:px-4">
            <IconAction
              label="打开导航"
              size="icon"
              className="lg:hidden"
              onClick={() => setSidebarOpen(true)}
            >
              <SidebarSimple />
            </IconAction>
            <div className="hidden min-w-0 items-center gap-1.5 text-sm sm:flex">
              <span className="font-medium text-foreground/90">个人工作台</span>
              <CaretRight size={12} className="text-muted-foreground" />
              <span className="text-muted-foreground">{t(VIEW_TITLES[active])}</span>
            </div>
            <div className="flex-1" />
            <div className="hidden h-8 items-center gap-2 rounded-full border border-border bg-card px-3 text-xs text-muted-foreground md:flex">
              <span className="size-1.5 rounded-full bg-success" />
              {storageBackend === 's3' ? 'S3 对象存储' : '本地存储'}
            </div>
            <IconAction label={theme === 'light' ? '切换到深色模式' : '切换到浅色模式'} onClick={toggleTheme}>
              {theme === 'light' ? <Moon /> : <Sun />}
            </IconAction>
            <LanguageSwitch />
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button variant="ghost" className="h-9 gap-2 rounded-full px-1.5">
                  <UserAvatar user={user} size="sm" />
                  <span className="hidden max-w-28 truncate text-sm sm:inline">{user.username}</span>
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end" className="w-56">
                <DropdownMenuGroup>
                  <DropdownMenuLabel className="font-normal">
                    <div className="flex flex-col gap-0.5">
                      <span className="text-sm font-medium">{user.username}</span>
                      <span className="text-xs text-muted-foreground">所有者 · 个人工作台</span>
                    </div>
                  </DropdownMenuLabel>
                </DropdownMenuGroup>
                <DropdownMenuSeparator />
                <DropdownMenuGroup>
                  <DropdownMenuItem onSelect={() => navigate('/settings')}>
                    <GearSix data-icon="inline-start" />
                    设置
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => void logout()}>
                    <SignOut data-icon="inline-start" />
                    退出登录
                  </DropdownMenuItem>
                </DropdownMenuGroup>
              </DropdownMenuContent>
            </DropdownMenu>
          </header>

          <main className="flex min-h-0 flex-1 flex-col px-2 pb-2 md:px-3 md:pb-3">
            {active === 'files' && <FilesView folderId={folderId} onNavigateFolder={navigateFolder} notify={notify} />}
            {active === 'gallery' && <GalleryView notify={notify} kind="photo" />}
            {active === 'videos' && <GalleryView notify={notify} kind="video" />}
            {active === 'music' && <GalleryView notify={notify} kind="music" />}
            {active === 'snippets' && <SnippetsView notify={notify} />}
            {active === 'imagebed' && imagebedEnabled && <ImagebedView notify={notify} />}
            {active === 'vault' && <VaultView notify={notify} />}
            {active === 'shares' && <SharesView notify={notify} />}
            {active === 'trash' && <TrashView notify={notify} />}
            {active === 'devices' && <DevicesView notify={notify} />}
            {active === 'settings' && (
              <SettingsView
                user={user}
                onUserUpdated={setUser}
                notify={notify}
                onStorageChanged={(next) => setStorageBackend(next.backend)}
                onImagebedChanged={setImagebedEnabled}
              />
            )}
          </main>
        </div>

        <Toaster theme={theme} position="top-center" />
      </div>
    </TooltipProvider>
  )
}
