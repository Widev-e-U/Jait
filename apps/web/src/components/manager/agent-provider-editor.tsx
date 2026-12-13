import { useRef, useState } from 'react'
import type { ProviderId } from '@jait/shared'
import { ProviderModelSelector } from '@/components/chat/provider-model-selector'
import type { PersonaAgentDraft } from '@/lib/persona-agents'

export function AgentProviderEditor({ agent, onSave, compact = false }: {
  compact?: boolean
  agent: PersonaAgentDraft
  onSave: (provider: string, model: string | null) => Promise<void>
}) {
  const saving = useRef(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  // Picking a provider only changes the pending selection shown in the
  // picker (so its model list can load for that provider); nothing is saved
  // until a model is chosen, so a provider pick never triggers the save /
  // "Saving…" cycle on its own.
  const [pending, setPending] = useState<{ agentId: string; providerId: ProviderId } | null>(null)
  const pendingProvider = pending?.agentId === agent.id && pending.providerId !== agent.providerId
    ? pending.providerId
    : null
  const save = async (provider: string, model: string | null) => {
    if (saving.current || (provider === agent.providerId && model === (agent.model ?? null))) return
    saving.current = true
    setBusy(true); setError('')
    try {
      await onSave(provider, model)
      setPending((current) => (current?.agentId === agent.id ? null : current))
    }
    catch (error) { setError(error instanceof Error ? error.message : 'Could not save provider') }
    finally { saving.current = false; setBusy(false) }
  }
  return <div className="min-w-0" aria-label={`Provider for ${agent.name}`}>
    <div className="flex items-center gap-1">
      <ProviderModelSelector compact={compact} className="min-w-0" provider={(pendingProvider ?? agent.providerId) as ProviderId} model={pendingProvider ? null : (agent.model ?? null)}
        triggerLabel={`Change provider and model for ${agent.name}`} reconcileSelection={false}
        separateEffortControl reasoningEffort={null} disabled={busy}
        onProviderChange={(value) => setPending(value === agent.providerId ? null : { agentId: agent.id, providerId: value })}
        onModelChange={(value) => { void save(pendingProvider ?? agent.providerId, value) }} />
    </div>
    {busy && <span role="status" className="text-xs text-muted-foreground">Saving…</span>}
    {error && <p role="alert" className="mt-1 max-w-64 text-xs text-destructive">{error}</p>}
  </div>
}
