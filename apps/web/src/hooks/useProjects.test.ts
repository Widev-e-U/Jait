import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'

import {
  applyPersonalSessionMove,
  applyProjectSessionMove,
  getMissingSelectedProjectId,
  isLocalProjectDraft,
  prependProjectSession,
  useProjects,
  type ProjectRecord,
  type ProjectSession,
} from '@/hooks/useProjects'
import { getLatestProjectSessionId, type ProjectForSessionSelection } from '@/lib/project-sessions'

function projectWithSessions(sessions: ProjectForSessionSelection['sessions']): ProjectForSessionSelection {
  return { sessions }
}

describe('getLatestProjectSessionId', () => {
  it('selects the most recently active project chat', () => {
    expect(getLatestProjectSessionId(projectWithSessions([
      {
        id: 'older-chat',
        createdAt: '2026-05-17T10:00:00.000Z',
        lastActiveAt: '2026-05-17T10:00:00.000Z',
      },
      {
        id: 'latest-chat',
        createdAt: '2026-05-17T09:00:00.000Z',
        lastActiveAt: '2026-05-17T11:00:00.000Z',
      },
    ]))).toBe('latest-chat')
  })

  it('returns null for projects without chats', () => {
    expect(getLatestProjectSessionId(projectWithSessions([]))).toBeNull()
    expect(getLatestProjectSessionId(null)).toBeNull()
  })
})

describe('isLocalProjectDraft', () => {
  it('is true only while the picked project is active with no chat selected', () => {
    expect(isLocalProjectDraft('project-a', 'project-a', null)).toBe(true)
    expect(isLocalProjectDraft('project-a', 'project-a', 'chat-1')).toBe(false)
    expect(isLocalProjectDraft('project-a', 'project-b', null)).toBe(false)
    expect(isLocalProjectDraft(null, 'project-a', null)).toBe(false)
    expect(isLocalProjectDraft(null, null, null)).toBe(true)
    expect(isLocalProjectDraft(undefined, null, null)).toBe(false)
  })
})

describe('getMissingSelectedProjectId', () => {
  it('prioritizes the project from a routed chat over the cached active project', () => {
    const listedProject = { id: 'listed-project' } as ProjectRecord

    expect(getMissingSelectedProjectId(
      [listedProject],
      'routed-project',
      null,
      'cached-project',
    )).toBe('routed-project')
  })
})

describe('prependProjectSession', () => {
  it('keeps one project chat when the WebSocket event arrives before the create response', () => {
    const session: ProjectSession = {
      id: 'new-chat',
      projectId: 'project-1',
      name: 'New Chat',
      projectPath: '/workspace/jait',
      status: 'active',
      createdAt: '2026-07-28T08:30:00.000Z',
      lastActiveAt: '2026-07-28T08:30:00.000Z',
      metadata: null,
    }

    const afterWebSocketEvent = prependProjectSession([], session)
    const afterCreateResponse = prependProjectSession(afterWebSocketEvent, session)

    expect(afterCreateResponse.map((entry) => entry.id)).toEqual(['new-chat'])
  })
})

describe('automatic session titles', () => {
  function setup() {
    const request = vi.fn()
    vi.stubGlobal('fetch', request)
    const login = vi.fn()
    let generate!: ReturnType<typeof useProjects>['generateSessionTitle']
    function Probe() {
      generate = useProjects('test-token', login).generateSessionTitle
      return null
    }
    renderToStaticMarkup(createElement(Probe))
    return { generate, request, login }
  }

  afterEach(() => vi.unstubAllGlobals())

  it('repairs history with one conditional update and no provider request', async () => {
    const { request, generate } = setup()
    request.mockResolvedValue(Response.json({ id: 'chat', name: 'Check design' }))
    await generate('chat', 'Check design\nExtra details')
    expect(request).toHaveBeenCalledTimes(1)
    expect(request).toHaveBeenCalledWith(expect.stringMatching(/\/sessions\/chat$/), expect.objectContaining({
      method: 'PATCH', body: JSON.stringify({ fallbackName: 'Check design' }),
    }))
  })

  it('keeps recovery from racing a pending suggestion title', async () => {
    const { request, generate } = setup()
    request.mockResolvedValue(Response.json({ session: { id: 'chat', name: 'Map modules' } }))
    const selection = { provider: 'local', model: 'test-model' }
    await Promise.all([
      generate('chat', 'Generate architecture diagram', selection),
      generate('chat', 'Scan the project'),
    ])
    expect(request).toHaveBeenCalledTimes(1)
    expect(request).toHaveBeenCalledWith(expect.stringMatching(/\/generate-title$/), expect.objectContaining({
      method: 'POST', body: JSON.stringify({ prompt: 'Generate architecture diagram', ...selection }),
    }))
  })

  it('uses the upload label if the title request is interrupted', async () => {
    const { request, generate } = setup()
    request.mockRejectedValueOnce(new Error('disconnected'))
      .mockResolvedValueOnce(Response.json({ id: 'chat', name: 'Uploaded plan.png' }))
    await generate('chat', 'Uploaded plan.png', { provider: 'local' })
    expect(request).toHaveBeenCalledTimes(2)
    expect(request.mock.calls[1][1].body).toBe(JSON.stringify({ fallbackName: 'Uploaded plan.png' }))
  })

  it('stops at a login challenge', async () => {
    const { request, generate, login } = setup()
    request.mockResolvedValue(new Response(null, { status: 401 }))
    await generate('chat', 'Check design', { provider: 'local' })
    expect(login).toHaveBeenCalledOnce()
    expect(request).toHaveBeenCalledTimes(1)
  })
})

describe('moving chats between projects', () => {
  function chat(id: string, projectId: string | null): ProjectSession {
    return {
      id,
      projectId,
      name: `Chat ${id}`,
      projectPath: projectId ? '/workspace/jait' : null,
      status: 'active',
      createdAt: '2026-08-01T08:00:00.000Z',
      lastActiveAt: '2026-08-01T08:00:00.000Z',
      viewedAt: null,
      metadata: null,
    }
  }

  function project(id: string, sessions: ProjectSession[]): ProjectRecord {
    return {
      id,
      title: id,
      rootPath: `/workspace/${id}`,
      nodeId: 'gateway',
      status: 'active',
      createdAt: '2026-08-01T08:00:00.000Z',
      lastActiveAt: '2026-08-01T08:00:00.000Z',
      metadata: null,
      sessions,
    }
  }

  it('moves a chat from one project to another without leaving a copy behind', () => {
    const moved = chat('chat-1', 'project-b')
    const next = applyProjectSessionMove(
      [project('project-a', [chat('chat-1', 'project-a'), chat('chat-2', 'project-a')]), project('project-b', [])],
      moved,
      'project-b',
    )

    expect(next[0]?.sessions.map((entry) => entry.id)).toEqual(['chat-2'])
    expect(next[1]?.sessions.map((entry) => entry.id)).toEqual(['chat-1'])
  })

  it('drops a chat from its project when it moves to the personal chats', () => {
    const moved = chat('chat-1', null)
    const projects = applyProjectSessionMove([project('project-a', [chat('chat-1', 'project-a')])], moved, null)
    const personal = applyPersonalSessionMove([chat('chat-9', null)], moved, null)

    expect(projects[0]?.sessions).toEqual([])
    expect(personal.map((entry) => entry.id)).toEqual(['chat-1', 'chat-9'])
  })

  it('removes a chat from the personal list when it moves into a project', () => {
    const moved = chat('chat-1', 'project-a')

    expect(applyPersonalSessionMove([chat('chat-1', null)], moved, 'project-a')).toEqual([])
  })

  it('stays idempotent when the own broadcast repeats an already applied move', () => {
    const moved = chat('chat-1', 'project-b')
    const once = applyProjectSessionMove(
      [project('project-a', [chat('chat-1', 'project-a')]), project('project-b', [])],
      moved,
      'project-b',
    )
    const twice = applyProjectSessionMove(once, moved, 'project-b')

    expect(twice[0]?.sessions).toEqual([])
    expect(twice[1]?.sessions.map((entry) => entry.id)).toEqual(['chat-1'])
  })

  it('leaves untouched projects referentially stable', () => {
    const untouched = project('project-c', [chat('chat-3', 'project-c')])
    const next = applyProjectSessionMove(
      [project('project-a', [chat('chat-1', 'project-a')]), untouched],
      chat('chat-1', null),
      null,
    )

    expect(next[1]).toBe(untouched)
  })
})
