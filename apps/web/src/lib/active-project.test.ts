import { describe, expect, it } from 'vitest'

import { activeProjectDuringSwitch, areActiveProjectsEqual, canReuseProjectSurface } from './active-project'

describe('activeProjectDuringSwitch', () => {
  it('drops the old filesystem surface as soon as another project is selected', () => {
    expect(activeProjectDuringSwitch(
      { surfaceId: 'surface-old', projectRoot: '/gateway/old', nodeId: 'gateway' },
      { rootPath: 'C:\\code\\windows-project', nodeId: 'windows-node' },
    )).toEqual({
      surfaceId: '',
      projectRoot: 'C:\\code\\windows-project',
      nodeId: 'windows-node',
      opening: true,
    })
  })

  it('leaves a device connection behind when switching chats or starting a draft', () => {
    const current = { surfaceId: 'old', projectRoot: '/work/evn', nodeId: 'devbox', readOnly: true, sessionId: 'chat-a' }
    const target = { rootPath: current.projectRoot, nodeId: current.nodeId }
    expect(canReuseProjectSurface(current, target.rootPath, target.nodeId, 'chat-a')).toBe(true)
    expect(canReuseProjectSurface(current, target.rootPath, target.nodeId, 'chat-b')).toBe(false)
    expect(canReuseProjectSurface(current, target.rootPath, 'gateway', 'chat-a')).toBe(false)
    expect(activeProjectDuringSwitch(current, target, false)).toBeNull()
    expect(activeProjectDuringSwitch(current, target)).toEqual({
      surfaceId: '', projectRoot: current.projectRoot, nodeId: 'devbox', opening: true,
    })
    expect(areActiveProjectsEqual(current, { ...current, sessionId: 'chat-b' })).toBe(false)
    expect(areActiveProjectsEqual(current, { ...current, readOnly: false })).toBe(false)
  })

  it('does not wait for a project open request when there is no session', () => {
    const current = { surfaceId: 'surface', projectRoot: '/project', nodeId: 'gateway' }
    expect(activeProjectDuringSwitch(current, { rootPath: '/project', nodeId: 'gateway' }, false))
      .toEqual({ ...current, opening: false })
    expect(activeProjectDuringSwitch(current, { rootPath: '/other', nodeId: 'gateway' }, false)).toBeNull()
    expect(activeProjectDuringSwitch(current, { rootPath: '/project', nodeId: 'remote' }, false)).toBeNull()
  })
})
