import { useUrlSearchState } from '@/hooks/useUrlSearchState'
import { useEffect, useRef, useState, type ReactNode } from 'react'
import type { AgentRuntimeState, TeamRoom } from '@jait/shared'
import { ArrowLeft, Check, MessagesSquare, Plus, Search, Trash2 } from 'lucide-react'
import { useConfirmDialog } from '@/components/ui/confirm-dialog'
import { agentsApi } from '@/lib/agents-api'
import { teamChatApi } from '@/lib/team-chat-api'
import { teamMembers } from '@/lib/agent-organization'
import type { PersonaAgentDraft } from '@/lib/persona-agents'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { AgentAvatar } from './agent-avatar'
import { TeamAvatar } from './team-avatar'
import { TeamRoomView } from './team-room'

export function TeamChatsPanel({ isMobile, children, onClose }: { isMobile: boolean; children: ReactNode; onClose?: () => void }) {
  const [rooms, setRooms] = useState<TeamRoom[]>([])
  const [agents, setAgents] = useState<PersonaAgentDraft[]>([])
  const [selectedId, setSelectedId] = useUrlSearchState('chat', 'teamRoom')
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [creating, setCreating] = useState(false)
  const [name, setName] = useState('')
  const [memberIds, setMemberIds] = useState<string[]>([])
  const [search, setSearch] = useUrlSearchState('chat', 'teamQ')
  const [agentSearch, setAgentSearch] = useUrlSearchState('chat', 'agentQ')
  useEffect(() => { if (agentSearch) setCreating(true) }, [agentSearch])
  const [saving, setSaving] = useState(false)
  const [createError, setCreateError] = useState<string | null>(null)
  const [deletingId, setDeletingId] = useState<string | null>(null)
  const confirm = useConfirmDialog()
  const drafts = useRef(new Map<string, string>())
  const [runtime, setRuntime] = useState<{ roomId: string; memberStates: ReadonlyMap<string, AgentRuntimeState> } | null>(null)
  useEffect(() => {
    let active = true
    Promise.all([teamChatApi.list(), agentsApi.listPersonaAgents()]).then(([result, profiles]) => {
      if (!active) return
      setRooms(result.rooms); setAgents(profiles)
    }).catch(error => { if (active) setError(error instanceof Error ? error.message : 'Could not load team chats') })
      .finally(() => { if (active) setLoading(false) })
    return () => { active = false }
  }, [])
  const create = async () => {
    if (saving || !name.trim() || !memberIds.length) return
    setSaving(true); setCreateError(null)
    try {
      const { room } = await teamChatApi.create({ name: name.trim(), memberIds })
      setRooms(existing => [room, ...existing]); setSelectedId(room.id); setCreating(false)
    } catch (error) { setCreateError(error instanceof Error ? error.message : 'Could not create team chat') }
    finally { setSaving(false) }
  }
  const openCreate = () => { setName(''); setMemberIds([]); setAgentSearch(''); setCreateError(null); setCreating(true) }
  const removeRoom = async (room: TeamRoom) => {
    if (deletingId) return
    const confirmed = await confirm({
      title: `Delete “${room.name}”?`,
      description: 'This permanently deletes the team chat with its messages and delivery history. Work threads the agents started stay in Threads.',
      confirmLabel: 'Delete',
      cancelLabel: 'Cancel',
      variant: 'destructive',
    })
    if (!confirmed) return
    setDeletingId(room.id); setError(null)
    try {
      await teamChatApi.remove(room.id)
      setRooms(existing => existing.filter(found => found.id !== room.id))
      if (selectedId === room.id) setSelectedId('')
    } catch (error) { setError(error instanceof Error ? error.message : 'Could not delete team chat') }
    finally { setDeletingId(null) }
  }
  const selected = rooms.find(room => room.id === selectedId)
  const membersFor = (room: TeamRoom) => room.memberIds ? agents.filter(agent => room.memberIds!.includes(agent.id)) : teamMembers(room.rootAgentId, agents)
  const missingRoom = !loading && !error && !!selectedId && !selected
  return <section aria-label="Team chats" className={`flex min-h-0 min-w-0 flex-1 ${isMobile ? 'flex-col' : ''}`}>
    <aside data-desktop-side-panel aria-label="Team chats panel" className={`flex min-h-0 shrink-0 flex-col bg-background ${isMobile ? 'max-h-[34%] w-full border-b' : 'w-80 border-r'}`}>
      <header className="flex min-h-11 items-center gap-2 border-b px-3">
        {onClose && <Button variant="ghost" size="icon" className="h-8 w-8" aria-label="Back to chat" onClick={onClose}><ArrowLeft className="h-4 w-4" /></Button>}
        <MessagesSquare className="h-4 w-4 text-muted-foreground" /><h1 className="section-title flex-1">Team Chats</h1>
        <Button variant="ghost" size="icon" className="h-8 w-8" aria-label="New team chat" onClick={openCreate}><Plus className="h-4 w-4" /></Button>
      </header>
      <label data-desktop-no-drag className="relative m-3"><Search className="absolute left-2 top-2.5 h-4 w-4 text-muted-foreground" /><input aria-label="Search team chats" placeholder="Search team chats" value={search} onChange={event => setSearch(event.target.value)} className="h-9 w-full rounded-md border bg-background pl-8 pr-2 text-sm" /></label>
      <nav aria-label="Team chat list" className="min-h-0 flex-1 space-y-1 overflow-y-auto px-2 pb-3">
        {loading && <p className="px-2 text-sm text-muted-foreground">Loading team chats…</p>}
        {missingRoom && <p role="status" className="px-2 text-sm text-muted-foreground">This team room is unavailable.</p>}
        {error && <p role="alert" className="px-2 text-sm text-destructive">{error}</p>}
        {!loading && !error && !rooms.length && <p className="px-2 text-sm text-muted-foreground">Create a team chat and choose its agents.</p>}
        {rooms.filter(room => room.name.toLowerCase().includes(search.toLowerCase())).map(room => <div key={room.id} className="group relative">
          <button type="button" aria-current={selectedId === room.id ? 'page' : undefined} onClick={() => setSelectedId(room.id)} className={`flex w-full items-center gap-3 rounded-md px-2 py-2 pr-9 text-left hover:bg-accent ${selectedId === room.id ? 'bg-accent' : ''}`}>
            <TeamAvatar members={membersFor(room)} memberStates={runtime?.roomId === room.id ? runtime.memberStates : undefined} size={32} />
            <span className="min-w-0"><span className="block truncate text-sm font-medium">{room.name}</span><span className="block truncate text-xs text-muted-foreground">{membersFor(room).map(agent => agent.name).join(', ') || 'No members'}</span></span>
          </button>
          <Button variant="ghost" size="icon" className="absolute right-1 top-1/2 size-7 -translate-y-1/2 text-muted-foreground hover:text-destructive" aria-label={`Delete ${room.name}`} disabled={deletingId === room.id} onClick={() => void removeRoom(room)}><Trash2 className="size-4" /></Button>
        </div>)}
      </nav>
    </aside>
    <div hidden={!!selected} className={selected ? 'hidden' : 'flex min-h-0 min-w-0 flex-1 flex-col'}>{children}</div>
    {selected && <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      <TeamRoomView key={selected.id} roomId={selected.id} initialIdentity={{ id: selected.id, name: selected.name, members: membersFor(selected) }} onBack={() => setSelectedId('')} backLabel="Back to team chats" initialInput={drafts.current.get(selected.id) ?? ''} onInputChange={text => drafts.current.set(selected.id, text)} onRuntimeChange={setRuntime} />
    </div>}
    <Dialog open={creating} onOpenChange={open => { if (!saving) setCreating(open) }}>
      <DialogContent className="max-w-lg">
        <DialogHeader><DialogTitle>Create team chat</DialogTitle><DialogDescription>Name the chat and select the agents you want to include.</DialogDescription></DialogHeader>
        <label className="space-y-1 text-sm font-medium">Chat name<input autoFocus maxLength={100} value={name} onChange={event => setName(event.target.value)} className="block h-9 w-full rounded-md border bg-background px-3" /></label>
        <fieldset className="min-w-0"><legend className="mb-2 text-sm font-medium">Agents · {memberIds.length} selected</legend>
          <input aria-label="Search agents" placeholder="Search agents" value={agentSearch} onChange={event => setAgentSearch(event.target.value)} className="mb-3 h-9 w-full rounded-md border bg-background px-3 text-sm" />
          <div className="grid max-h-[40vh] grid-cols-3 gap-2 overflow-y-auto p-1 sm:grid-cols-4">
            {agents.filter(agent => agent.name.toLowerCase().includes(agentSearch.toLowerCase())).map(agent => {
              const checked = memberIds.includes(agent.id)
              return <button type="button" key={agent.id} aria-label={agent.name} aria-pressed={checked} onClick={() => setMemberIds(ids => checked ? ids.filter(id => id !== agent.id) : [...ids, agent.id])} className={`relative flex min-w-0 flex-col items-center gap-2 rounded-lg border p-3 hover:bg-accent ${checked ? 'border-primary bg-accent ring-1 ring-primary' : ''}`}>
                {checked && <Check className="absolute right-1 top-1 h-3 w-3 text-primary" />}<AgentAvatar avatar={agent.avatar} className="h-10 w-10" /><span className="w-full truncate text-center text-xs font-medium">{agent.name}</span>
              </button>
            })}
          </div>
          {!agents.length && <p className="text-sm text-muted-foreground">Create agents on the Agents page first.</p>}
        </fieldset>
        {createError && <p role="alert" className="text-sm text-destructive">{createError}</p>}
        <DialogFooter><Button variant="outline" disabled={saving} onClick={() => setCreating(false)}>Cancel</Button><Button disabled={saving || !name.trim() || !memberIds.length || memberIds.length > 50} onClick={() => void create()}>{saving ? 'Creating…' : 'Create team chat'}</Button></DialogFooter>
      </DialogContent>
    </Dialog>
  </section>
}
