import { useEffect, useRef, useState } from 'react'
import { Plus } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { useConfirmDialog } from '@/components/ui/confirm-dialog'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { LoadingState } from '@/components/ui/loading-state'
import { getApiUrl } from '@/lib/gateway-url'

interface SavedApproval {
  toolName: string
  approvedAt: string
}

interface ToolApprovalsData {
  approvals: SavedApproval[]
  tools: Array<{ name: string; displayName?: string }>
}

function approvalLabel(name: string) {
  const match = /^outgoing:(.+):([a-f0-9]{64})$/.exec(name)
  return match ? `${match[1]} · One outgoing action · ${match[2]!.slice(0, 8)}` : name
}

const approvalsUrl = `${getApiUrl()}/api/consent/tool-approvals`
const approvalDate = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' })

export function ToolApprovalsSettings({ token }: { token: string | null }) {
  const confirm = useConfirmDialog()
  const [data, setData] = useState<ToolApprovalsData | null>(null)
  const [loadError, setLoadError] = useState(false)
  const [reload, setReload] = useState(0)
  const [adding, setAdding] = useState(false)
  const [query, setQuery] = useState('')
  const [selectedTool, setSelectedTool] = useState('')
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const lifetime = useRef<AbortController | null>(null)

  useEffect(() => {
    setData(null)
    setLoadError(false)
    setSaving(false)
    setError('')
    setAdding(false)
    if (!token) return
    const controller = new AbortController()
    lifetime.current = controller
    void (async () => {
      try {
        const response = await fetch(approvalsUrl, { headers: { Authorization: `Bearer ${token}` }, signal: controller.signal })
        if (!response.ok) throw new Error('Could not load saved approvals')
        const next = await response.json() as ToolApprovalsData
        if (!controller.signal.aborted) setData(next)
      } catch {
        if (!controller.signal.aborted) setLoadError(true)
      }
    })()
    return () => controller.abort()
  }, [token, reload])

  const changeApprovals = async (method: 'POST' | 'DELETE', toolName?: string) => {
    const signal = lifetime.current?.signal
    if (!token || !signal || signal.aborted || saving) return false
    setSaving(true)
    setError('')
    try {
      const headers = new Headers({ Authorization: `Bearer ${token}` })
      if (method === 'POST') headers.set('Content-Type', 'application/json')
      const url = method === 'DELETE' && toolName ? `${approvalsUrl}/${encodeURIComponent(toolName)}` : approvalsUrl
      const response = await fetch(url, {
        method, headers, signal,
        body: method === 'POST' ? JSON.stringify({ toolName }) : undefined,
      })
      if (!response.ok) throw new Error('Could not update saved approvals')
      const { approvals } = await response.json() as { approvals: SavedApproval[] }
      if (signal.aborted) return false
      setData(current => current && { ...current, approvals })
      return true
    } catch {
      if (!signal.aborted) setError('Couldn’t update saved approvals. Try again.')
      return false
    } finally {
      if (!signal.aborted) setSaving(false)
    }
  }

  const clearApprovals = async () => {
    if (await confirm({
      title: 'Clear all saved tool approvals?',
      description: 'Tools will follow their usual approval rules the next time they’re used.',
      confirmLabel: 'Clear all',
      variant: 'destructive',
    })) await changeApprovals('DELETE')
  }

  const approvedNames = new Set(data?.approvals.map(approval => approval.toolName))
  const availableTools = data?.tools.filter(tool => !approvedNames.has(tool.name)) ?? []
  const search = query.trim().toLowerCase().replace(/\s+/g, '')
  const matchingTools = availableTools.filter(tool => `${tool.displayName ?? ''} ${tool.name}`.toLowerCase().replace(/\s+/g, '').includes(search))

  return (
    <Card id="tool-approvals" className="space-y-4 p-4 sm:p-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <h2 className="text-base font-semibold">Saved tool approvals</h2>
          <p className="text-sm text-muted-foreground">Chat approvals apply to a tool. Outgoing agent approvals apply to one set of inputs in one session.</p>
        </div>
        <Dialog open={adding} onOpenChange={open => {
          if (saving) return
          if (open) {
            setQuery('')
            setSelectedTool('')
          }
          setError('')
          setAdding(open)
        }}>
          <DialogTrigger asChild>
            <Button size="sm" variant="outline" disabled={!availableTools.length || saving}>
              <Plus className="size-4" aria-hidden="true" /> Add tool
            </Button>
          </DialogTrigger>
          <DialogContent>
            <DialogHeader>
              <DialogTitle>Approve a tool forever</DialogTitle>
              <DialogDescription>Future calls to this tool can run without asking for your approval.</DialogDescription>
            </DialogHeader>
            <Input ignorePasswordManagers aria-label="Search tools" placeholder="Search tools" value={query} disabled={saving}
              onChange={event => { setQuery(event.target.value); setSelectedTool('') }} />
            <fieldset className="max-h-60 overflow-y-auto rounded-lg border p-1" disabled={saving}>
              <legend className="sr-only">Tool to approve</legend>
              {matchingTools.map(tool => (
                <label key={tool.name} className="flex cursor-pointer items-center gap-2 rounded-md p-2 text-sm hover:bg-muted">
                  <input type="radio" name="tool-approval" value={tool.name} checked={selectedTool === tool.name}
                    onChange={() => setSelectedTool(tool.name)} className="shrink-0 accent-primary" />
                  <span className="min-w-0 [overflow-wrap:anywhere]">
                    {tool.displayName && tool.displayName !== tool.name && <span className="block">{tool.displayName}</span>}
                    <code className="text-xs text-muted-foreground">{tool.name}</code>
                  </span>
                </label>
              ))}
              {!matchingTools.length && <p className="p-2 text-sm text-muted-foreground">No tools match your search.</p>}
            </fieldset>
            {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
            <DialogFooter>
              <Button variant="outline" disabled={saving} onClick={() => setAdding(false)}>Cancel</Button>
              <Button disabled={!selectedTool || saving} onClick={async () => {
                if (await changeApprovals('POST', selectedTool)) setAdding(false)
              }}>{saving ? 'Saving…' : 'Approve forever'}</Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      </div>
      {!data ? (
        <LoadingState label="Loading saved approvals" error={loadError ? 'Couldn’t load saved approvals.' : null}
          onRetry={() => setReload(count => count + 1)} />
      ) : data.approvals.length ? (
        <>
          <table className="w-full table-fixed text-left text-sm" aria-label="Saved tool approvals">
            <thead className="text-xs text-muted-foreground">
              <tr className="border-b">
                <th scope="col" className="px-1 py-2 font-medium">Tool</th>
                <th scope="col" className="w-24 px-1 py-2 font-medium sm:w-36">Approved on</th>
                <th scope="col" className="w-20"><span className="sr-only">Actions</span></th>
              </tr>
            </thead>
            <tbody>
              {data.approvals.map(approval => (
                <tr key={approval.toolName} className="border-b">
                  <th scope="row" className="px-1 py-2 font-normal"><code className="text-xs [overflow-wrap:anywhere]">{approvalLabel(approval.toolName)}</code></th>
                  <td className="px-1 py-2 text-xs text-muted-foreground">
                    <time dateTime={approval.approvedAt}>{approvalDate.format(new Date(approval.approvedAt))}</time>
                  </td>
                  <td className="py-1 text-right">
                    <Button size="sm" variant="ghost" disabled={saving} aria-label={`Remove approval for ${approvalLabel(approval.toolName)}`}
                      onClick={() => void changeApprovals('DELETE', approval.toolName)}>Remove</Button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <div className="flex justify-end">
            <Button size="sm" variant="outline" disabled={saving} onClick={() => void clearApprovals()}>Clear all</Button>
          </div>
        </>
      ) : <p className="rounded-lg border border-dashed p-3 text-sm text-muted-foreground">No tools are approved forever.</p>}
      {error && !adding && <p role="alert" className="text-sm text-destructive">{error}</p>}
    </Card>
  )
}
