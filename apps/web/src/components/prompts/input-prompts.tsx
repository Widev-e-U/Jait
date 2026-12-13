import { subscribeGatewayEvents, subscribeGatewayRefresh } from '@/lib/gateway-events'
import { MessageLink } from '@/components/ui/message-link'
import { chatNotificationLink } from '@jait/shared'
import { useState, useEffect, useCallback, useRef, useId, type KeyboardEvent, type ReactNode } from 'react'
import { ArrowUpRight, Check, ChevronDown, ChevronLeft, CornerDownLeft, Eye, EyeOff, KeyRound, Loader2, MessageCircleQuestion } from 'lucide-react'
import { toast } from 'sonner'
import ReactMarkdown from 'react-markdown'
import remarkGfm from 'remark-gfm'
import { attentionKey } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Badge } from '@/components/ui/badge'
import { cn } from '@/lib/utils'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Textarea } from '@/components/ui/textarea'
import { getApiUrl } from '@/lib/gateway-url'
import { generateDeviceId } from '@/lib/device-id'
import { triggerSystemNotification } from '@/lib/system-notifications'
import {
  getBackgroundSecretRequest,
  getSecretRequestCommand,
  getSessionSecretRequest,
  type SecretInputRequest,
} from '@/lib/secret-input'
import { TooltipHint } from '@/components/ui/tooltip'
const API_URL = getApiUrl()

/** Restore pending requests on mount/reconnect without overwriting newer live events. */
function subscribePendingRequests<T>(
  path: string,
  headers: HeadersInit,
  events: readonly string[],
  applySnapshot: (requests: T[]) => void,
  onEvent: Parameters<typeof subscribeGatewayEvents>[1],
) {
  const controller = new AbortController()
  let revision = 0
  const unsubscribe = subscribeGatewayEvents(events, event => {
    revision++
    onEvent(event)
  })
  const stopRefresh = subscribeGatewayRefresh([], async () => {
    while (!controller.signal.aborted) {
      const current = revision
      const res = await fetch(`${API_URL}${path}`, {
        headers, credentials: 'include', signal: controller.signal,
      })
      if (!res.ok) return
      const { requests } = await res.json() as { requests: T[] }
      if (current !== revision) continue
      if (!controller.signal.aborted && Array.isArray(requests)) applySnapshot(requests)
      return
    }
  })
  return () => {
    controller.abort()
    stopRefresh()
    unsubscribe()
  }
}

/** Shared shell for decisions and private inputs beside the composer. */
export function InputPromptCard({ title, kind, children, testId, urgent = false, collapsible = false, centeredCollapse = false }: {
  title: string
  kind: 'question' | 'secret'
  children: ReactNode
  testId?: string
  urgent?: boolean
  centeredCollapse?: boolean
  collapsible?: boolean
}) {
  const [collapsed, setCollapsed] = useState(false)
  const bodyId = useId()
  const Icon = kind === 'secret' ? KeyRound : MessageCircleQuestion
  return (
    // Rendered inside the composer shell (which already draws the border, radius and
    // shadow), so the card itself must stay frameless — otherwise the two frames nest
    // into a visible double border.
    <Card data-testid={testId} className="min-w-0 overflow-hidden rounded-none border-0 bg-transparent shadow-none">
      {collapsible && !centeredCollapse ? (
        <button type="button" className={cn('flex w-full items-center gap-2 px-3 py-2 text-left hover:bg-muted/30', !collapsed && 'border-b border-border/60')}
          aria-expanded={!collapsed} aria-controls={bodyId} onClick={() => setCollapsed(value => !value)}>
          <Icon className="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden="true" />
          <TooltipHint content={title}><span className="min-w-0 flex-1 truncate text-xs font-medium leading-5">{title}</span></TooltipHint>
          {urgent && <Badge variant="warning" className="px-1.5 py-0 text-[10px]">Urgent</Badge>}
          <ChevronDown className={cn('h-4 w-4 shrink-0 text-muted-foreground', collapsed && '-rotate-90')} aria-hidden="true" />
        </button>
      ) : (
        <div className="flex items-center gap-2 border-b border-border/60 px-3 py-2">
          <Icon className="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden="true" />
          <h3 className="min-w-0 flex-1 text-xs font-medium leading-5">{title}</h3>
          {kind === 'secret' && <Badge variant="secondary" className="px-1.5 py-0 text-[10px]">Private</Badge>}
          {urgent && <Badge variant="warning" className="px-1.5 py-0 text-[10px]">Urgent</Badge>}
        </div>
      )}
      <div id={bodyId} hidden={collapsed}>{children}</div>
      {collapsible && centeredCollapse && <div className="flex justify-center border-t border-border/60">
        <button type="button" aria-label={title} aria-expanded={!collapsed} aria-controls={bodyId}
          className="flex min-h-9 items-center justify-center gap-2 rounded px-4 text-xs text-muted-foreground hover:bg-muted/30"
          onClick={() => setCollapsed(value => !value)}>
          {collapsed && <span>{title}</span>}
          <ChevronDown className={cn('h-4 w-4', !collapsed && 'rotate-180')} aria-hidden="true" />
          <span className="sr-only">{collapsed ? 'Expand' : 'Collapse'}</span>
        </button>
      </div>}
    </Card>
  )
}

function submitTextareaOnEnter(event: KeyboardEvent<HTMLTextAreaElement>) {
  if (event.key !== 'Enter' || event.shiftKey || event.nativeEvent.isComposing || event.keyCode === 229) return
  event.preventDefault()
  if (!event.repeat) event.currentTarget.form?.requestSubmit()
}

function PromptActions({ submitting, disabled, onCancel, children, submitLabel = 'Submit' }: {
  submitting: boolean
  disabled: boolean
  onCancel: () => Promise<void>
  children?: ReactNode
  submitLabel?: string
}) {
  return (
    <div className="flex items-center gap-2 border-t border-border/60 bg-muted/20 px-3 py-2">
      {children}
      <div className="ml-auto flex gap-1.5">
        <Button type="button" variant="ghost" size="sm" className="h-9 px-3 text-xs" onClick={() => void onCancel()} disabled={submitting}>Cancel</Button>
        <Button type="submit" size="sm" className="h-9 gap-1.5 px-3 text-xs" disabled={submitting || disabled}>
          {submitting
            ? <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
            : <CornerDownLeft className="h-3.5 w-3.5" aria-hidden="true" />}
          {submitLabel}
        </Button>
      </div>
    </div>
  )
}

export function useSecretInputPrompt({
  token,
  sessionId,
}: {
  token: string | null
  sessionId: string | null
}) {
  const [requests, setRequests] = useState<SecretInputRequest[]>([])
  const [value, setValue] = useState('')
  const [remember, setRemember] = useState(false)
  const [submitting, setSubmitting] = useState(false)
  const [showPassword, setShowPassword] = useState(false)
  const activeRequest = getSessionSecretRequest(requests, sessionId)
  const backgroundRequest = getBackgroundSecretRequest(requests, sessionId)

  const authHeaders = useCallback((contentType = false) => {
    const headers: Record<string, string> = {}
    if (token) headers.Authorization = `Bearer ${token}`
    if (contentType) headers['Content-Type'] = 'application/json'
    return headers
  }, [token])

  useEffect(() => {
    if (!token) return
    return subscribePendingRequests<SecretInputRequest>(
      '/api/secrets/requests', authHeaders(), ['secret.requested', 'secret.resolved'], setRequests, msg => {
        if (msg.type === 'secret.requested') {
          const request = msg.payload as SecretInputRequest | undefined
          if (!request?.id) return
          setRequests((prev) => [request, ...prev.filter((item) => item.id !== request.id)])
          if (request.sessionId !== sessionId) {
            void triggerSystemNotification({
              id: `secret-request:${request.id}`,
              link: chatNotificationLink(request.sessionId),
              title: 'Private input needed in another chat',
              body: getSecretRequestCommand(request),
              level: 'warning',
              includeToast: false,
            })
          }
        }
        if (msg.type === 'secret.resolved') {
          const resolved = msg.payload as { id?: string } | undefined
          if (resolved?.id) {
            setRequests((prev) => prev.filter((item) => item.id !== resolved.id))
          }
        }
      },
    )
  }, [authHeaders, sessionId, token])

  useEffect(() => {
    setValue('')
    setRemember(false)
    setShowPassword(false)
  }, [activeRequest?.id])

  const submitSecretRequest = useCallback(async (
    request: SecretInputRequest,
    secretValue: string,
    shouldRemember: boolean,
    useSaved = false,
  ) => {
    if (!secretValue && !useSaved) return
    setSubmitting(true)
    try {
      const res = await fetch(`${API_URL}/api/secrets/requests/${request.id}/submit`, {
        method: 'POST',
        headers: authHeaders(true),
        credentials: 'include',
        body: JSON.stringify(useSaved ? { useSaved: true } : {
          value: secretValue,
          remember: request.rememberable ? shouldRemember : false,
        }),
      })
      if (!res.ok) throw new Error('Failed to submit secret')
      setRequests((prev) => prev.filter((item) => item.id !== request.id))
    } catch (error) {
      toast.error(error instanceof Error ? error.message : 'Failed to submit secret')
    } finally {
      setSubmitting(false)
    }
  }, [authHeaders])

  const cancelSecretRequest = useCallback(async (request: SecretInputRequest) => {
    setSubmitting(true)
    try {
      await fetch(`${API_URL}/api/secrets/requests/${request.id}/cancel`, {
        method: 'POST',
        headers: authHeaders(),
        credentials: 'include',
      })
      setRequests((prev) => prev.filter((item) => item.id !== request.id))
    } finally {
      setSubmitting(false)
    }
  }, [authHeaders])

  const submitSecret = useCallback(async () => {
    if (!activeRequest) return
    await submitSecretRequest(activeRequest, value, remember)
  }, [activeRequest, remember, submitSecretRequest, value])

  const cancelSecret = useCallback(async () => {
    if (!activeRequest) return
    await cancelSecretRequest(activeRequest)
  }, [activeRequest, cancelSecretRequest])

  const form = activeRequest ? (
    <SecretInputForm
      request={activeRequest}
      value={value}
      onValueChange={setValue}
      submitting={submitting}
      showPassword={showPassword}
      onShowPasswordChange={setShowPassword}
      remember={remember}
      onRememberChange={setRemember}
      onSubmit={submitSecret}
      onUseSaved={() => submitSecretRequest(activeRequest, '', false, true)}
      onCancel={cancelSecret}
    />
  ) : null

  const inlinePrompt = activeRequest ? (
    <InputPromptCard title={activeRequest.title} kind="secret" testId="inline-secret-prompt">
      {form}
    </InputPromptCard>
  ) : null

  return {
    activeRequest,
    backgroundRequest,
    submitting,
    inlinePrompt,
    submitSecretRequest,
    cancelSecretRequest,
  }
}

export function BackgroundSecretPrompt({
  request,
  submitting,
  onSubmit,
  onCancel,
  onOpenChat,
}: {
  request: SecretInputRequest
  submitting: boolean
  onSubmit: (request: SecretInputRequest, value: string, remember: boolean, useSaved?: boolean) => Promise<void>
  onCancel: (request: SecretInputRequest) => Promise<void>
  onOpenChat: (sessionId: string) => void
}) {
  const [value, setValue] = useState('')
  const [remember, setRemember] = useState(false)
  const [showPassword, setShowPassword] = useState(false)

  useEffect(() => {
    setValue('')
    setRemember(false)
    setShowPassword(false)
  }, [request.id])

  return (
    <div
      role="alert"
      data-testid="background-secret-prompt"
      className="fixed bottom-3 right-3 z-[100] w-[min(26rem,calc(100vw-1.5rem))] overflow-hidden rounded-xl border border-border bg-card shadow-xl"
    >
      <div className="flex items-start gap-2.5 border-b border-border/60 p-3">
        <div className="mt-0.5 text-muted-foreground">
          <KeyRound className="h-4 w-4" />
        </div>
        <div className="min-w-0 flex-1">
          <p className="text-sm font-semibold text-foreground">{request.secretType === 'api-key' ? 'API key needed in another chat' : 'Password needed in another chat'}</p>
          <p className="text-xs text-muted-foreground">{request.title}</p>
        </div>
        <Button
          type="button"
          variant="outline"
          size="sm"
          className="h-8 shrink-0 gap-1.5 px-2.5 text-xs"
          onClick={() => onOpenChat(request.sessionId)}
        >
          Open chat
          <ArrowUpRight className="h-3.5 w-3.5" />
        </Button>
      </div>
      <SecretInputForm
        request={request}
        value={value}
        onValueChange={setValue}
        submitting={submitting}
        showPassword={showPassword}
        onShowPasswordChange={setShowPassword}
        remember={remember}
        onRememberChange={setRemember}
        onSubmit={async () => onSubmit(request, value, remember)}
        onUseSaved={() => onSubmit(request, '', false, true)}
        onCancel={async () => onCancel(request)}
        autoFocus={false}
      />
    </div>
  )
}

export function SecretInputForm({
  request, value, onValueChange, submitting, showPassword, onShowPasswordChange,
  remember, onRememberChange, onSubmit, onUseSaved, onCancel, autoFocus = true,
}: {
  request: SecretInputRequest
  value: string
  onValueChange: (value: string) => void
  submitting: boolean
  showPassword: boolean
  onShowPasswordChange: (value: boolean | ((prev: boolean) => boolean)) => void
  remember: boolean
  onRememberChange: (value: boolean) => void
  onSubmit: () => Promise<void>
  onUseSaved: () => Promise<void>
  onCancel: () => Promise<void>
  autoFocus?: boolean
}) {
  const isApiKey = request.secretType === 'api-key'
  const inputRef = useRef<HTMLInputElement>(null)
  useEffect(() => {
    // Avoid opening the mobile keyboard and moving the chat as a prompt arrives.
    if (autoFocus && window.matchMedia('(pointer: fine)').matches) inputRef.current?.focus({ preventScroll: true })
  }, [autoFocus, request.id])

  return (
    <form onSubmit={(event) => {
      event.preventDefault()
      if (value && !submitting) void onSubmit()
    }}>
      <div className={cn('space-y-2.5 overflow-y-auto overscroll-contain p-3',
        isApiKey ? 'max-h-[min(60dvh,24rem)]' : 'max-h-[min(32dvh,20rem)]')}>
        <p className="whitespace-pre-wrap break-all text-xs leading-5 text-muted-foreground">{request.prompt || 'Enter your password to continue.'}</p>
        {(request.command || (!isApiKey && request.requestedBy)) && <details className="rounded-md bg-muted/40 px-2.5 py-1.5 text-xs text-muted-foreground">
          <summary className="cursor-pointer">View command</summary>
          <code className="mt-1.5 block whitespace-pre-wrap break-all text-foreground">{getSecretRequestCommand(request)}</code>
        </details>}
        <div className="space-y-1.5">
          <Label className="sr-only" htmlFor={`secret-input-${request.id}`}>Secret</Label>
          <div className="relative">
            <Input ref={inputRef} id={`secret-input-${request.id}`} type={showPassword ? 'text' : 'password'}
              autoComplete={isApiKey ? 'off' : 'current-password'} enterKeyHint="send" placeholder={isApiKey ? 'API key' : 'Password'} value={value} disabled={submitting}
              onChange={(event) => onValueChange(event.target.value)} className="h-10 pr-10 text-base sm:text-sm" />
            <Button type="button" variant="ghost" size="icon" className="absolute inset-y-0 right-0 h-10 w-10 text-muted-foreground"
              aria-label={showPassword ? 'Hide password' : 'Show password'} aria-pressed={showPassword} disabled={submitting}
              onMouseDown={(event) => event.preventDefault()} onClick={() => onShowPasswordChange((prev) => !prev)}>
              {showPassword ? <EyeOff className="h-4 w-4" /> : <Eye className="h-4 w-4" />}
            </Button>
          </div>
          <p className="text-[11px] leading-4 text-muted-foreground">Private input · not sent to the model</p>
        </div>
        {request.rememberable && <label className="flex min-h-8 cursor-pointer items-center gap-2 text-xs text-muted-foreground">
          <input type="checkbox" className="h-4 w-4 shrink-0 accent-primary" checked={remember} disabled={submitting}
            onChange={(event) => onRememberChange(event.target.checked)} />
          <span>Remember for {request.rememberLabel || request.prompt || request.title}</span>
        </label>}
        {request.savedSecretId && (
          <Button type="button" variant="outline" size="sm" disabled={submitting}
            onClick={() => void onUseSaved()}>
            Use saved key from Memory
          </Button>
        )}
      </div>
      <PromptActions submitting={submitting} disabled={!value} onCancel={onCancel} />
    </form>
  )
}

interface UserQuestionOption {
  label: string
  description?: string
  recommended?: boolean
}

interface UserQuestionItem {
  id: string
  header: string
  question: string
  multiSelect?: boolean
  options?: UserQuestionOption[]
  allowFreeformInput?: boolean
}

interface UserQuestionRequest {
  id: string
  sessionId: string
  requestedBy: string | null
  title: string
  attention: 'normal' | 'urgent'
  questions: UserQuestionItem[]
  expiresAt: string | null
  status: 'pending' | 'submitted' | 'cancelled' | 'timeout'
  /** Team room this question belongs to; room-scoped questions render in the room, never the thread prompt. */
  roomId?: string
  roomMessageId?: string
}

interface UserQuestionAnswer {
  selected: string[]
  freeText: string | null
  skipped: boolean
}

export type { UserQuestionAnswer, UserQuestionRequest }

/** Blank answer state for every question in a request (reused by the room card). */
export function blankUserQuestionAnswers(questions: UserQuestionItem[]): Record<string, UserQuestionAnswer> {
  return Object.fromEntries(questions.map((question) => [
    question.id,
    { selected: [], freeText: null, skipped: false },
  ]))
}

/** True when a request must be answered in its team room instead of the thread prompt. */
export function isRoomScopedUserQuestion(request: { roomId?: string | null }): boolean {
  return Boolean(request.roomId)
}

function hasAndroidUserQuestionPresenter() {
  const capacitorOverlay = (window.Capacitor as {
    Plugins?: { AgentOverlay?: { present?: unknown } }
  } | undefined)?.Plugins?.AgentOverlay
  return Boolean(capacitorOverlay?.present)
}

export function shouldPresentNativeUserQuestion({
  hasAndroidPresenter,
}: {
  hasAndroidPresenter: boolean
}) {
  return hasAndroidPresenter
}

export function getActiveUserQuestion<T extends { sessionId: string; roomId?: string | null }>(
  requests: T[],
  sessionId: string | null,
): T | null {
  if (!sessionId) return null
  // Room-scoped questions are answered in the team room, not the thread prompt.
  return requests.find((request) => request.sessionId === sessionId && !request.roomId) ?? null
}

export function shouldNotifyForUserQuestion({
  requestSessionId,
  activeSessionId,
  appIsBackgrounded,
}: {
  requestSessionId: string
  activeSessionId: string | null
  appIsBackgrounded: boolean
}) {
  return requestSessionId !== activeSessionId || appIsBackgrounded
}

/** Submit answers for a question request (shared by chat overlay and team-room card). */
export async function submitUserQuestionAnswers(requestId: string, answers: Record<string, UserQuestionAnswer>, token: string | null): Promise<boolean> {
  const headers: Record<string, string> = {}
  if (token) headers.Authorization = `Bearer ${token}`
  headers['Content-Type'] = 'application/json'
  const res = await fetch(`${API_URL}/api/user-questions/requests/${encodeURIComponent(requestId)}/submit`, {
    method: 'POST', headers, credentials: 'include', body: JSON.stringify({ answers }),
  })
  return res.ok
}

/** Cancel a question request (shared by chat overlay and team-room card). */
export async function cancelUserQuestionRequest(requestId: string, token: string | null): Promise<boolean> {
  const headers: Record<string, string> = {}
  if (token) headers.Authorization = `Bearer ${token}`
  const res = await fetch(`${API_URL}/api/user-questions/requests/${encodeURIComponent(requestId)}/cancel`, {
    method: 'POST', headers, credentials: 'include',
  })
  return res.ok
}

export function useUserQuestionPrompt({
  token,
  sessionId,
}: {
  token: string | null
  sessionId: string | null
}) {
  const [requests, setRequests] = useState<UserQuestionRequest[]>([])
  const [answers, setAnswers] = useState<Record<string, UserQuestionAnswer>>({})
  const [submitting, setSubmitting] = useState(false)
  const nativeQuestionStatesRef = useRef(new Map<string, 'presenting' | 'resolved'>())
  const activeRequest = getActiveUserQuestion(requests, sessionId)
  // Browser handoffs stay inline so a native question modal cannot cover the browser.
  const nativeRequest = requests.find(request => request.requestedBy !== 'browser.handoff' && !request.roomId) ?? null

  const authHeaders = useCallback((contentType = false) => {
    const headers: Record<string, string> = {}
    if (token) headers.Authorization = `Bearer ${token}`
    if (contentType) headers['Content-Type'] = 'application/json'
    return headers
  }, [token])

  useEffect(() => {
    if (!token) return
    const overlay = (window.Capacitor as { Plugins?: { AgentOverlay?: {
      getPushToken?: () => Promise<{ token: string }>
      configurePush?: (options: { gatewayUrl: string; authToken: string; deviceId: string }) => Promise<unknown>
    } } } | undefined)?.Plugins?.AgentOverlay
    if (!overlay) return
    const deviceId = generateDeviceId()
    // Watch sync and answers need these credentials even without Firebase.
    void Promise.resolve(overlay.configurePush?.({ gatewayUrl: API_URL, authToken: token, deviceId }))
      .then(() => overlay.getPushToken?.())
      .then(async (result) => {
      const pushToken = result?.token
      if (!pushToken) return
      await fetch(`${API_URL}/api/mobile/devices/register`, {
        method: 'POST',
        headers: authHeaders(true),
        credentials: 'include',
        body: JSON.stringify({
          id: deviceId,
          name: 'Jait Android',
          platform: 'mobile',
          capabilities: ['notifications', 'agent-question-overlay'],
          pushToken,
        }),
      })
    }).catch(() => { /* Push remains optional when Firebase is not configured. */ })
  }, [authHeaders, token])

  useEffect(() => {
    if (activeRequest?.requestedBy !== 'browser.handoff') return
    const sessionId = activeRequest.sessionId
    window.dispatchEvent(new CustomEvent('jait-browser-handoff', { detail: { sessionId, pending: true } }))
    return () => {
      window.dispatchEvent(new CustomEvent('jait-browser-handoff', { detail: { sessionId, pending: false } }))
    }
  }, [activeRequest])

  const submitRequestAnswers = useCallback(async (
    request: UserQuestionRequest,
    requestAnswers: Record<string, UserQuestionAnswer>,
  ) => {
    try {
      const res = await fetch(`${API_URL}/api/user-questions/requests/${request.id}/submit`, {
        method: 'POST',
        headers: authHeaders(true),
        credentials: 'include',
        body: JSON.stringify({ answers: requestAnswers }),
      })
      if (!res.ok) throw new Error('Failed to submit answers')
      setRequests((prev) => prev.filter((item) => item.id !== request.id))
    } catch (error) {
      toast.error(error instanceof Error ? error.message : 'Failed to submit answers')
    } finally {
      setSubmitting(false)
    }
  }, [authHeaders])

  const presentNativeQuestion = useCallback(async (request: UserQuestionRequest) => {
    if (nativeQuestionStatesRef.current.has(request.id)) return
    nativeQuestionStatesRef.current.set(request.id, 'presenting')
    const nativeRequest = {
      id: request.id,
      title: request.title,
      attention: request.attention,
      questions: request.questions,
    }

    try {
      const agentOverlay = (window.Capacitor as {
        Plugins?: {
          AgentOverlay?: {
            present: (options: { request: typeof nativeRequest }) => Promise<{ answers?: Record<string, UserQuestionAnswer>; dismissed?: boolean } | null>
          }
        }
      } | undefined)?.Plugins?.AgentOverlay
      const result = agentOverlay ? await agentOverlay.present({ request: nativeRequest }) : null

      if (result?.answers) {
        await submitRequestAnswers(request, result.answers)
        nativeQuestionStatesRef.current.delete(request.id)
        return
      }
      if (result?.dismissed || nativeQuestionStatesRef.current.get(request.id) === 'resolved') {
        nativeQuestionStatesRef.current.delete(request.id)
        return
      }
    } catch {
      if (nativeQuestionStatesRef.current.get(request.id) === 'resolved') {
        nativeQuestionStatesRef.current.delete(request.id)
        return
      }
      await triggerSystemNotification({
        id: attentionKey('question', request.id),
        synchronized: true,
        link: chatNotificationLink(request.sessionId),
        title: request.title,
        body: request.questions[0]?.question ?? 'Jait needs your input.',
        level: 'warning',
        includeToast: false,
      })
      nativeQuestionStatesRef.current.delete(request.id)
      return
    }

    if (nativeQuestionStatesRef.current.get(request.id) === 'resolved') {
      nativeQuestionStatesRef.current.delete(request.id)
      return
    }
    await triggerSystemNotification({
      id: attentionKey('question', request.id),
      synchronized: true,
      link: chatNotificationLink(request.sessionId),
      title: request.title,
      body: request.questions[0]?.question ?? 'Jait needs your input.',
      level: 'warning',
      includeToast: false,
    })
    nativeQuestionStatesRef.current.delete(request.id)
  }, [submitRequestAnswers])

  const dismissNativeQuestion = useCallback((requestId: string) => {
    if (nativeQuestionStatesRef.current.get(requestId) === 'presenting') {
      nativeQuestionStatesRef.current.set(requestId, 'resolved')
    }
    const agentOverlay = (window.Capacitor as {
      Plugins?: { AgentOverlay?: { dismiss: (options: { requestId: string }) => Promise<unknown> } }
    } | undefined)?.Plugins?.AgentOverlay
    if (agentOverlay) void agentOverlay.dismiss({ requestId })
  }, [])

  useEffect(() => {
    if (!token) return
    return subscribePendingRequests<UserQuestionRequest>(
      '/api/user-questions/requests', authHeaders(), ['user-question.requested', 'user-question.resolved'],
      pending => {
        for (const [id, status] of nativeQuestionStatesRef.current) {
          if (status === 'presenting' && !pending.some(request => request.id === id)) dismissNativeQuestion(id)
        }
        setRequests(pending)
      },
      msg => {
        if (msg.type === 'user-question.requested') {
          const request = msg.payload as UserQuestionRequest | undefined
          if (!request?.id) return
          setRequests((prev) => [request, ...prev.filter((item) => item.id !== request.id)])
          const appIsBackgrounded = document.visibilityState !== 'visible' || !document.hasFocus()
          if (shouldNotifyForUserQuestion({
            requestSessionId: request.sessionId,
            activeSessionId: sessionId,
            appIsBackgrounded,
          }) && !hasAndroidUserQuestionPresenter()) {
            void triggerSystemNotification({
              id: attentionKey('question', request.id),
              synchronized: true,
              link: chatNotificationLink(request.sessionId),
              title: request.title,
              body: request.questions[0]?.question ?? 'Jait needs your input.',
              level: 'info',
              includeToast: false,
            })
          }
        }
        if (msg.type === 'user-question.resolved') {
          const resolved = msg.payload as { id?: string } | undefined
          if (resolved?.id) {
            dismissNativeQuestion(resolved.id)
            setRequests((prev) => prev.filter((item) => item.id !== resolved.id))
          }
        }
      },
    )
  }, [authHeaders, dismissNativeQuestion, sessionId, token])

  useEffect(() => {
    if (!nativeRequest) return
    if (shouldPresentNativeUserQuestion({
      hasAndroidPresenter: hasAndroidUserQuestionPresenter(),
    })) {
      void presentNativeQuestion(nativeRequest)
    }
  }, [nativeRequest, presentNativeQuestion])

  useEffect(() => {
    if (!activeRequest) {
      setAnswers({})
      return
    }
    setAnswers(blankUserQuestionAnswers(activeRequest.questions))
  }, [activeRequest])

  const submitAnswers = useCallback(async () => {
    if (!activeRequest) return
    await submitRequestAnswers(activeRequest, answers)
  }, [activeRequest, answers, submitRequestAnswers])

  const cancelRequest = useCallback(async () => {
    if (!activeRequest) return
    setSubmitting(true)
    try {
      await fetch(`${API_URL}/api/user-questions/requests/${activeRequest.id}/cancel`, {
        method: 'POST',
        headers: authHeaders(),
        credentials: 'include',
      })
      setRequests((prev) => prev.filter((item) => item.id !== activeRequest.id))
      setAnswers({})
    } finally {
      setSubmitting(false)
    }
  }, [activeRequest, authHeaders])

  const setAnswer = useCallback((questionId: string, update: Partial<UserQuestionAnswer>) => {
    setAnswers((prev) => ({
      ...prev,
      [questionId]: { ...(prev[questionId] ?? { selected: [], freeText: null, skipped: false }), ...update },
    }))
  }, [])

  const inlinePrompt = activeRequest ? (
    <InputPromptCard key={activeRequest.id} collapsible centeredCollapse={activeRequest.requestedBy === 'browser.handoff'} title={activeRequest.title} kind="question" urgent={activeRequest.attention === 'urgent'} testId="inline-user-question-prompt">
      {activeRequest.requestedBy === 'browser.handoff'
        ? <BrowserHandoffPrompt message={activeRequest.questions[0]?.question ?? ''} submitting={submitting}
            onRespond={(choice, reason) => submitRequestAnswers(activeRequest, { browser: { selected: [choice], freeText: reason ?? null, skipped: false } })} />
        : <UserQuestionForm key={activeRequest.id}
            request={activeRequest} answers={answers} submitting={submitting}
            onAnswerChange={setAnswer} onSubmit={submitAnswers} onCancel={cancelRequest} />}
    </InputPromptCard>
  ) : null

  return { activeRequest, inlinePrompt }
}

export function BrowserHandoffPrompt({ message, submitting, onRespond }: {
  message: string
  submitting: boolean
  onRespond: (choice: string, reason?: string) => Promise<void>
}) {
  const [reasonOpen, setReasonOpen] = useState(false)
  const [reason, setReason] = useState('')
  return <div data-testid="browser-handoff-prompt" className="space-y-2 px-3 py-2">
    <p className="whitespace-pre-wrap text-sm">{message}</p>
    <p className="text-xs text-muted-foreground">You have browser control. Enter passwords directly in the browser. Done returns control to the agent.</p>
    <div className="flex flex-wrap gap-2">
      <Button type="button" size="sm" disabled={submitting} onClick={() => void onRespond('Done')}>Done</Button>
      <Button type="button" size="sm" variant="outline" disabled={submitting} onClick={() => void onRespond("I'm not able to do it")}>I'm not able to do it</Button>
      <Button type="button" size="sm" variant="ghost" disabled={submitting} aria-expanded={reasonOpen}
        onClick={() => setReasonOpen(value => !value)}>Another reason</Button>
    </div>
    {reasonOpen && <form className="space-y-2" onSubmit={event => { event.preventDefault(); if (!submitting && reason.trim()) void onRespond("Another reason", reason.trim()) }}>
      <Textarea enterKeyHint="send" onKeyDown={submitTextareaOnEnter} aria-label="Why the browser step did not work" placeholder="Describe what did not work. Do not include passwords." maxLength={2000}
        value={reason} onChange={event => setReason(event.target.value)} disabled={submitting} />
      <Button type="submit" size="sm" disabled={submitting || !reason.trim()}><CornerDownLeft aria-hidden="true" />Send reason</Button>
    </form>}
  </div>
}

function QuestionText({ children }: { children: string }) {
  return <ReactMarkdown remarkPlugins={[remarkGfm]} components={{
    p: ({ children }) => <span className="block whitespace-pre-wrap">{children}</span>,
    a: ({ node: _node, ...props }) => <MessageLink {...props} />,
  }}>{children}</ReactMarkdown>
}

export function UserQuestionForm({
  request,
  answers,
  submitting,
  onAnswerChange,
  onSubmit,
  onCancel,
}: {
  request: UserQuestionRequest
  answers: Record<string, UserQuestionAnswer>
  submitting: boolean
  onAnswerChange: (questionId: string, update: Partial<UserQuestionAnswer>) => void
  onSubmit: () => Promise<void>
  onCancel: () => Promise<void>
}) {
  const [activeIndex, setActiveIndex] = useState(0)
  const [freeformOpen, setFreeformOpen] = useState<Record<string, boolean>>({})
  const question = request.questions[Math.min(activeIndex, request.questions.length - 1)]
  const answer = question ? answers[question.id] ?? { selected: [], freeText: null, skipped: false } : null
  const isAnswered = (id: string) => Boolean(answers[id]?.freeText?.trim()) || (answers[id]?.selected.length ?? 0) > 0
  const canSubmit = request.questions.length > 0 && request.questions.every(item => isAnswered(item.id))
  const lastQuestion = activeIndex >= request.questions.length - 1

  return (
    <form onSubmit={(event) => {
      event.preventDefault()
      if (submitting) return
      if (!lastQuestion) {
        if (question && isAnswered(question.id)) setActiveIndex(activeIndex + 1)
      } else if (canSubmit) void onSubmit()
    }}>
      {request.questions.length > 1 && <div className="flex gap-1 overflow-x-auto border-b border-border/60 px-3 py-2" aria-label="Questions">
        {request.questions.map((item, index) => <Button key={item.id} type="button" size="sm" variant={index === activeIndex ? 'secondary' : 'ghost'}
          className="h-8 shrink-0 gap-1.5 px-2.5 text-xs" aria-current={index === activeIndex ? 'step' : undefined}
          disabled={submitting} onClick={() => setActiveIndex(index)}>
          {isAnswered(item.id) ? <Check className="h-3 w-3 text-primary" /> : <span className="text-muted-foreground">{index + 1}</span>}
          {item.header}
        </Button>)}
      </div>}
      {question && answer && <div key={question.id} className="max-h-[min(32dvh,20rem)] space-y-2.5 overflow-y-auto overscroll-contain p-3">
        <div className="space-y-1">
          <p className="text-sm font-medium leading-5 text-foreground"><QuestionText>{question.header}</QuestionText></p>
          <div className="text-xs leading-5 text-muted-foreground"><QuestionText>{question.question}</QuestionText></div>
        </div>
        {question.options?.length ? <div className="space-y-1.5">
          {question.options.map((option) => {
            const checked = answer.selected.includes(option.label)
            return <label key={option.label} className={cn('flex min-h-10 cursor-pointer gap-2.5 rounded-lg border px-3 py-2 text-xs transition-colors focus-within:ring-2 focus-within:ring-ring/50',
              // Single-line rows center against the row; rows with a description align the
              // control with the first line so the extra line never pushes it off-center.
              option.description ? 'items-start' : 'items-center',
              checked ? 'border-primary/50 bg-primary/[0.06]' : 'border-border bg-background hover:bg-muted/50', submitting && 'pointer-events-none opacity-60')}>
              <input type={question.multiSelect ? 'checkbox' : 'radio'} name={`user-question-${request.id}-${question.id}`}
                className="h-4 w-4 shrink-0 accent-primary" checked={checked} disabled={submitting}
                onChange={(event) => {
                  const selected = question.multiSelect
                    ? event.target.checked ? [...answer.selected, option.label] : answer.selected.filter(item => item !== option.label)
                    : [option.label]
                  onAnswerChange(question.id, { selected, skipped: false })
                }} />
              <span className="min-w-0 flex-1 space-y-0.5">
                <span className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5">
                  <span className="font-medium text-foreground"><QuestionText>{option.label}</QuestionText></span>
                  {option.recommended && <Badge variant="secondary" className="px-1.5 py-0 text-[10px]">Recommended</Badge>}
                </span>
                {option.description && <span className="block leading-4 text-muted-foreground"><QuestionText>{option.description}</QuestionText></span>}
              </span>
            </label>
          })}
        </div> : null}
        {!question.multiSelect && answer.selected.length > 0 && <Button type="button" variant="ghost" size="sm"
          className="h-8 px-2 text-xs text-muted-foreground" disabled={submitting}
          onClick={() => onAnswerChange(question.id, { selected: [] })}>Clear selection</Button>}
        {question.allowFreeformInput !== false && (
          !question.options?.length || freeformOpen[question.id] || answer.freeText
            ? <Textarea aria-label={`Answer: ${question.header}`} value={answer.freeText ?? ''} rows={2}
                enterKeyHint="send" onKeyDown={submitTextareaOnEnter}
                placeholder={question.options?.length ? 'Or write your own answer…' : 'Type your answer…'}
                disabled={submitting} className="min-h-14 resize-y text-base sm:text-sm"
                onChange={(event) => onAnswerChange(question.id, { freeText: event.target.value, skipped: false })} />
            : <Button type="button" variant="ghost" size="sm" className="h-8 px-2 text-xs text-muted-foreground"
                disabled={submitting} onClick={() => setFreeformOpen(prev => ({ ...prev, [question.id]: true }))}>Write another answer</Button>
        )}
      </div>}
      <PromptActions submitting={submitting} disabled={lastQuestion ? !canSubmit : !question || !isAnswered(question.id)}
        onCancel={onCancel} submitLabel={lastQuestion ? 'Submit' : 'Next'}>
        {activeIndex > 0 && <Button type="button" variant="ghost" size="sm" className="h-9 gap-1 px-2 text-xs"
          disabled={submitting} onClick={() => setActiveIndex(activeIndex - 1)}><ChevronLeft className="h-3.5 w-3.5" />Back</Button>}
        {request.questions.length > 1 && <span className="text-[11px] text-muted-foreground">{activeIndex + 1}/{request.questions.length}</span>}
      </PromptActions>
    </form>
  )
}
