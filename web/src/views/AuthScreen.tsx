import { ArrowRight, Cloud, ShieldCheck, WarningCircle } from '@phosphor-icons/react'
import { useState, type FormEvent } from 'react'
import { api } from '@/api'
import { LanguageSwitch } from '@/components/LanguageSwitch'
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from '@/components/ui/field'
import { Input } from '@/components/ui/input'
import { Spinner } from '@/components/ui/spinner'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import type { User } from '@/types'
import { errorMessage } from '@/utils'

interface AuthScreenProps {
  onAuthenticated: (user: User) => void
}

export function AuthScreen({ onAuthenticated }: AuthScreenProps) {
  const [mode, setMode] = useState<'login' | 'setup'>('login')
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  async function submit(event: FormEvent) {
    event.preventDefault()
    setError('')
    if (mode === 'setup' && password !== confirm) {
      setError('两次输入的密码不一致')
      return
    }
    setBusy(true)
    try {
      const result = await api.post<{ user: User }>(
        mode === 'setup' ? '/auth/initialize' : '/auth/login',
        { username, password },
      )
      onAuthenticated(result.user)
    } catch (cause) {
      setError(errorMessage(cause))
    } finally {
      setBusy(false)
    }
  }

  function changeMode(next: string) {
    setMode(next === 'setup' ? 'setup' : 'login')
    setError('')
    setConfirm('')
  }

  return (
    <main className="relative flex min-h-dvh flex-col items-center justify-center bg-shell px-4 py-8">
      <div className="absolute right-4 top-4">
        <LanguageSwitch />
      </div>
      <div className="mb-6 flex flex-col items-center gap-2">
        <div className="flex items-center gap-2.5">
          <span className="grid size-10 place-items-center rounded-xl bg-primary text-primary-foreground shadow-sm">
            <Cloud weight="fill" size={23} />
          </span>
          <span className="text-2xl font-semibold tracking-[-0.03em]">RDrive</span>
        </div>
        <p className="text-xs text-muted-foreground">个人云工作台</p>
      </div>

      <section className="w-full max-w-[400px] rounded-2xl border border-border bg-card p-6 shadow-sm sm:p-7">
        <Tabs value={mode} onValueChange={changeMode} className="mb-5">
          <TabsList className="grid h-9 w-full grid-cols-2 rounded-full bg-secondary p-1">
            <TabsTrigger value="login" className="rounded-full">
              登录
            </TabsTrigger>
            <TabsTrigger value="setup" className="rounded-full">
              初始化
            </TabsTrigger>
          </TabsList>
        </Tabs>

        <div className="mb-5 flex flex-col gap-1">
          <h1 className="text-xl font-semibold tracking-[-0.02em]">
            {mode === 'setup' ? '创建所有者账户' : '欢迎回来'}
          </h1>
          <p className="text-sm text-muted-foreground">
            {mode === 'setup'
              ? '首次部署时创建唯一的初始所有者，数据只属于你。'
              : '登录后继续管理你的文件、相册与文档。'}
          </p>
        </div>

        <form onSubmit={submit}>
          <FieldGroup className="gap-4">
            <Field>
              <FieldLabel htmlFor="username">用户名</FieldLabel>
              <Input
                id="username"
                className="h-10"
                value={username}
                onChange={(event) => setUsername(event.target.value)}
                autoComplete="username"
                placeholder="例如 wang"
                minLength={3}
                required
                autoFocus
              />
            </Field>
            <Field>
              <FieldLabel htmlFor="password">密码</FieldLabel>
              <Input
                id="password"
                className="h-10"
                type="password"
                value={password}
                onChange={(event) => setPassword(event.target.value)}
                autoComplete={mode === 'setup' ? 'new-password' : 'current-password'}
                placeholder={mode === 'setup' ? '至少 8 个字符' : '输入密码'}
                minLength={8}
                required
              />
              {mode === 'setup' && <FieldDescription>密码使用 Argon2id 哈希保存。</FieldDescription>}
            </Field>
            {mode === 'setup' && (
              <Field>
                <FieldLabel htmlFor="confirm">确认密码</FieldLabel>
                <Input
                  id="confirm"
                  className="h-10"
                  type="password"
                  value={confirm}
                  onChange={(event) => setConfirm(event.target.value)}
                  autoComplete="new-password"
                  placeholder="再次输入密码"
                  minLength={8}
                  required
                />
              </Field>
            )}

            {error && (
              <Alert variant="destructive">
                <WarningCircle />
                <AlertTitle>无法继续</AlertTitle>
                <AlertDescription>{error}</AlertDescription>
              </Alert>
            )}

            <Button type="submit" size="lg" className="h-10 w-full" disabled={busy}>
              {busy ? (
                <>
                  <Spinner data-icon="inline-start" />
                  请稍候…
                </>
              ) : (
                <>
                  {mode === 'setup' ? '创建并进入工作台' : '登录'}
                  <ArrowRight data-icon="inline-end" />
                </>
              )}
            </Button>
          </FieldGroup>
        </form>
      </section>

      <p className="mt-5 flex items-center gap-1.5 text-[11px] text-muted-foreground">
        <ShieldCheck size={14} />
        Cookie 会话 · 可撤销设备凭据 · Argon2id 密码保护
      </p>
    </main>
  )
}
