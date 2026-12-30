import { afterEach, describe, expect, it, vi } from 'vitest'

vi.mock('react', () => ({ useCallback: (callback: unknown) => callback }))
vi.mock('@/components/project/lazy-project-panel', () => ({ loadProjectPanel: vi.fn() }))
vi.mock('@/components/project/project-language', () => ({ projectLanguageForPath: () => 'plaintext' }))
vi.mock('@/components/project/project-file-types', () => ({ isProjectBinaryPreview: () => false }))
vi.mock('@/lib/gateway-url', () => ({ getApiUrl: () => '' }))
vi.mock('@/lib/git-api', () => ({ gitApi: {} }))
vi.mock('@/lib/html-presentation', () => ({
  openHtmlPresentation: (_path: string, read: () => Promise<string>) => read(),
}))

import { useProjectFileActions } from './useProjectFileActions'

afterEach(() => vi.unstubAllGlobals())

function useTestActions(approved: boolean, restoring = false) {
  const confirm = vi.fn(async () => approved)
  const openProject = vi.fn(async (projectRoot: string, nodeId?: string) => ({
    projectRoot, nodeId, surfaceId: 'new', readOnly: restoring,
  }))
  const acceptFile = vi.fn()
  const openFile = vi.fn(async () => true)
  const actions = useProjectFileActions({
    confirm,
    acceptFile,
    activeProject: restoring ? null : { projectRoot: '/project', nodeId: 'node-1', surfaceId: 'old', sessionId: 'session-1' },
    activeProjectRecord: restoring ? { rootPath: '/project', nodeId: 'devbox' } : null,
    activeSessionId: 'session-1',
    openRemoteProjectOnGateway: openProject,
    projectFiles: [],
    projectRef: { current: { openFileByPath: openFile } } as never,
    setActiveProjectFileId: vi.fn(),
    setProjectFiles: vi.fn(),
    setShowProject: vi.fn(),
    showProject: false,
    showProjectEditorPanel: vi.fn(),
    showProjectRef: { current: false },
    token: null,
  })
  return { actions, confirm, openProject, openFile, acceptFile }
}

describe('opening relative chat file links', () => {
  it('opens the document in the active project', async () => {
    const { actions, confirm, openFile } = useTestActions(false)
    await actions.handleOpenMessagePath('Rueckmeldungen.md')
    expect(openFile).toHaveBeenCalledWith('/project/Rueckmeldungen.md')
    expect(confirm).not.toHaveBeenCalled()
  })

  it('does not open a relative path that escapes the project root', async () => {
    const { actions, confirm, openProject, openFile } = useTestActions(true)
    await actions.handleOpenMessagePath('docs/../../outside.md')
    expect(confirm).not.toHaveBeenCalled()
    expect(openProject).not.toHaveBeenCalled()
    expect(openFile).not.toHaveBeenCalled()
  })
})

describe('opening outside-project documents', () => {
  it('requires confirmation before granting access to the directory', async () => {
    const { actions, confirm, openProject, openFile } = useTestActions(false)
    await actions.handleOpenMessagePath('/outside/file.pdf')
    expect(confirm).toHaveBeenCalledWith(expect.objectContaining({ description: expect.stringContaining('/outside') }))
    expect(openProject).not.toHaveBeenCalled()
    expect(openFile).not.toHaveBeenCalled()
  })

  it('opens the confirmed directory on the selected node and opens the file', async () => {
    const { actions, openProject, openFile } = useTestActions(true)
    await actions.handleOpenMessagePath('/outside/file.pdf')
    expect(openProject).toHaveBeenCalledWith('/outside', 'node-1', 'session-1', true, true)
    expect(openFile).toHaveBeenCalledWith('/outside/file.pdf')
  })

  it('handles Windows drive roots', async () => {
    const { actions, openProject } = useTestActions(true)
    await actions.handleOpenMessagePath('C:\\file.txt')
    expect(openProject).toHaveBeenCalledWith('C:/', 'node-1', 'session-1', true, true)
  })
})

describe('files clicked while a device project is reopening', () => {
  it('uses the saved device and the new surface before the next render', async () => {
    const fetch = vi.fn(async () => Response.json({ content: '<p>Hello</p>' }))
    vi.stubGlobal('fetch', fetch)
    const { actions, openProject } = useTestActions(false, true)
    await actions.handleOpenMessagePath('report.html')
    expect(openProject).toHaveBeenCalledWith('/project', 'devbox', 'session-1')
    expect(fetch).toHaveBeenCalledExactlyOnceWith('/api/project/read?path=%2Fproject%2Freport.html&surfaceId=new', expect.anything())
  })

  it('never retries a refused presentation on the gateway', async () => {
    const fetch = vi.fn()
    vi.stubGlobal('fetch', fetch)
    const { actions, openProject } = useTestActions(false, true)
    openProject.mockRejectedValueOnce(new Error('Folder permission required'))
    await actions.handleOpenMessagePath('report.html')
    expect(fetch).not.toHaveBeenCalled()
  })

  it('waits for the new panel before opening a link even when another panel is mounted', async () => {
    const fetch = vi.fn()
    vi.stubGlobal('fetch', fetch)
    const { actions, openFile } = useTestActions(false, true)
    openFile.mockResolvedValueOnce(false)
    await actions.handleOpenMessagePath('notes.md')
    expect(openFile.mock.calls).toEqual([['/project/notes.md', 'new'], ['/project/notes.md', 'new']])
    expect(fetch).not.toHaveBeenCalled()
  })

  it('previews a changed file without requesting gateway backups or applying edits', async () => {
    const fetch = vi.fn()
    vi.stubGlobal('fetch', fetch)
    const { actions, acceptFile, openFile } = useTestActions(false, true)
    await actions.handleChangedFileClick('/project/notes.txt')
    expect(openFile).toHaveBeenCalledWith('/project/notes.txt', 'new')
    await actions.handleApplyProjectDiff('/project/notes.txt', 'new content')
    expect(fetch).not.toHaveBeenCalled()
    expect(acceptFile).not.toHaveBeenCalled()
  })
})
