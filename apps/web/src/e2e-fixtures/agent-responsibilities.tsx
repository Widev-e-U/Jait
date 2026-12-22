import { createRoot } from 'react-dom/client'
import { Responsibilities } from '@/components/manager/responsibilities'
import type { PersonaAgentDraft } from '@/lib/persona-agents'
import '@/index.css'

const lead: PersonaAgentDraft = {
  id: 'lead', name: 'Avery', providerId: 'jait', avatar: 'Nova', persona: 'Prepare briefs',
  skillIds: [], repositoryIds: [], allowedTools: [], notificationChannels: [], notificationEvents: [],
  schedule: { kind: 'adaptive', rules: '' }, paused: false, updatedAt: '2026-01-01',
}
const peer = { ...lead, id: 'peer', name: 'Sam', reportsToId: lead.id }
const mount = document.createElement('div')
document.body.replaceChildren(mount)
createRoot(mount).render(<main className="mx-auto max-w-lg p-4">
  <Responsibilities agent={lead} agents={[lead, peer]} openThread={() => {}} />
</main>)
