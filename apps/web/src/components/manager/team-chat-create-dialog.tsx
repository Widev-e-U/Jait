import { useEffect, useState } from 'react'
import type { TeamRoom } from '@jait/shared'
import { Check } from 'lucide-react'
import { agentsApi } from '@/lib/agents-api'
import { teamChatApi } from '@/lib/team-chat-api'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { AgentAvatar } from './agent-avatar'

/** The slice of an agent this picker needs, shared by saved agents and sidebar rows. */
export interface TeamChatAgentOption {
  id: string
  name: string
  avatar: string
}

interface TeamChatCreateDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** Agents to pick from. Loaded on open when the caller has none at hand. */
  agents?: readonly TeamChatAgentOption[]
  /** Seeds the agent filter, e.g. from a `agentQ` deep link. */
  initialAgentSearch?: string
  onCreated: (room: TeamRoom) => void
}

/**
 * Names a room and picks its members. Shared by the Team Chats panel and the
 * "Agents & Team Chats" sidebar section so both create rooms the same way.
 */
export function TeamChatCreateDialog({ open, onOpenChange, agents: providedAgents, initialAgentSearch = '', onCreated }: TeamChatCreateDialogProps) {
  const [loadedAgents, setLoadedAgents] = useState<readonly TeamChatAgentOption[]>([])
  const agents = providedAgents ?? loadedAgents
  const [name, setName] = useState('')
  const [memberIds, setMemberIds] = useState<string[]>([])
  const [agentSearch, setAgentSearch] = useState(initialAgentSearch)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!open) return
    setName(''); setMemberIds([]); setAgentSearch(initialAgentSearch); setError(null)
  }, [open, initialAgentSearch])

  useEffect(() => {
    if (!open || providedAgents) return
    let active = true
    void agentsApi.listPersonaAgents().then(profiles => { if (active) setLoadedAgents(profiles) })
      .catch(() => { if (active) setLoadedAgents([]) })
    return () => { active = false }
  }, [open, providedAgents])

  const create = async () => {
    if (saving || !name.trim() || !memberIds.length) return
    setSaving(true); setError(null)
    try {
      const { room } = await teamChatApi.create({ name: name.trim(), memberIds })
      onCreated(room)
      onOpenChange(false)
    } catch (caught) { setError(caught instanceof Error ? caught.message : 'Could not create team chat') }
    finally { setSaving(false) }
  }

  const visibleAgents = agents.filter(agent => agent.name.toLowerCase().includes(agentSearch.toLowerCase()))

  return (
    <Dialog open={open} onOpenChange={next => { if (!saving) onOpenChange(next) }}>
      <DialogContent className="max-w-lg">
        <DialogHeader><DialogTitle>Create team chat</DialogTitle><DialogDescription>Name the chat and select the agents you want to include.</DialogDescription></DialogHeader>
        <label className="space-y-1 text-sm font-medium">Chat name<input autoFocus maxLength={100} value={name} onChange={event => setName(event.target.value)} className="block h-9 w-full rounded-md border bg-background px-3" /></label>
        <fieldset className="min-w-0"><legend className="mb-2 text-sm font-medium">Agents · {memberIds.length} selected</legend>
          <input aria-label="Search agents" placeholder="Search agents" value={agentSearch} onChange={event => setAgentSearch(event.target.value)} className="mb-3 h-9 w-full rounded-md border bg-background px-3 text-sm" />
          <div className="grid max-h-[40vh] grid-cols-3 gap-2 overflow-y-auto p-1 sm:grid-cols-4">
            {visibleAgents.map(agent => {
              const checked = memberIds.includes(agent.id)
              return <button type="button" key={agent.id} aria-label={agent.name} aria-pressed={checked} onClick={() => setMemberIds(ids => checked ? ids.filter(id => id !== agent.id) : [...ids, agent.id])} className={`relative flex min-w-0 flex-col items-center gap-2 rounded-lg border p-3 hover:bg-accent ${checked ? 'border-primary bg-accent ring-1 ring-primary' : ''}`}>
                {checked && <Check className="absolute right-1 top-1 h-3 w-3 text-primary" />}<AgentAvatar avatar={agent.avatar} className="h-10 w-10" /><span className="w-full truncate text-center text-xs font-medium">{agent.name}</span>
              </button>
            })}
          </div>
          {!agents.length && <p className="text-sm text-muted-foreground">Create agents on the Agents page first.</p>}
        </fieldset>
        {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
        <DialogFooter><Button variant="outline" disabled={saving} onClick={() => onOpenChange(false)}>Cancel</Button><Button disabled={saving || !name.trim() || !memberIds.length || memberIds.length > 50} onClick={() => void create()}>{saving ? 'Creating…' : 'Create team chat'}</Button></DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
