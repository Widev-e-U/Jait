import { createRoot } from 'react-dom/client'
import { TeamActivity } from '@/components/chat/team-activity'
import { useTeamActivity } from '@/hooks/useTeamActivity'
import type { TeamActivityMember, TeamActivityThread } from '@/lib/team-activity'
import '@/index.css'

const members: TeamActivityMember[] = [
  { id: 'nova', name: 'Nova', avatar: 'Nova' },
  { id: 'pixel', name: 'Pixel', avatar: 'Pixel' },
  { id: 'atlas', name: 'Atlas', avatar: 'Atlas' },
]
const threads: TeamActivityThread[] = [
  { id: 'review', title: 'Review the patch', status: 'running', personaAgentId: 'nova', updatedAt: '2026-01-01', prUrl: null },
  { id: 'tests', title: 'Run the tests', status: 'running', personaAgentId: 'pixel', updatedAt: '2026-01-01', prUrl: null },
  { id: 'docs', title: 'Update the guide', status: 'idle', personaAgentId: 'atlas', updatedAt: '2026-01-01', prUrl: null },
]

function Fixture() {
  const entries = useTeamActivity(true, threads, members)
  return (
    <main className="flex min-h-dvh flex-col justify-between p-3">
      <header className="flex justify-end"><TeamActivity entries={entries} members={members} /></header>
      <input aria-label="Message" className="rounded border p-2" />
    </main>
  )
}

createRoot(document.getElementById('root')!).render(<Fixture />)
