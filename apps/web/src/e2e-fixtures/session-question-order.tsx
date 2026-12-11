import { createRoot } from 'react-dom/client'
import { SessionSelector } from '@/components/chat/session-selector'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { ProjectRecord, ProjectSession } from '@/hooks/useProjects'
import '@/index.css'

// Sample data for the ordering check: while a chat runs, chats that stopped to
// ask the user a question belong directly below it, ahead of unread and idle chats.
function chat(
  id: string,
  projectId: string | null,
  name: string,
  day: number,
  viewed = true,
): ProjectSession {
  const at = new Date(Date.UTC(2026, 6, day, 12)).toISOString()
  return {
    id,
    projectId,
    name,
    projectPath: null,
    status: 'active',
    createdAt: at,
    lastActiveAt: at,
    viewedAt: viewed ? at : null,
    metadata: null,
  }
}

const projectSessions = [
  chat('session-1', 'project-1', 'Sort question chats into the sidebar', 8),
  chat('session-2', 'project-1', 'Tidy the settings panel', 7),
  chat('session-3', 'project-1', 'Reconnect after an interrupted stream', 6, false),
  chat('session-4', 'project-1', 'Add terminal test coverage', 5),
  chat('session-5', 'project-1', 'Verify the mobile project view', 4),
  chat('session-6', 'project-1', 'Prepare release notes', 3),
]

const projects: ProjectRecord[] = [{
  id: 'project-1',
  title: 'Jait',
  rootPath: '/home/jakob/jait',
  nodeId: 'gateway',
  parentId: null,
  kind: 'workspace',
  instructions: null,
  description: 'Local-first agent workspace',
  color: null,
  status: 'active',
  createdAt: '2026-01-01T00:00:00.000Z',
  lastActiveAt: projectSessions[0]!.lastActiveAt,
  metadata: null,
  sessions: projectSessions,
}]

const personalSessions = [
  chat('personal-1', null, 'Notes on the sorting change', 8),
  chat('personal-2', null, 'Plan the release checklist', 6),
  chat('personal-3', null, 'Draft the meeting agenda', 2, false),
]

createRoot(document.getElementById('root')!).render(
  <TooltipProvider>
    <main className="flex h-dvh gap-4 bg-background p-4 text-foreground">
      <aside aria-label="Projects and chats" className="h-full w-72 shrink-0 overflow-hidden rounded-md border">
        <SessionSelector
          projects={projects}
          personalSessions={personalSessions}
          activeProjectId="project-1"
          activeSessionId="session-1"
          streamingSessionIds={new Set(['session-1'])}
          questionSessionIds={new Set(['session-5', 'personal-2'])}
          onCreateProject={() => {}}
          onRemoveProject={() => {}}
          onChangeDirectory={() => {}}
        />
      </aside>
    </main>
  </TooltipProvider>,
)
