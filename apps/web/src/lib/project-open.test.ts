import { afterEach, describe, expect, it, vi } from 'vitest'

import { createProjectOpener } from './project-open'

const project = { path: '/work/evn', sessionId: 'session', nodeId: 'devbox', openPanel: false }
const surface = { projectRoot: project.path, nodeId: 'devbox', surfaceId: 'remote-1', readOnly: true }
const opened = { ...surface, sessionId: project.sessionId }

afterEach(() => vi.unstubAllGlobals())

describe('opening a paired project', () => {
  it('shares overlapping requests for the same device, folder, session and panel state only', async () => {
    const send = vi.fn(async () => Response.json(surface))
    vi.stubGlobal('fetch', send)
    const open = createProjectOpener('')
    const selecting = open(project)
    const restoring = open({ ...project })
    expect(send).toHaveBeenCalledTimes(1)
    expect(send).toHaveBeenCalledWith('/api/project/open', expect.objectContaining({
      method: 'POST', body: JSON.stringify(project),
    }))
    await expect(selecting).resolves.toEqual(opened)
    await expect(restoring).resolves.toEqual(opened)
    await Promise.all([open(project), open({ ...project, sessionId: 'other' }), open({ ...project, openPanel: true })])
    expect(send).toHaveBeenCalledTimes(4)
  })

  it('explains connection and folder failures without exposing arbitrary device messages, then allows retry', async () => {
    const send = vi.fn()
      .mockResolvedValueOnce(Response.json({ error: 'NODE_OFFLINE' }, { status: 503 }))
      .mockResolvedValueOnce(Response.json({ error: 'FOLDER_ACCESS_REQUIRED', message: 'private path' }, { status: 403 }))
      .mockResolvedValueOnce(Response.json({ error: 'NOT_IMPLEMENTED' }, { status: 501 }))
      .mockResolvedValueOnce(Response.json(surface))
    vi.stubGlobal('fetch', send)
    const open = createProjectOpener('')
    await expect(open(project)).rejects.toThrow('Reconnect the paired device')
    await expect(open(project)).rejects.toThrow('renew access')
    await expect(open(project)).rejects.toThrow('Update the gateway')
    await expect(open(project)).resolves.toEqual(opened)
  })

  it.each([{ nodeId: 'gateway' }, { projectRoot: '/work/other' }, { surfaceId: '' }])('refuses a mismatched surface %o', async (changes) => {
    vi.stubGlobal('fetch', vi.fn(async () => Response.json({ ...surface, ...changes })))
    await expect(createProjectOpener('')(project)).rejects.toThrow('project folder or device changed')
  })
})
