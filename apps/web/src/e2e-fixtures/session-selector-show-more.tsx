import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { AgentChatList } from '@/components/chat/agent-chat-list'
import { SessionSelector } from '@/components/chat/session-selector'
import { ConfirmDialogProvider, useConfirmDialog } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import { useProjects, type ProjectRecord, type ProjectSession } from '@/hooks/useProjects'
import { useRecentChats } from '@/hooks/useRecentChats'
import { useUICommands } from '@/hooks/useUICommands'
import '@/index.css'

const sessions = (prefix: string, projectId: string | null): ProjectSession[] => [2, 1, 3].map((index) => {
  const lastActiveAt = new Date(Date.UTC(2026, 6, 4 - index)).toISOString()
  return {
    id: `${prefix}-${index}`,
    projectId,
    name: `${prefix} ${index}`,
    projectPath: null,
    status: 'active',
    createdAt: new Date(Date.UTC(2026, 6, 3 - index)).toISOString(),
    lastActiveAt,
    viewedAt: lastActiveAt,
    metadata: null,
  }
})

const fixtureOptions = new URLSearchParams(window.location.search)

function fork(parent: ProjectSession, id: string, kind: 'manual' | 'background-command'): ProjectSession {
  const label = kind === 'manual' ? 'Fork' : 'Background terminal'
  const lastActiveAt = new Date().toISOString()
  return {
    ...parent,
    id,
    name: `${label} · ${parent.name}`,
    lastActiveAt,
    viewedAt: lastActiveAt,
    metadata: JSON.stringify({ branch: { kind, parentSessionId: parent.id } }),
  }
}

const personalSessions = sessions('Personal chat', null)

const project = (name: number | string, lastActiveAt: string): ProjectRecord => ({
  id: `project-${name}`,
  title: `Project ${name}`,
  rootPath: `/work/project-${name}`,
  nodeId: 'gateway',
  parentId: null,
  kind: 'workspace',
  instructions: null,
  description: null,
  color: null,
  status: 'active',
  createdAt: '2026-01-01T00:00:00.000Z',
  lastActiveAt,
  metadata: null,
  sessions: name === 1 ? sessions('Project chat', 'project-1') : [],
})

// Project 1 is the most recently active, project 12 the least.
const gatewayProjects = Array.from({ length: 12 }, (_, index) => project(index + 1, new Date(Date.UTC(2026, 5, 30 - index)).toISOString()))

if (fixtureOptions.has('longHistory')) {
  const history = (kind: 'Project' | 'Personal', projectId: string | null): ProjectSession[] =>
    Array.from({ length: 240 }, (_, index) => {
      const at = new Date(Date.UTC(2026, 6, 1, 0, -index)).toISOString()
      return {
        id: `${kind.toLowerCase()}-history-${index + 1}`,
        projectId,
        name: `${kind} history chat ${index + 1}`,
        projectPath: null,
        status: 'active',
        createdAt: at,
        lastActiveAt: at,
        viewedAt: at,
        metadata: null,
      }
    })
  gatewayProjects[0].sessions = history('Project', 'project-1')
  personalSessions.splice(0, personalSessions.length, ...history('Personal', null))
}

const recentAgent = { id: 'release-agent', name: 'Release assistant', avatar: 'Nova', chatSessionId: 'release-chat', providerId: 'codex', model: 'gpt-6.2-sol' }
const agentChat = {
  ...sessions('Chat with Release assistant', null)[0],
  id: recentAgent.chatSessionId,
  lastActiveAt: '2026-07-06T00:00:00.000Z',
  metadata: JSON.stringify({ chat: { provider: 'opencode', model: 'previous-model' } }),
}
if (fixtureOptions.has('recent') || fixtureOptions.has('recentRunning')) {
  const [outside] = sessions('Outside visible projects', 'project-12')
  gatewayProjects[11].sessions = [{ ...outside, lastActiveAt: '2026-07-07T00:00:00.000Z' }]
  personalSessions.push(agentChat)
}

export function touchGatewayProject(projectId: string, lastActiveAt: string) {
  const project = gatewayProjects.find((entry) => entry.id === projectId)!
  project.lastActiveAt = lastActiveAt
  return { projectId, lastActiveAt }
}

let heldProjectIndex: { ready: () => void; release: Promise<void> } | undefined
let releaseProjectIndex: () => void

export function holdNextProjectIndex() {
  const release = new Promise<void>((resolve) => { releaseProjectIndex = resolve })
  return new Promise<void>((ready) => { heldProjectIndex = { ready, release } })
}

export function releaseHeldProjectIndex() {
  releaseProjectIndex()
}

export function renameProjectChat(id: string, name: string) {
  const chat = gatewayProjects[0].sessions.find((session) => session.id === id)!
  chat.name = name
  return chat
}

if (fixtureOptions.has('unread')) gatewayProjects[0].sessions[1].viewedAt = null
if (fixtureOptions.has('readActions')) personalSessions[1].viewedAt = null

if (fixtureOptions.has('status')) {
  const sample = gatewayProjects[0]
  sample.title = 'Jait'
  sample.rootPath = '/home/jakob/jait'
  sample.description = 'Local-first agent workspace'
  sample.sessions[0].name = 'Review chat sidebar navigation'
  sample.sessions[1].name = 'Reconnect after an interrupted stream'
  sample.sessions[1].metadata = JSON.stringify({ chat: { lastError: 'The connection closed' } })
  sample.sessions[2].name = 'Update project setup docs'
  for (const session of sample.sessions) session.viewedAt = null
  const chatNames = ['Clean up the settings panel', 'Verify the mobile project view', 'Add terminal test coverage']
  sample.sessions.push(...Array.from({ length: 42 }, (_, index): ProjectSession => ({
    ...sample.sessions[2],
    id: `earlier-${index}`,
    name: index === 41 ? 'Prepare release notes' : chatNames[index] ?? `Project maintenance ${index + 1}`,
    createdAt: new Date(Date.UTC(2026, 5, 27 - index)).toISOString(),
    lastActiveAt: new Date(Date.UTC(2026, 5, 28 - index)).toISOString(),
  })))
}

if (fixtureOptions.has('reactivated')) {
  const at = new Date(Date.now() - 60_000).toISOString()
  for (const chats of [gatewayProjects[0].sessions, personalSessions]) {
    const oldest = chats.find(chat => chat.id.endsWith('-3'))!
    oldest.lastActiveAt = oldest.viewedAt = at
    if (oldest.projectId) oldest.name = 'Assess Rust Gateway Readiness'
  }
}

if (fixtureOptions.has('sidebarMetadata')) {
  const [recent, older] = personalSessions
  recent.lastActiveAt = new Date(Date.now() - 3 * 60_000).toISOString()
  recent.metadata = JSON.stringify({ chat: { provider: 'codex' } })
  older.metadata = JSON.stringify({ chat: { provider: 'claude-code' } })
  gatewayProjects[0].sessions[0].metadata = JSON.stringify({ chat: { provider: 'jait' } })
}

if (fixtureOptions.has('runningFirst')) {
  const sample = gatewayProjects[0]
  sample.title = 'Jait'
  for (const chats of [sample.sessions, personalSessions]) {
    const [newerRun, readChat, olderRun] = chats
    newerRun.name = 'Verify the chat sidebar'
    olderRun.name = 'Run the browser checks'
    olderRun.lastActiveAt = '2026-07-05T00:00:00.000Z'
    olderRun.viewedAt = olderRun.lastActiveAt
    olderRun.metadata = JSON.stringify({ branch: { kind: 'manual', parentSessionId: readChat.id } })
    readChat.name = 'Review the latest reply'
  }
}

if (fixtureOptions.has('switch')) {
  // A long chat list in Project 1 and a short one in Project 5, so opening
  // either project closes the other's chats above or below it.
  for (const [index, count] of [[0, 10], [4, 3]] as const) {
    const owner = gatewayProjects[index]!
    owner.sessions = Array.from({ length: count }, (_, chat): ProjectSession => {
      const at = new Date(Date.UTC(2026, 6, 1, 12 - chat)).toISOString()
      return { id: `${owner.id}-chat-${chat + 1}`, projectId: owner.id, name: `${owner.title} chat ${chat + 1}`, projectPath: null, status: 'active', createdAt: at, lastActiveAt: at, viewedAt: at, metadata: null }
    })
  }
}

if (fixtureOptions.has('folders')) {
  Object.assign(gatewayProjects[0], { kind: 'folder', rootPath: null })
  gatewayProjects[1].parentId = gatewayProjects[0].id
}

if (fixtureOptions.has('forks')) {
  const personalParent = personalSessions.find((session) => session.id === 'Personal chat-3')!
  personalParent.name = 'Release notes'
  personalSessions.push(fork(personalParent, 'manual-fork', 'manual'))

  const projectSessions = gatewayProjects[0]!.sessions
  const projectParent = projectSessions.find((session) => session.id === 'Project chat-3')!
  projectParent.name = 'Rust migration'
  const watcher = fork(projectParent, 'terminal-fork', 'background-command')
  projectSessions.push(watcher, { ...fork(watcher, 'watcher-fork', 'manual'), name: 'Build review' })
  if (fixtureOptions.has('crossProjectFork')) {
    const destination = gatewayProjects[1]
    const movedFork = fork(projectParent, 'moved-fork', 'manual')
    destination.sessions.push({ ...movedFork, projectId: destination.id })
  }
}


// Stands in for the gateway: `GET /api/projects?limit=N` returns the N most
// recently active projects, newest first, and whether older ones remain.
window.fetch = async (input, init) => {
  const url = new URL(String(input), window.location.href)
  let data: unknown = {}
  if (url.pathname.endsWith('/api/projects')) {
    const limit = Number(url.searchParams.get('limit')) || gatewayProjects.length
    const byActivity = [...gatewayProjects].sort((a, b) => b.lastActiveAt.localeCompare(a.lastActiveAt))
    data = { projects: byActivity.slice(0, limit), hasMore: byActivity.length > limit }
    if (heldProjectIndex) {
      const { ready, release } = heldProjectIndex
      heldProjectIndex = undefined
      const body = JSON.stringify(data)
      ready()
      await release
      return new Response(body, { status: 200, headers: { 'Content-Type': 'application/json' } })
    }
  } else if (url.pathname.endsWith('/api/sessions')) {
    const limit = Number(url.searchParams.get('limit'))
    const chats = [...personalSessions, ...gatewayProjects.flatMap(project => project.sessions)]
    data = { sessions: limit ? chats.sort((a, b) => b.lastActiveAt.localeCompare(a.lastActiveAt)).slice(0, limit) : personalSessions }
  } else if (url.pathname.endsWith('/viewed') && init?.method === 'POST') {
    const sessionId = decodeURIComponent(url.pathname.split('/').at(-2)!)
    const session = personalSessions.find((chat) => chat.id === sessionId)
      ?? gatewayProjects.flatMap((project) => project.sessions).find((chat) => chat.id === sessionId)
    if (!session) return new Response(null, { status: 404 })
    session.viewedAt = JSON.parse(String(init.body)).lastActiveAt
    data = { session }
  } else if (url.pathname.startsWith('/api/sessions/')) {
    const sessionId = decodeURIComponent(url.pathname.slice('/api/sessions/'.length))
    data = personalSessions.find((session) => session.id === sessionId)
    if (!data) return new Response(null, { status: 404 })
  } else if (url.pathname.endsWith('/api/projects/last-active')) {
    data = { project: null, session: personalSessions[0] }
  }
  return new Response(JSON.stringify(data), { status: 200, headers: { 'Content-Type': 'application/json' } })
}

function Harness() {
  const confirm = useConfirmDialog()
  const [olderRunFinished, setOlderRunFinished] = useState(false)
  const [waitingCount, setWaitingCount] = useState(0)
  const [personalDraft, setPersonalDraft] = useState(false)
  const streamingSessionIds = fixtureOptions.has('runningFirst')
    ? new Set(['Personal chat-2', 'Project chat-2', ...(!olderRunFinished ? ['Personal chat-3', 'Project chat-3'] : [])])
    : fixtureOptions.has('status') ? new Set(['Project chat-2']) : undefined
  const liveToken = fixtureOptions.has('live') ? `fixture.${btoa(JSON.stringify({ sub: 'sidebar-fixture' }))}.fixture` : null
  const state = useProjects(liveToken ?? 'fixture')
  const recent = fixtureOptions.has('recent') || fixtureOptions.has('recentRunning')
  const recentSessions = useRecentChats(recent ? 'fixture' : null, 0, state.activeSessionId, state.projects, state.personalSessions)
  useUICommands({
    token: liveToken,
    listeners: {},
    onConnectionStateChange: ({ connected }) => { if (connected) void state.fetchProjects() },
    onThreadEvent: state.handleProjectEvent,
  })
  return <TooltipProvider>
    <main className="flex h-dvh gap-4 bg-background p-4 text-foreground">
      <aside aria-label="Projects and chats" className="h-full w-72 shrink-0 overflow-hidden rounded-md border">
        <SessionSelector
          projects={state.projects}
          personalSessions={recent ? state.personalSessions.filter(session => session.id !== recentAgent.chatSessionId) : state.personalSessions}
          recentChats={recentSessions.map(entry => ({ session: entry.session, agent: entry.session.id === recentAgent.chatSessionId ? { ...recentAgent, running: fixtureOptions.has('recentRunning') } : undefined }))}
          onSelectRecentAgent={() => state.switchSession(null, recentAgent.chatSessionId)}
          activeProjectId={state.activeProjectId}
          activeSessionId={state.activeSessionId}
          loading={state.loading}
          hasMoreProjects={state.hasMoreProjects}
          showFewerProjects={state.projects.length > state.projectListLimit}
          isMobile={fixtureOptions.has('touch')}
          streamingSessionIds={streamingSessionIds}
          approvalSessionIds={new Set(['earlier-0', 'earlier-1'].slice(0, waitingCount))}
          onNewChatInProject={fixtureOptions.has('status') ? () => {} : undefined}
          onNewPersonalSession={fixtureOptions.has('preview') ? () => setPersonalDraft(true) : undefined}
          renderAgentChats={fixtureOptions.has('sections') ? (query) => (
            <AgentChatList
              agents={[recentAgent]}
              sessions={fixtureOptions.has('sidebarMetadata') ? new Map([[agentChat.id, {
                ...agentChat, preview: null, lastActiveAt: new Date(Date.now() - 2 * 60_000).toISOString(),
              }]]) : new Map()}
              rooms={[]}
              query={query}
              isMobile={fixtureOptions.has('touch')}
              activeRoomId={null}
              onSelectAgent={() => {}}
              onSelectRoom={() => {}}
            />
          ) : undefined}
          onMarkSessionRead={fixtureOptions.has('readActions') ? state.markSessionViewed : undefined}
          onMarkProjectRead={fixtureOptions.has('readActions') ? state.markProjectViewed : undefined}
          onSelectProjectSession={state.switchSession}
          onSelectPersonalSession={(sessionId) => state.switchSession(null, sessionId)}
          onArchiveSession={fixtureOptions.has('archive') ? (sessionId) => {
            const session = state.personalSessions.find(candidate => candidate.id === sessionId)
            void confirm({
              title: 'Archive chat',
              description: `Are you sure you want to archive "${session?.name}"?`,
              confirmLabel: 'Archive',
              variant: 'destructive',
            })
          } : undefined}
          onCreateProject={() => {}}
          onRemoveProject={() => {}}
          onChangeDirectory={() => {}}
          onShowMore={state.showMoreProjects}
          onShowFewer={state.showFewerProjects}
        />
      </aside>
      {personalDraft && <p role="status" className="sr-only">Personal chat draft</p>}
      {fixtureOptions.has('status') && !fixtureOptions.has('preview') && <button
        className="h-8 shrink-0 self-start rounded-md border px-3 text-sm"
        onClick={() => setWaitingCount(count => (count + 1) % 3)}
      >Change waiting count</button>}
      {/* Stands in for another chat pane taking focus, which selects its chat
          without touching the sidebar. */}
      {fixtureOptions.has('switch') && <div className="flex shrink-0 flex-col items-start gap-2">
        {([['Project 1', 'project-1-chat-4'], ['Project 5', 'project-5-chat-2']] as const).map(([title, sessionId]) => <button
          key={sessionId}
          className="h-8 rounded-md border px-3 text-sm"
          onClick={() => state.switchSession(sessionId.slice(0, sessionId.indexOf('-chat-')), sessionId)}
        >Focus the {title} pane</button>)}
      </div>}
      {fixtureOptions.has('runningFirst') && <div>
        <button onClick={() => {
          for (const sessions of [gatewayProjects[0].sessions, personalSessions]) {
            const olderRun = sessions.find((session) => session.id.endsWith('chat-3'))!
            olderRun.lastActiveAt = '2026-07-06T00:00:00.000Z'
          }
          void state.fetchProjects().then(() => setOlderRunFinished(true))
        }}>Finish older run</button>
        <button onClick={() => {
          const chat = [...state.personalSessions, ...state.projects.flatMap((project) => project.sessions)]
            .find((session) => session.id === state.activeSessionId)
          if (chat) void state.markSessionViewed(chat.id, chat.lastActiveAt)
        }}>View latest reply</button>
      </div>}
      {!fixtureOptions.has('live') && !fixtureOptions.has('preview') && <button
        className="h-8 shrink-0 self-start rounded-md border px-3 text-sm"
        onClick={() => {
          // A project created after the user arranged the list is the newest one.
          gatewayProjects.push(project('new', '2030-01-01T00:00:00.000Z'))
          void state.fetchProjects()
        }}
      >
        Add newest project
      </button>}
    </main>
  </TooltipProvider>
}
createRoot(document.getElementById('root')!).render(<ConfirmDialogProvider><Harness /></ConfirmDialogProvider>)
