import { useState, useEffect, useCallback, useRef } from 'react'
import { ShieldCheck, ShieldX, Clock, Terminal, FileText, Info } from 'lucide-react'
import { getApiUrl } from '@/lib/gateway-url'
import { subscribeGatewayEvents } from '@/lib/gateway-events'
import { getAuthToken } from '@/lib/auth-token'
import { TooltipHint } from '@/components/ui/tooltip'

const GATEWAY = getApiUrl()

// ── Types ────────────────────────────────────────────────────────────

export interface ConsentRequestInfo {
  id: string
  actionId: string
  toolName: string
  summary: string
  preview: Record<string, unknown>
  risk: 'low' | 'medium' | 'high'
  policy: {
    consentLevel: 'none' | 'once' | 'always' | 'dangerous'
    description: string
    knownTool: boolean
    source: 'profile' | 'unknown-tool'
  }
  sessionId: string
  createdAt: string
  expiresAt: string
  status: 'pending' | 'approved' | 'rejected' | 'timeout'
  canApproveForever?: boolean
  individualApproval?: boolean
}

export type ConsentChoice = 'approve' | 'approve-forever' | 'reject'
export const foreverApprovalHelp = (request: ConsentRequestInfo) => request.individualApproval
  ? 'Allow this exact action in this session until you revoke it in Settings → Tools.'
  : 'Allow future calls to this tool in your chats and live calls. Manage approvals in Settings → Tools.'

export interface ConsentPolicyInfo {
  activeProfileName: string | null
  toolCount: number
  permissions: Array<{
    toolName: string
    consentLevel: 'none' | 'once' | 'always' | 'dangerous'
    risk: 'low' | 'medium' | 'high'
    description: string
  }>
  unknownToolsRequireConsent: boolean
}

export interface ConsentDecisionInfo {
  requestId: string
  actionId: string
  approved: boolean
  decidedAt: string
  decidedVia: string
  reason?: string
}

// Consent calls use the same bearer identity as chat, including token-only clients.
function consentFetch(url: string, init: RequestInit = {}): Promise<Response> {
  const headers = new Headers(init.headers)
  const token = getAuthToken()
  if (token) headers.set('Authorization', 'Bearer ' + token)
  return fetch(url, { ...init, headers })
}

export function fetchConsentRequest(requestId: string, signal: AbortSignal): Promise<Response> {
  return consentFetch(`${GATEWAY}/api/consent/${encodeURIComponent(requestId)}`, { signal, cache: 'no-store' })
}

export function postConsentDecision(requestId: string, decision: ConsentChoice, reason?: string): Promise<Response> {
  const action = decision === 'reject' ? 'reject' : 'approve'
  const body = decision === 'reject' ? { reason } : { scope: decision === 'approve-forever' ? 'forever' : 'once' }
  return consentFetch(`${GATEWAY}/api/consent/${encodeURIComponent(requestId)}/${action}`, {
    method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body),
  })
}

// Keep the request visible when the gateway rejects a decision.
export async function submitConsentDecision(
  requestId: string,
  decision: ConsentChoice,
  setQueue: (update: (previous: ConsentRequestInfo[]) => ConsentRequestInfo[]) => void,
  reason?: string,
): Promise<boolean> {
  const res = await postConsentDecision(requestId, decision, reason)
  if (!res.ok) return false
  setQueue((previous) => previous.filter((request) => request.id !== requestId))
  return true
}

// Reconcile only IDs the server confirms; an empty response does not prove that
// all pending requests were resolved. HTTP errors must not enable the UI mode.
export async function reconcileBulkApproval(
  res: Response,
  setQueue: (update: (previous: ConsentRequestInfo[]) => ConsentRequestInfo[]) => void,
): Promise<boolean> {
  if (!res.ok) return false
  const data: unknown = await res.json()
  const ids = data && typeof data === 'object' && 'requestIds' in data ? data.requestIds : undefined
  if (Array.isArray(ids)) {
    const approvedIds = new Set(ids.filter((id): id is string => typeof id === 'string'))
    setQueue((previous) => previous.filter((request) => !approvedIds.has(request.id)))
  }
  return true
}

// ── useConsentQueue hook ─────────────────────────────────────────────

export function useConsentQueue(sessionId?: string | null, enabled = true) {
  const [queue, setQueue] = useState<ConsentRequestInfo[]>([])
  const refreshId = useRef(0)
  const queueRevision = useRef(0)
  const sessionIdRef = useRef(sessionId)
  sessionIdRef.current = sessionId

  const updateQueue = useCallback((update: (previous: ConsentRequestInfo[]) => ConsentRequestInfo[]) => {
    queueRevision.current += 1
    setQueue(update)
  }, [])

  const refresh = useCallback(async () => {
    if (!enabled) return
    const id = ++refreshId.current
    const url = sessionId
      ? `${GATEWAY}/api/consent/pending/${sessionId}`
      : `${GATEWAY}/api/consent/pending`
    try {
      while (id === refreshId.current && sessionId === sessionIdRef.current) {
        const revision = queueRevision.current
        const res = await consentFetch(url)
        if (!res.ok) return
        const data = (await res.json()) as { requests: ConsentRequestInfo[] }
        if (id !== refreshId.current || sessionId !== sessionIdRef.current) return
        // A live request or decision can arrive while a snapshot is in flight.
        if (revision !== queueRevision.current) continue
        if (Array.isArray(data.requests)) setQueue(data.requests)
        return
      }
    } catch {
      // The socket reconnect will refresh the queue.
    }
  }, [enabled, sessionId])
  const refreshRef = useRef(refresh)
  refreshRef.current = refresh

  useEffect(() => {
    void refresh()
    return () => { refreshId.current += 1 }
  }, [refresh])

  useEffect(() => {
    if (!enabled) return
    return subscribeGatewayEvents(['gateway.connected', 'consent.required', 'consent.resolved'], ({ type, payload }) => {
      if (type === 'gateway.connected') {
        void refreshRef.current()
      } else if (type === 'consent.required') {
        const request = payload as (ConsentRequestInfo & { originSessionId?: string }) | undefined
        if (!request?.id) return
        const currentSessionId = sessionIdRef.current
        // Plan-run worker approvals also appear in the chat that started the run.
        if (!currentSessionId || request.sessionId === currentSessionId || request.originSessionId === currentSessionId) {
          updateQueue((prev) => prev.some((item) => item.id === request.id) ? prev : [...prev, request])
        }
      } else {
        const decision = payload as ConsentDecisionInfo | undefined
        if (decision?.requestId) updateQueue((prev) => prev.filter((r) => r.id !== decision.requestId))
      }
    })
  }, [enabled, updateQueue])

  const approve = useCallback(async (requestId: string, scope: 'once' | 'forever' = 'once') => {
    try {
      return await submitConsentDecision(requestId, scope === 'forever' ? 'approve-forever' : 'approve', updateQueue)
    } catch {
      return false
    }
  }, [updateQueue])

  const reject = useCallback(async (requestId: string, reason?: string) => {
    try {
      return await submitConsentDecision(requestId, 'reject', updateQueue, reason)
    } catch {
      return false
    }
  }, [updateQueue])

  const approvePendingForRequest = useCallback(async (requestId: string, options?: { switchToFullAccess?: boolean }) => {
    try {
      const res = await consentFetch(`${GATEWAY}/api/consent/${requestId}/approve-all`, {
        method: 'POST',
        ...(options?.switchToFullAccess
          ? {
              headers: { 'Content-Type': 'application/json' },
              body: JSON.stringify({ switchToFullAccess: true }),
            }
          : {}),
      })
      return await reconcileBulkApproval(res, updateQueue)
    } catch {
      return false
    }
  }, [updateQueue])

  return { queue, approve, reject, approvePendingForRequest, refresh }
}

export function useConsentPolicy() {
  const [policy, setPolicy] = useState<ConsentPolicyInfo | null>(null)

  const refresh = useCallback(async () => {
    try {
      const res = await consentFetch(`${GATEWAY}/api/consent/policy`)
      const data = (await res.json()) as ConsentPolicyInfo
      setPolicy(data)
    } catch {
      setPolicy(null)
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  return { policy, refresh }
}

// ── RiskBadge ────────────────────────────────────────────────────────

function RiskBadge({ risk }: { risk: 'low' | 'medium' | 'high' }) {
  const dots = {
    low: 'bg-emerald-500',
    medium: 'bg-amber-500',
    high: 'bg-red-500',
  }

  return (
    <span className="inline-flex items-center gap-1.5 text-xs font-medium text-muted-foreground capitalize">
      <span className={`h-1.5 w-1.5 rounded-full ${dots[risk]}`} />
      {risk}
    </span>
  )
}

function ConsentLevelBadge({ level }: { level: ConsentRequestInfo['policy']['consentLevel'] }) {
  const dots = {
    none: 'bg-emerald-500',
    once: 'bg-blue-500',
    always: 'bg-amber-500',
    dangerous: 'bg-red-500',
  }

  return (
    <span className="inline-flex items-center gap-1.5 text-xs font-medium text-muted-foreground capitalize">
      <span className={`h-1.5 w-1.5 rounded-full ${dots[level]}`} />
      {level}
    </span>
  )
}

// ── TimeRemaining ────────────────────────────────────────────────────

function TimeRemaining({ expiresAt }: { expiresAt: string }) {
  const [remaining, setRemaining] = useState('')

  useEffect(() => {
    const update = () => {
      const diff = new Date(expiresAt).getTime() - Date.now()
      if (diff <= 0) {
        setRemaining('expired')
        return
      }
      const secs = Math.ceil(diff / 1000)
      if (secs > 60) {
        setRemaining(`${Math.ceil(secs / 60)}m`)
      } else {
        setRemaining(`${secs}s`)
      }
    }
    update()
    const interval = setInterval(update, 1000)
    return () => clearInterval(interval)
  }, [expiresAt])

  return (
    <span className="inline-flex items-center gap-1 text-xs text-muted-foreground">
      <Clock className="h-3 w-3" />
      {remaining}
    </span>
  )
}

// ── ToolIcon ─────────────────────────────────────────────────────────

export function ToolIcon({ toolName }: { toolName: string }) {
  let icon = <Info className="h-3.5 w-3.5" />
  if (toolName.startsWith('terminal.')) icon = <Terminal className="h-3.5 w-3.5" />
  else if (toolName.startsWith('file.')) icon = <FileText className="h-3.5 w-3.5" />

  return (
    <span className="inline-flex items-center justify-center h-7 w-7 rounded-md bg-muted text-muted-foreground shrink-0 mt-0.5">
      {icon}
    </span>
  )
}

// ── PreviewBlock ─────────────────────────────────────────────────────

function PreviewBlock({ preview, toolName }: { preview: Record<string, unknown>; toolName: string }) {
  const command = preview.command as string | undefined
  const filePath = preview.path as string | undefined
  const content = preview.content as string | undefined

  if (command) {
    return (
      <div className="rounded-md bg-muted p-3 font-mono text-xs leading-relaxed overflow-x-auto">
        <span className="text-muted-foreground">$ </span>
        {command}
      </div>
    )
  }

  if (filePath) {
    return (
      <div className="rounded-md bg-muted p-3 text-xs leading-relaxed overflow-x-auto">
        <div className="text-muted-foreground mb-1">{toolName}: {filePath}</div>
        {content && (
          <pre className="font-mono whitespace-pre-wrap">{
            content.length > 500 ? content.slice(0, 500) + '...' : content
          }</pre>
        )}
      </div>
    )
  }

  // Generic preview
  return (
    <div className="rounded-md bg-muted p-3 font-mono text-xs leading-relaxed overflow-x-auto">
      {JSON.stringify(preview, null, 2)}
    </div>
  )
}

// ── ActionCard ───────────────────────────────────────────────────────

export function ForeverApproval({ request, busy, saving, onClick }: {
  request: ConsentRequestInfo
  busy: boolean
  saving?: boolean
  onClick: () => void
}) {
  if (!request.canApproveForever) return null
  return (
    <TooltipHint content={foreverApprovalHelp(request)}>
      <button type="button" disabled={busy} onClick={onClick}
        className="mr-auto min-h-10 cursor-pointer whitespace-nowrap text-xs text-muted-foreground underline-offset-4 hover:underline focus-visible:underline disabled:opacity-50">
        {saving ? 'Saving…' : 'Approve forever'}
      </button>
    </TooltipHint>
  )
}

export interface ActionCardProps {
  request: ConsentRequestInfo
  onApprove: (requestId: string, scope?: 'once' | 'forever') => Promise<boolean>
  onReject: (requestId: string, reason?: string) => Promise<boolean>
  compact?: boolean
}

export function ActionCard({ request, onApprove, onReject, compact = false }: ActionCardProps) {
  const [deciding, setDeciding] = useState(false)
  const [failed, setFailed] = useState(false)

  const handleDecision = async (choice: ConsentChoice) => {
    setDeciding(true)
    setFailed(false)
    const ok = await (choice === 'reject' ? onReject(request.id) : onApprove(request.id, choice === 'approve-forever' ? 'forever' : 'once'))
    setFailed(!ok)
    setDeciding(false)
  }
  const error = failed && <p role="alert" className="text-xs text-destructive">Couldn’t save your decision. Try again.</p>

  if (compact) {
    return (
      <div className="px-3 py-2.5 rounded-lg border bg-card">
        <div className="flex items-center gap-2">
          <ToolIcon toolName={request.toolName} />
          <span className="flex-1 min-w-0 text-xs font-semibold truncate text-foreground">{request.toolName}</span>
          <TimeRemaining expiresAt={request.expiresAt} />
        </div>
        <p className="mt-1.5 text-xs leading-relaxed text-muted-foreground">{request.summary}</p>
        <div className="mt-2">
          <PreviewBlock preview={request.preview} toolName={request.toolName} />
        </div>
        <div className="mt-2 flex flex-wrap items-center gap-x-2.5 gap-y-1.5">
          <RiskBadge risk={request.risk} />
          <ConsentLevelBadge level={request.policy.consentLevel} />
          <div className="ml-auto flex flex-wrap items-center justify-end gap-1.5">
            <ForeverApproval request={request} busy={deciding} onClick={() => void handleDecision('approve-forever')} />
            <button
              onClick={() => void handleDecision('reject')}
              disabled={deciding}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md text-xs font-medium bg-muted text-muted-foreground hover:bg-muted/70 hover:text-foreground disabled:opacity-50 disabled:cursor-not-allowed transition-colors"
            >
              <ShieldX className="h-3.5 w-3.5" />
              Reject
            </button>
            <button
              onClick={() => void handleDecision('approve')}
              disabled={deciding}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md text-xs font-medium bg-green-600 text-white hover:bg-green-500 disabled:opacity-50 disabled:cursor-not-allowed transition-colors"
            >
              <ShieldCheck className="h-3.5 w-3.5" />
              Approve once
            </button>
          </div>
        </div>
        {error}
      </div>
    )
  }

  return (
    <div className="rounded-lg border bg-card shadow-sm overflow-hidden">
      {/* Header */}
      <div className="flex items-center justify-between px-4 py-3 border-b bg-muted/30">
        <div className="flex items-center gap-2">
          <ToolIcon toolName={request.toolName} />
          <span className="text-sm font-medium">{request.toolName}</span>
          <RiskBadge risk={request.risk} />
          <ConsentLevelBadge level={request.policy.consentLevel} />
        </div>
        <TimeRemaining expiresAt={request.expiresAt} />
      </div>

      {/* Body */}
      <div className="p-4 space-y-3">
        <p className="text-sm text-foreground">{request.summary}</p>
        <div className="space-y-1">
          <p className="text-xs text-muted-foreground">{request.policy.description}</p>
        </div>
        <PreviewBlock preview={request.preview} toolName={request.toolName} />
      </div>

      {/* Actions */}
      <div className="flex flex-wrap items-center justify-end gap-2 px-4 py-3 border-t bg-muted/20">
        {error}
        <ForeverApproval request={request} busy={deciding} onClick={() => void handleDecision('approve-forever')} />
        <button
          onClick={() => void handleDecision('reject')}
          disabled={deciding}
          className="inline-flex items-center gap-1.5 px-4 py-2 rounded-md text-xs font-medium bg-red-500/10 text-red-600 dark:text-red-400 hover:bg-red-500/20 disabled:opacity-50 transition-colors"
        >
          <ShieldX className="h-3.5 w-3.5" />
          Reject
        </button>
        <button
          onClick={() => void handleDecision('approve')}
          disabled={deciding}
          className="inline-flex items-center gap-1.5 px-4 py-2 rounded-md text-xs font-medium bg-green-500/10 text-green-600 dark:text-green-400 hover:bg-green-500/20 disabled:opacity-50 transition-colors"
        >
          <ShieldCheck className="h-3.5 w-3.5" />
          Approve once
        </button>
      </div>
    </div>
  )
}
