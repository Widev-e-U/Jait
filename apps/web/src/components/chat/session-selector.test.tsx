import { renderToStaticMarkup } from 'react-dom/server'
import type { ComponentProps } from 'react'
import { describe, expect, it } from 'vitest'
import { getSessionContextMenuPosition, moveSidebarItem, orderSidebarItems, orderSidebarProjects, SessionSelector as SessionSelectorBase, sortSessionsByActivity } from './session-selector'
import { TooltipProvider } from '@/components/ui/tooltip'
import { updateStreams } from '@/hooks/useSessionStreaming'
import type { ProjectRecord } from '@/hooks/useProjects'

// The selector relies on the app-level TooltipProvider (see App.tsx); mirror that here.
function SessionSelector(props: ComponentProps<typeof SessionSelectorBase>) {
  return (
    <TooltipProvider>
      <SessionSelectorBase {...props} />
    </TooltipProvider>
  )
}

function createProject(overrides: Partial<ProjectRecord> = {}): ProjectRecord {
  return {
    id: 'project-1',
    title: 'Jait',
    rootPath: '/workspace/jait',
    nodeId: 'gateway',
    status: 'active',
    createdAt: '2026-07-01T00:00:00.000Z',
    lastActiveAt: '2026-07-06T00:00:00.000Z',
    metadata: null,
    parentId: null,
    kind: 'workspace',
    instructions: null,
    description: null,
    color: null,
    sessions: Array.from({ length: 6 }, (_, index) => ({
      id: `session-${index + 1}`,
      projectId: 'project-1',
      name: `Chat ${index + 1}`,
      projectPath: '/workspace/jait',
      status: 'active' as const,
      createdAt: `2026-07-0${6 - index}T00:00:00.000Z`,
      lastActiveAt: `2026-07-0${6 - index}T00:00:00.000Z`,
      viewedAt: null,
      metadata: null,
    })),
    ...overrides,
  }
}

describe('SessionSelector', () => {
  it('shows a starting chat while another chat is selected before the socket confirms it', () => {
    const pending = updateStreams(new Map(), { type: 'start', id: 'session-5', request: Symbol() })
    const streams = updateStreams(pending, { type: 'snapshot', ids: [] })
    const markup = renderToStaticMarkup(
      <SessionSelector projects={[createProject()]} activeProjectId="project-1" activeSessionId="session-1"
        streamingSessionIds={new Set(streams.keys())}
        onCreateProject={() => {}} onRemoveProject={() => {}} onChangeDirectory={() => {}} />,
    )
    const rows = markup.split('data-dnd-key="session:')
    expect(rows[1]).toMatch(/^session-5"/)
    expect(rows[1]).toContain('animate-spin')
    expect(rows[2]).not.toContain('animate-spin')
  })

  it('marks approval on the project and in personal chats', () => {
    const markup = renderToStaticMarkup(
      <SessionSelector projects={[createProject()]} activeProjectId={null}
        personalSessions={[{ ...createProject().sessions[0], id: 'personal', projectId: null }]}
        approvalSessionIds={new Set(['session-1', 'personal'])}
        streamingSessionIds={new Set(['session-1'])}
        onCreateProject={() => {}}
        onRemoveProject={() => {}} onChangeDirectory={() => {}} />
    )
    expect(markup).toContain('aria-label="Chat waiting for approval"')
    expect(markup.match(/aria-label="Waiting for approval"/g)).toHaveLength(1)
    // The approval chat counts as waiting for the user, not as running or unread.
    expect(markup).toContain('aria-label="Waiting chats: 1"')
    expect(markup).not.toMatch(/aria-label="(?:Running|Unread|Error) chats: 0"/)
  })

  it('counts chats with a question or a waiting loop as waiting for the user', () => {
    const project = createProject()
    project.sessions[1].metadata = JSON.stringify({ loop: {
      id: 'goal', goal: 'Fix it', criteria: ['Pass'], status: 'waiting', iteration: 1, revision: 2,
      checkedIteration: 0, summary: '', nextMessage: '', evidence: [], updatedAt: '2026-07-06T00:00:01.000Z',
    } })
    const markup = renderToStaticMarkup(
      <SessionSelector projects={[project]} activeProjectId={null}
        questionSessionIds={new Set(['session-1'])}
        onCreateProject={() => {}} onRemoveProject={() => {}} onChangeDirectory={() => {}} />
    )
    expect(markup).toContain('aria-label="Waiting chats: 2"')
  })

  it('counts only unread replies alongside running and failed chats', () => {
    const project = createProject()
    project.sessions[1].metadata = JSON.stringify({ chat: { lastError: 'The last reply failed' } })
    project.sessions[2].lastActiveAt = '2026-07-07T00:00:00.000Z'
    const markup = renderToStaticMarkup(
      <SessionSelector
        projects={[project]}
        activeProjectId={null}
        streamingSessionIds={new Set(['session-1'])}
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />,
    )
    expect(markup).toContain('aria-label="Running chats: 1"')
    expect(markup).toContain('aria-label="Error chats: 1"')
    expect(markup).toContain('aria-label="Unread chats: 1"')
    expect(markup).not.toContain('Finished chats:')
    expect(markup).not.toContain('data-dnd-key="session:')
  })

  it('sorts the chat waiting on a question above the running chat', () => {
    const markup = renderToStaticMarkup(
      <SessionSelector
        projects={[createProject()]}
        activeProjectId="project-1"
        streamingSessionIds={new Set(['session-1'])}
        questionSessionIds={new Set(['session-5'])}
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />,
    )

    const order = [...markup.matchAll(/data-dnd-key="session:([^"]+)"/g)].map((match) => match[1])
    expect(order.slice(0, 2)).toEqual(['session-5', 'session-1'])
    // Everything else keeps the last-activity order.
    expect(order).toEqual(['session-5', 'session-1', 'session-2', 'session-3', 'session-4', 'session-6'])
  })

  it('orders every chat group by last activity within the requested priority', () => {
    const at = (day: number) => `2026-01-${String(day).padStart(2, '0')}T00:00:00.000Z`
    type SessionOverrides = Partial<ProjectRecord['sessions'][number]>
    const chat = (id: string, createdAt: string, lastActiveAt: string, overrides: SessionOverrides = {}) => ({
      ...createProject().sessions[0]!,
      id,
      createdAt,
      lastActiveAt,
      viewedAt: lastActiveAt,
      ...overrides,
    })
    // Creation order is the reverse of activity order within every pair.
    const oldChat = (id: string, overrides: SessionOverrides = {}) => chat(id, at(5), at(6), overrides)
    const newChat = (id: string, overrides: SessionOverrides = {}) => chat(id, at(1), at(10), overrides)
    const error = JSON.stringify({ chat: { lastError: 'The last reply failed' } })
    const project = createProject({ sessions: [
      oldChat('read-old'),
      oldChat('running-old'),
      oldChat('waiting-old'),
      oldChat('unread-old', { viewedAt: at(1) }),
      oldChat('error-old', { metadata: error }),
      newChat('read-new'),
      newChat('running-new'),
      newChat('waiting-new'),
      newChat('unread-new', { viewedAt: at(1) }),
      newChat('error-new', { metadata: error }),
    ] })
    const markup = renderToStaticMarkup(
      <SessionSelector
        projects={[project]}
        activeProjectId="project-1"
        streamingSessionIds={new Set(['running-old', 'running-new'])}
        questionSessionIds={new Set(['waiting-old'])}
        approvalSessionIds={new Set(['waiting-new'])}
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />,
    )

    const order = [...markup.matchAll(/data-dnd-key="session:([^"]+)"/g)].map((match) => match[1])
    expect(order).toEqual([
      'waiting-new', 'waiting-old',
      'unread-new', 'unread-old',
      'running-new', 'running-old',
      'error-new', 'error-old',
      'read-new', 'read-old',
    ])
  })

  it('renders projects and root chats in one combined list', () => {
    const markup = renderToStaticMarkup(
      <SessionSelector
        projects={[createProject({ sessions: [] })]}
        personalSessions={[{
          id: 'personal-1',
          projectId: null,
          name: 'Root chat',
          projectPath: null,
          status: 'active',
          createdAt: '2026-07-01T00:00:00.000Z',
          lastActiveAt: '2026-07-06T00:00:00.000Z',
          viewedAt: null,
          metadata: null,
        },]}
        activeProjectId={null}
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />,
    )

    expect(markup).toContain('Projects')
    expect(markup).toContain('Jait')
    expect(markup).toContain('Root chat')
    // The "Chats" header doubles as the drop target for moving a
    // chat back to the top level, so it is always present.
    expect(markup).toContain('Chats')
  })

  it('shows only project content in the projects view', () => {
    const markup = renderToStaticMarkup(
      <SessionSelector
        view="projects"
        projects={[createProject({ title: 'Workspace-only', sessions: [] })]}
        personalSessions={[
          {
            id: 'personal-only',
            projectId: null,
            name: 'Personal-only',
            projectPath: null,
            status: 'active',
            createdAt: '2026-07-01T00:00:00.000Z',
            lastActiveAt: '2026-07-06T00:00:00.000Z',
            viewedAt: null,
            metadata: null,
          },
        ]}
        activeProjectId={null}
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />,
    )

    expect(markup).toContain('aria-label="Search projects"')
    expect(markup).toContain('Workspace-only')
    expect(markup).not.toContain('Personal-only')
  })

  it('shows only personal content in the chats view', () => {
    const markup = renderToStaticMarkup(
      <SessionSelector
        view="chats"
        projects={[createProject({ title: 'Workspace-only', sessions: [] })]}
        personalSessions={[
          {
            id: 'personal-only',
            projectId: null,
            name: 'Personal-only',
            projectPath: null,
            status: 'active',
            createdAt: '2026-07-01T00:00:00.000Z',
            lastActiveAt: '2026-07-06T00:00:00.000Z',
            viewedAt: null,
            metadata: null,
          },
        ]}
        activeProjectId={null}
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />,
    )

    expect(markup).toContain('aria-label="Search personal chats"')
    expect(markup).toContain('Personal-only')
    expect(markup).not.toContain('Workspace-only')
  })

  it('marks projects whose folder path is missing', () => {
    const markup = renderToStaticMarkup(
      <SessionSelector
        projects={[createProject({ rootPathStatus: 'missing' })]}
        activeProjectId={null}
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />
    )

    expect(markup).toContain('Path not found')
    expect(markup).toContain('/workspace/jait')
  })

  it('shows twenty recent personal chats and offers to reveal older ones', () => {
    const personalSessions = Array.from({ length: 21 }, (_, index) => ({
      id: `personal-${index + 1}`,
      projectId: null,
      name: `Personal ${index + 1}`,
      projectPath: null,
      status: 'active' as const,
      createdAt: `2026-07-${String(26 - index).padStart(2, '0')}T00:00:00.000Z`,
      lastActiveAt: `2026-07-${String(26 - index).padStart(2, '0')}T00:00:00.000Z`,
      viewedAt: null,
      metadata: null,
    }))
    const markup = renderToStaticMarkup(
      <SessionSelector
        projects={[]}
        personalSessions={personalSessions}
        activeProjectId={null}
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />
    )

    expect(markup).toContain('Personal 1')
    expect(markup).toContain('Personal 20')
    expect(markup).not.toContain('Personal 21')
    expect(markup).toContain('Show older')
  })

  it('renders personal chats with the compact project-chat sizing', () => {
    const markup = renderToStaticMarkup(
      <SessionSelector
        projects={[]}
        personalSessions={[{
          id: 'personal-1',
          projectId: null,
          name: 'Personal chat',
          projectPath: null,
          status: 'active',
          createdAt: '2026-07-01T00:00:00.000Z',
          lastActiveAt: '2026-07-06T00:00:00.000Z',
          viewedAt: null,
          metadata: null,
        },]}
        activeProjectId={null}
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />,
    )

    expect(markup).toContain('h-3.5 w-3.5')
    expect(markup).toContain('truncate text-compact-label font-bold text-foreground')
    expect(markup).not.toContain('h-4 w-4 shrink-0')
    expect(markup).not.toContain('truncate text-sm font-medium')
  })

  it('renders unread project names in bold', () => {
    const project = createProject()
    // Session 1 has new activity; session 2 was viewed after its last activity.
    project.sessions[0].lastActiveAt = '2026-07-06T00:00:01.000Z'
    project.sessions[1].viewedAt = '2026-07-06T00:00:00.500Z' // after its lastActiveAt
    const markup = renderToStaticMarkup(
      <SessionSelector
        projects={[project]}
        activeProjectId={null}
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />
    )
    expect(markup).toContain('truncate text-compact-label font-bold')
  })

  it('only marks the project unread after its running loop stops', () => {
    const project = createProject()
    project.sessions = [project.sessions[0]]
    project.sessions[0].lastActiveAt = '2026-07-06T00:00:01.000Z'
    const metadata = (status: 'running' | 'waiting') => JSON.stringify({ loop: {
      id: 'goal', goal: 'Fix it', criteria: ['Pass'], status, iteration: 1, revision: 2,
      checkedIteration: 0, summary: '', nextMessage: '', evidence: [], updatedAt: '2026-07-06T00:00:01.000Z',
    } })
    const render = () => renderToStaticMarkup(
      <SessionSelector projects={[project]} activeProjectId={null}
        onCreateProject={() => {}} onRemoveProject={() => {}} onChangeDirectory={() => {}} />,
    )
    project.sessions[0].metadata = metadata('running')
    expect(render()).toContain('truncate text-compact-label font-medium" title="Jait">Jait</span>')
    project.sessions[0].metadata = metadata('waiting')
    expect(render()).toContain('truncate text-compact-label font-bold" title="Jait">Jait</span>')
  })

  it('keeps a read active project at normal weight', () => {
    const project = createProject()
    const other = createProject({ id: 'project-2', title: 'Other' })
    // Mark every session as read, including the active one.
    for (const item of [project, other]) item.sessions.forEach((session) => { session.viewedAt = '2026-07-07T00:00:00.000Z' })
    const markup = renderToStaticMarkup(
      <SessionSelector
        projects={[project, other]}
        activeProjectId="project-1"
        activeSessionId="session-1"
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />
    )
    expect(markup).not.toContain('bg-blue-500')
    // The active project opens (bold like any open project); the collapsed
    // read project stays at normal weight.
    expect(markup).toContain('truncate text-compact-label font-medium" title="Other"')
  })

  it('opens the active project so a restored chat is visible after reload', () => {
    const render = (activeProjectId: string | null) => renderToStaticMarkup(
      <SessionSelector
        projects={[createProject(), createProject({ id: 'project-2', title: 'Other' })]}
        activeProjectId={activeProjectId}
        activeSessionId={activeProjectId ? 'session-1' : null}
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />
    )
    const expandedProjects = (markup: string) => (markup.match(/<button[^>]*aria-label="Chats in [^"]*"[^>]*>/g) ?? [])
      .filter(button => button.includes('aria-expanded="true"'))
    expect(expandedProjects(render('project-1'))).toHaveLength(1)
    expect(render('project-1')).toMatch(/aria-label="Chats in Jait"[^>]*aria-expanded="true"|aria-expanded="true"[^>]*aria-label="Chats in Jait"/)
    expect(expandedProjects(render(null))).toHaveLength(0)
  })

  it('keeps project actions visible on mobile alongside the editor state', () => {
    const markup = renderToStaticMarkup(
      <SessionSelector
        projects={[createProject({ editorModeActive: true })]}
        activeProjectId="project-1"
        showEditorModeStatus
        isMobile
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />
    )

    expect(markup).toContain('aria-label="Editor mode active for Jait"')
    expect(markup).not.toContain('aria-label="Toggle editor mode"')
    expect(markup).toContain('aria-label="Project actions"')
    expect(markup).not.toContain('sm:opacity-0')
  })

  it('shows persisted editor mode independently for every project row', () => {
    const markup = renderToStaticMarkup(
      <SessionSelector
        projects={[
          createProject({ id: 'project-1', title: 'Inactive', editorModeActive: false, }),
          createProject({ id: 'project-2', title: 'Active elsewhere', editorModeActive: true, }),
        ]}
        activeProjectId="project-1"
        showEditorModeStatus
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />,
    )

    expect(markup).toContain('aria-label="Editor mode inactive for Inactive"')
    expect(markup).toContain('aria-label="Editor mode active for Active elsewhere"')
  })

  it('omits editor status when the mobile selector does not request it', () => {
    const markup = renderToStaticMarkup(
      <SessionSelector
        projects={[createProject()]}
        activeProjectId="project-1"
        isMobile
        onCreateProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />
    )

    expect(markup).not.toContain('Editor mode active for Jait')
    expect(markup).toContain('aria-label="Project actions"')
  })

  it('keeps the chat context menu inside the viewport', () => {
    expect(getSessionContextMenuPosition(100, 100, 400, 400)).toEqual({ left: 100, top: 100, })
    expect(getSessionContextMenuPosition(390, 390, 400, 400)).toEqual({ left: 136, top: 352, })
    expect(getSessionContextMenuPosition(-10, -10, 400, 400)).toEqual({ left: 8, top: 8, })
  })

  it('lifts a tall move menu further up so its last item stays reachable', () => {
    // A menu listing projects is much taller than the old archive-only one;
    // clamping against the small default would push it off-screen.
    expect(getSessionContextMenuPosition(100, 300, 400, 400, 240)).toEqual({ left: 100, top: 152, })
  })

  it('puts search above the section headers and keeps creation actions in their sections', () => {
    const markup = renderToStaticMarkup(
      <SessionSelector
        projects={[createProject()]}
        activeProjectId="project-1"
        onCreateProject={() => {}}
        onNewPersonalSession={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />
    )

    const searchField = markup.indexOf('type="search"')
    const projectsHeader = markup.indexOf('>Projects<')
    const newProject = markup.indexOf('aria-label="New project"')
    const personalHeader = markup.indexOf('>Personal chats<')
    const newPersonalChat = markup.indexOf('aria-label="New personal chat"')

    expect(searchField).toBeGreaterThan(-1)
    expect(projectsHeader).toBeGreaterThan(searchField)
    expect(markup.slice(searchField, markup.indexOf('role="group" aria-label="Filter chats by status"'))).not.toContain('<button')

    expect(newProject).toBeGreaterThan(projectsHeader)
    expect(personalHeader).toBeGreaterThan(newProject)
    expect(newPersonalChat).toBeGreaterThan(personalHeader)
    expect(markup.match(/aria-label="New personal chat"/g)).toHaveLength(1)
  })

  describe('folder tree', () => {
    function folder(id: string, title: string, overrides: Partial<ProjectRecord> = {}): ProjectRecord {
      return {
        id,
        title,
        rootPath: null,
        nodeId: 'gateway',
        status: 'active',
        createdAt: '2026-07-01T00:00:00.000Z',
        lastActiveAt: '2026-07-06T00:00:00.000Z',
        metadata: null,
        parentId: null,
        kind: 'folder',
        instructions: null,
        description: null,
        color: null,
        sessions: [],
        ...overrides,
      }
    }

    const renderTree = (projects: ProjectRecord[]) => renderToStaticMarkup(
      <SessionSelector
        projects={projects}
        activeProjectId={null}
        onCreateProject={() => {}}
        onCreateFolder={() => {}}
        onEditProject={() => {}}
        onMoveProject={() => {}}
        onRemoveProject={() => {}}
        onChangeDirectory={() => {}}
      />
    )

    it('indents a nested folder below its parent', () => {
      const markup = renderTree([
        folder('root', 'Work'),
        folder('child', 'Client A', { parentId: 'root' })
      ])
      expect(markup).toContain('Work')
      expect(markup).toContain('Client A')
      // Depth 1 → one indent step; the root row stays flush.
      expect(markup).toContain('margin-left:12px')
    })

    it('renders a colour dot for a folder that has one', () => {
      const markup = renderTree([folder('root', 'Work', { color: 'blue' })])
      expect(markup).toContain('#3b82f6')
    })

    it('omits the colour dot when no colour is set', () => {
      const markup = renderTree([folder('root', 'Work')])
      expect(markup).not.toContain('#3b82f6')
    })

    it('marks a folder that carries context so its effect is visible in the tree', () => {
      const markup = renderTree([folder('root', 'Work', { instructions: 'Answer in German.' })])
      expect(markup).toContain('ctx')
    })

    it('shows the description instead of a missing path for folders', () => {
      const markup = renderTree([folder('root', 'Work', { description: 'Job stuff' })])
      expect(markup).toContain('Job stuff')
      // "No folder linked" would read as a defect on something that never has a path.
      expect(markup).not.toContain('No folder linked')
    })

    it('still shows the path for a workspace project', () => {
      const markup = renderTree([createProject()])
      expect(markup).toContain('/workspace/jait')
    })

    it('nests a workspace project under a folder, keeping its path', () => {
      // The "Work / Private" case: a real project with a directory on disk
      // filed under a category folder.
      const markup = renderTree([
        folder('private', 'Private'),
        { ...createProject(), parentId: 'private' }
      ])
      expect(markup).toContain('Private')
      expect(markup).toContain('/workspace/jait')
      expect(markup).toContain('margin-left:12px')
    })

    it("keeps a nested project's chats reachable", () => {
      const markup = renderTree([
        folder('private', 'Private'),
        { ...createProject(), parentId: 'private' }
      ])
      expect(markup).toContain('aria-label="Chats in Jait"')
      expect(markup).toContain('aria-expanded="false"')
    })

    it('gives a folder holding a project a collapse control', () => {
      const markup = renderTree([
        folder('private', 'Private'),
        { ...createProject(), parentId: 'private' }
      ])
      // Without this the branch could never be folded away.
      expect(markup).toContain('Collapse folder')
    })

    it('surfaces an orphaned child at the root rather than hiding it', () => {
      // Parent archived out of the active list — the child must stay reachable.
      const markup = renderTree([folder('child', 'Client A', { parentId: 'archived-parent' })])
      expect(markup).toContain('Client A')
    })
  })
})


it('offers a separate new chat control when the latest chat is open', () => {
  const project = createProject()
  const projectRow = (markup: string) => markup.match(/class="group grid w-full grid-cols-\[auto,minmax\(0,1fr\),auto\][^"]*"/)?.[0] ?? ''
  const render = (onNewChatInProject?: (projectId: string) => void) => renderToStaticMarkup(<SessionSelector
    projects={[project]} activeProjectId="project-1" activeSessionId="session-1"
    onNewChatInProject={onNewChatInProject} onCreateProject={() => {}}
    onRemoveProject={() => {}} onChangeDirectory={() => {}}
  />)
  expect(projectRow(render())).toContain('cursor-pointer')
  expect(render(() => {})).toContain('aria-label="Chats in Jait"')
  expect(render(() => {})).toContain('aria-label="New chat in Jait"')
})

describe('sidebar manual order', () => {
  it('places dragged items before or after the target and preserves the other items', () => {
    expect(moveSidebarItem(['a', 'b', 'c'], 'c', 'a', false)).toEqual(['c', 'a', 'b'])
    expect(moveSidebarItem(['a', 'b', 'c'], 'a', 'c', true)).toEqual(['b', 'c', 'a'])
    expect(moveSidebarItem(['a', 'b'], 'a', 'a', true)).toEqual(['a', 'b'])
  })

  it('keeps saved items in order while placing new items first', () => {
    expect(orderSidebarItems([{ id: 'b' }, { id: 'new' }, { id: 'a' }], ['a', 'b', 'removed']).map((item) => item.id)).toEqual(['new', 'a', 'b'])
  })
})

describe('orderSidebarProjects', () => {
  // The server pages projects newest first, so a longer page only adds older ones at the end.
  const order = (loaded: string[], saved?: string[]) => orderSidebarProjects(loaded.map((id) => ({ id })), saved).map((item) => item.id)

  it('keeps projects revealed by "Show more projects" below the saved order', () => {
    const saved = ['c', 'a', 'b', 'd', 'e']
    // First page, arranged by the user; then the same page plus the next one.
    expect(order(['a', 'b', 'c', 'd', 'e'], saved)).toEqual(['c', 'a', 'b', 'd', 'e'])
    expect(order(['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j'], saved)).toEqual(['c', 'a', 'b', 'd', 'e', 'f', 'g', 'h', 'i', 'j'])
  })

  it('keeps revealed projects last even when the user moved the last loaded project to the top', () => {
    expect(order(['a', 'b', 'c', 'f', 'g'], ['c', 'b', 'a'])).toEqual(['c', 'b', 'a', 'f', 'g'])
  })

  it('still places a project created after the order was saved on top', () => {
    expect(order(['new', 'a', 'b', 'c'], ['c', 'a', 'b'])).toEqual(['new', 'c', 'a', 'b'])
  })

  it('places a new project on top and revealed projects at the bottom together', () => {
    expect(order(['new', 'a', 'b', 'c', 'older-1', 'older-2'], ['c', 'a', 'b'])).toEqual(['new', 'c', 'a', 'b', 'older-1', 'older-2'])
  })

  it('treats a project between arranged ones as new, like orderSidebarItems', () => {
    expect(order(['b', 'new', 'a'], ['a', 'b', 'removed'])).toEqual(['new', 'a', 'b'])
  })

  it('ignores saved ids that are no longer loaded', () => {
    expect(order(['a', 'b', 'f'], ['gone', 'b', 'a'])).toEqual(['b', 'a', 'f'])
  })

  it('leaves the server order alone when none of the projects were arranged', () => {
    expect(order(['a', 'b', 'c'], undefined)).toEqual(['a', 'b', 'c'])
    expect(order(['a', 'b', 'c'], [])).toEqual(['a', 'b', 'c'])
    expect(order(['a', 'b', 'c'], ['x', 'y'])).toEqual(['a', 'b', 'c'])
  })

  it('does not mutate the projects it is given', () => {
    const loaded = [{ id: 'a' }, { id: 'b' }, { id: 'c' }]
    orderSidebarProjects(loaded, ['c', 'b'])
    expect(loaded.map((item) => item.id)).toEqual(['a', 'b', 'c'])
  })
})

describe('SessionSelector Recent liveness', () => {
  const recentSession = (overrides: Partial<ProjectRecord['sessions'][number]> = {}) => ({
    ...createProject().sessions[0],
    id: 'recent-1',
    projectId: null,
    name: 'Chat with Release assistant',
    metadata: null,
    ...overrides,
  })
  const agent = { id: 'release-agent', name: 'Release assistant', avatar: '' }
  const renderRecent = (props: Pick<ComponentProps<typeof SessionSelectorBase>, 'recentChats' | 'streamingSessionIds' | 'isMobile' | 'activeTeamRoomId'>) => renderToStaticMarkup(
    <SessionSelector
      projects={[createProject({ sessions: [] })]}
      activeProjectId={null}
      onCreateProject={() => {}}
      onRemoveProject={() => {}}
      onChangeDirectory={() => {}}
      {...props}
    />,
  )

  it('spins the Recent agent avatar while its delivery thread runs', () => {
    const markup = renderRecent({
      recentChats: [{ session: recentSession(), agent: { ...agent, running: true } }],
    })
    expect(markup).toContain('agent-creature-working')
    expect(markup).toContain('Release assistant')
  })

  it('never renders more than ten Recent rows', () => {
    const recentChats = Array.from({ length: 12 }, (_, index) => ({
      session: recentSession({ id: `recent-${index}`, name: `Recent row ${index}` }),
    }))
    const markup = renderRecent({ recentChats })
    expect(markup).toContain('Recent row 0')
    expect(markup).toContain('Recent row 9')
    expect(markup).not.toContain('Recent row 10')
    expect(markup).not.toContain('Recent row 11')
  })

  it('renders Recent rows draggable with a drag grip so they can be referenced in chat', () => {
    const markup = renderRecent({
      recentChats: [{ session: recentSession(), agent }],
      isMobile: false,
    })
    expect(markup).toContain('lucide-grip-vertical')
    expect(markup).toContain('draggable="true"')
  })

  it('keeps the Recent agent avatar at rest when nothing runs', () => {
    const markup = renderRecent({
      recentChats: [{ session: recentSession(), agent }],
    })
    expect(markup).not.toContain('agent-creature-working')
  })

  it('spins a Recent agent chat that is streaming, without thread state', () => {
    const markup = renderRecent({
      recentChats: [{ session: recentSession(), agent }],
      streamingSessionIds: new Set(['recent-1']),
    })
    expect(markup).toContain('agent-creature-working')
  })

  it('shows a recent team chat with its team avatar, marked active while open', () => {
    const markup = renderRecent({
      recentChats: [{
        session: recentSession({ id: 'room-1', name: 'Release crew' }),
        room: { id: 'room-1', name: 'Release crew', members: [{ id: 'release-agent', name: 'Release assistant', avatar: '' }] },
      }],
      activeTeamRoomId: 'room-1',
    })
    expect(markup).toContain('Release crew')
    expect(markup).toContain('Team: Release assistant')
    expect(markup).toContain('aria-current="page"')
  })

  it('shows the loop spinner for a Recent chat with a running goal loop', () => {
    const markup = renderRecent({
      recentChats: [{
        session: recentSession({
          metadata: JSON.stringify({ loop: {
            id: 'goal', goal: 'Fix it', criteria: ['Pass'], status: 'running', iteration: 1, revision: 2,
            checkedIteration: 0, summary: '', nextMessage: '', evidence: [], updatedAt: '2026-07-06T00:00:01.000Z',
          } }),
        }),
      }],
    })
    expect(markup).toContain('data-testid="session-row-loop"')
  })
})

describe('sortSessionsByActivity', () => {
  const session = (id: string, lastActiveAt: string, metadata: string | null = null) => ({ id, createdAt: '2026-01-01T00:00:00.000Z', lastActiveAt, metadata })
  const loop = (status: string) => JSON.stringify({ loop: { id: 'loop', goal: 'ship it', criteria: ['shipped'], status, iteration: 1, revision: 1, checkedIteration: -1, summary: '', nextMessage: '', evidence: [], updatedAt: '2026-01-01T00:00:00.000Z' } })

  it('orders by last activity, newest first', () => {
    expect(sortSessionsByActivity([
      session('old', '2026-01-01T10:00:00.000Z'),
      session('new', '2026-01-01T12:00:00.000Z'),
    ]).map((s) => s.id)).toEqual(['new', 'old'])
  })

  it('orders a long-running chat by its last activity', () => {
    expect(sortSessionsByActivity([
      session('recent', '2026-01-01T12:00:00.000Z'),
      session('long-turn', '2026-01-01T10:00:00.000Z'),
    ]).map((s) => s.id)).toEqual(['recent', 'long-turn'])
  })

  it('orders a running goal loop by its last activity', () => {
    expect(sortSessionsByActivity([
      session('recent', '2026-01-01T12:00:00.000Z'),
      session('loop', '2026-01-01T10:00:00.000Z', loop('running')),
      session('paused', '2026-01-01T11:00:00.000Z', loop('paused')),
    ]).map((s) => s.id)).toEqual(['recent', 'paused', 'loop'])
  })
})
