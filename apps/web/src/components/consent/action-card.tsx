import { useState, useEffect, useCallback, useRef } from 'react'
import { ShieldCheck, ShieldX, Clock, Terminal, FileText, Info } from 'lucide-react'
import { getApiUrl, getWsUrl } from '@/lib/gateway-url'
import { getAuthToken } from '@/lib/auth-token'

const GATEWAY = getApiUrl()
const WS_URL = getWsUrl()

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
}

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

// Keep the request visible when the gateway rejects a decision.
export async function submitConsentDecision(
  requestId: string,
  decision: 'approve' | 'reject',
  setQueue: (update: (previous: ConsentRequestInfo[]) => ConsentRequestInfo[]) => void,
  reason?: string,
): Promise<boolean> {
  const init: RequestInit = decision === 'reject'
    ? { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ reason }) }
    : { method: 'POST' }
  const res = await consentFetch(`${GATEWAY}/api/consent/${requestId}/${decision}`, init)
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

  // Listen for WS events (authenticated so consent.required reaches the UI in real time)
  useEffect(() => {
    if (!enabled) return
    let disposed = false
    let ws: WebSocket | null = null
    let reconnectTimer: ReturnType<typeof setTimeout> | null = null

    const handleMessage = (event: MessageEvent) => {
      if (disposed) return
      try {
        const msg = JSON.parse(event.data) as { type: string; payload: unknown }

        if (msg.type === 'consent.required') {
          const request = msg.payload as ConsentRequestInfo & { originSessionId?: string }
          const currentSessionId = sessionIdRef.current
          // Plan-run worker approvals also appear in the chat that started the run.
          if (!currentSessionId || request.sessionId === currentSessionId || request.originSessionId === currentSessionId) {
            updateQueue((prev) => prev.some((item) => item.id === request.id) ? prev : [...prev, request])
          }
        }

        if (msg.type === 'consent.resolved') {
          const decision = msg.payload as ConsentDecisionInfo
          updateQueue((prev) => prev.filter((r) => r.id !== decision.requestId))
        }
      } catch {
        // ignore parse errors
      }
    }

    const connect = () => {
      if (disposed) return
      const token = getAuthToken()
      const socket = new WebSocket(token ? `${WS_URL}?token=${encodeURIComponent(token)}` : WS_URL)
      ws = socket

      socket.onmessage = handleMessage

      socket.onopen = () => {
        if (disposed) return
        void refreshRef.current()
      }

      socket.onclose = () => {
        ws = null
        if (disposed) return
        reconnectTimer = setTimeout(connect, 1000)
      }

      socket.onerror = () => {
        // onclose will fire after onerror and trigger reconnect
      }
    }

    connect()

    return () => {
      disposed = true
      if (reconnectTimer) clearTimeout(reconnectTimer)
      if (ws) {
        ws.onmessage = null
        ws.onerror = null
        ws.onclose = null
        try {
          ws.close()
        } catch {
          // ignore close races during React dev remounts
        }
      }
    }
  }, [enabled, updateQueue])

  const approve = useCallback(async (requestId: string) => {
    try {
      return await submitConsentDecision(requestId, 'approve', updateQueue)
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

export interface ActionCardProps {
  request: ConsentRequestInfo
  onApprove: (requestId: string) => void
  onReject: (requestId: string, reason?: string) => void
  compact?: boolean
}

export function ActionCard({ request, onApprove, onReject, compact = false }: ActionCardProps) {
  const [deciding, setDeciding] = useState(false)

  const handleApprove = async () => {
    setDeciding(true)
    onApprove(request.id)
  }

  const handleReject = async () => {
    setDeciding(true)
    onReject(request.id)
  }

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
          <div className="ml-auto flex items-center gap-1.5">
            <button
              onClick={handleReject}
              disabled={deciding}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md text-xs font-medium bg-muted text-muted-foreground hover:bg-muted/70 hover:text-foreground disabled:opacity-50 disabled:cursor-not-allowed transition-colors"
            >
              <ShieldX className="h-3.5 w-3.5" />
              Reject
            </button>
            <button
              onClick={handleApprove}
              disabled={deciding}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md text-xs font-medium bg-green-600 text-white hover:bg-green-500 disabled:opacity-50 disabled:cursor-not-allowed transition-colors"
            >
              <ShieldCheck className="h-3.5 w-3.5" />
              Approve
            </button>
          </div>
        </div>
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
          {!request.policy.knownTool && (
            <p className="text-xs text-red-600 dark:text-red-400">
              Unknown tool: blocked behind dangerous consent until added to the active profile.
            </p>
          )}
        </div>
        <PreviewBlock preview={request.preview} toolName={request.toolName} />
      </div>

      {/* Actions */}
      <div className="flex items-center justify-end gap-2 px-4 py-3 border-t bg-muted/20">
        <button
          onClick={handleReject}
          disabled={deciding}
          className="inline-flex items-center gap-1.5 px-4 py-2 rounded-md text-xs font-medium bg-red-500/10 text-red-600 dark:text-red-400 hover:bg-red-500/20 disabled:opacity-50 transition-colors"
        >
          <ShieldX className="h-3.5 w-3.5" />
          Reject
        </button>
        <button
          onClick={handleApprove}
          disabled={deciding}
          className="inline-flex items-center gap-1.5 px-4 py-2 rounded-md text-xs font-medium bg-green-500/10 text-green-600 dark:text-green-400 hover:bg-green-500/20 disabled:opacity-50 transition-colors"
        >
          <ShieldCheck className="h-3.5 w-3.5" />
          Approve
        </button>
      </div>
    </div>
  )
}
