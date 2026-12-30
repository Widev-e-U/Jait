import type { ProjectOpenData } from '@jait/shared'
import { canReuseProjectSurface, type ActiveProjectState } from '@/lib/active-project'
import type { ConfirmDialogOptions } from '@/components/ui/confirm-dialog'
import { useCallback, type RefObject } from 'react'
import { toast } from 'sonner'

import type { ProjectFile, ProjectPanelHandle } from '@/components/project'
import { loadProjectPanel } from '@/components/project/lazy-project-panel'
import { projectLanguageForPath } from '@/components/project/project-language'
import { isProjectBinaryPreview } from '@/components/project/project-file-types'
import { getApiUrl } from '@/lib/gateway-url'
import { gitApi } from '@/lib/git-api'
import { openHtmlPresentation } from '@/lib/html-presentation'
import { isAbsoluteProjectPath, isPathWithinProject, resolveProjectPath } from '@/lib/project-links'

const API_URL = getApiUrl()

interface UseProjectFileActionsOptions {
  acceptFile: (filePath: string) => void
  activeProject: ActiveProjectState
  activeProjectRecord: { rootPath?: string | null; nodeId?: string | null } | null | undefined
  activeSessionId: string | null
  confirm: (options: ConfirmDialogOptions) => Promise<boolean>
  openRemoteProjectOnGateway: (dirPath: string, nodeId?: string, sessionIdOverride?: string | null, openPanel?: boolean, strictNode?: boolean) => Promise<ProjectOpenData>
  projectFiles: ProjectFile[]
  projectRef: RefObject<ProjectPanelHandle | null>
  setActiveProjectFileId: (fileId: string | null | ((prev: string | null) => string | null)) => void
  setProjectFiles: React.Dispatch<React.SetStateAction<ProjectFile[]>>
  setShowProject: (show: boolean) => void
  showProject: boolean
  showProjectEditorPanel: () => void
  showProjectRef: RefObject<boolean>
  token: string | null
}

export function useProjectFileActions({
  acceptFile,
  activeProject,
  activeProjectRecord,
  activeSessionId,
  confirm,
  openRemoteProjectOnGateway,
  projectFiles,
  projectRef,
  setActiveProjectFileId,
  setProjectFiles,
  setShowProject,
  showProject,
  showProjectEditorPanel,
  showProjectRef,
  token,
}: UseProjectFileActionsOptions) {
  const mergeProjectFiles = useCallback((incoming: ProjectFile[]) => {
    if (incoming.length === 0) return
    setProjectFiles((prev) => {
      const next = [...prev]
      for (const file of incoming) {
        const idx = next.findIndex((existing) => existing.path === file.path)
        if (idx >= 0) next[idx] = file
        else next.push(file)
      }
      return next
    })
    setActiveProjectFileId((prev) => prev ?? incoming[0]?.id ?? null)
  }, [setActiveProjectFileId, setProjectFiles])

  const resolveKnownProjectRootForFile = useCallback((filePath: string) => {
    if (isPathWithinProject(filePath, activeProject?.projectRoot)) {
      return activeProject?.projectRoot ?? null
    }
    if (activeProjectRecord?.rootPath && isPathWithinProject(filePath, activeProjectRecord.rootPath)) {
      return activeProjectRecord.rootPath
    }
    return null
  }, [activeProject?.projectRoot, activeProjectRecord?.rootPath])

  const projectNodeId = activeProject?.nodeId || activeProjectRecord?.nodeId || 'gateway'
  // React may not have applied the newly opened project yet. Use the actual
  // response for this click so a device path never goes to the default root.
  const surfaceForFile = useCallback(async (root: string): Promise<ProjectOpenData> => {
    if (canReuseProjectSurface(activeProject, root, projectNodeId, activeSessionId)) return activeProject
    return openRemoteProjectOnGateway(root, projectNodeId, activeSessionId)
  }, [activeProject, activeSessionId, openRemoteProjectOnGateway, projectNodeId])

  const openPairedFile = useCallback(async (path: string, surfaceId: string) => {
    showProjectRef.current = true
    setShowProject(true)
    showProjectEditorPanel()
    if (!projectRef.current) await loadProjectPanel()
    // The tree may still be mounting. Never pass a paired path to a different
    // panel or fall back to a file with the same name in another chat.
    for (let attempt = 0; attempt < 20; attempt++) {
      if (await projectRef.current?.openFileByPath(path, surfaceId)) return
      await new Promise<void>((resolve) => setTimeout(resolve, 150))
    }
    toast('Could not open this file on the paired device. Try opening it from Files.')
  }, [projectRef, setShowProject, showProjectEditorPanel, showProjectRef])

  const handleChangedFileClick = useCallback(async (filePath: string) => {
    try {
      const targetProjectRoot = resolveKnownProjectRootForFile(filePath)

      if (!targetProjectRoot) {
        toast('File is outside the active project. Open its directory explicitly to browse it.')
        return
      }

      const surface = await surfaceForFile(targetProjectRoot)
      if (surface.readOnly) return await openPairedFile(filePath, surface.surfaceId)
      const headers: Record<string, string> = {}
      if (token) headers.Authorization = `Bearer ${token}`
      const surfaceQuery = `&surfaceId=${encodeURIComponent(surface.surfaceId)}`
      const name = filePath.split(/[/\\]/).pop() ?? filePath
      const language = projectLanguageForPath(name)

      const ensureProjectDiffHostReady = async () => {
        if (!showProject) {
          showProjectRef.current = true
          setShowProject(true)
        }
        showProjectEditorPanel()
        if (projectRef.current) return true
        await loadProjectPanel()
        for (let attempt = 0; attempt < 20 && !projectRef.current; attempt++) {
          await new Promise<void>((resolve) => setTimeout(resolve, 50))
        }
        return projectRef.current != null
      }

      const openReviewDiff = async (path: string, originalContent: string | null | undefined, modifiedContent: string) => {
        const ready = await ensureProjectDiffHostReady()
        if (!ready) return
        await projectRef.current?.openReviewDiff({
          path,
          originalContent: originalContent ?? '',
          modifiedContent,
          language,
        })
        showProjectEditorPanel()
      }

      const openGitDiffFallback = async (path: string, currentContent: string): Promise<boolean> => {
        if (!targetProjectRoot) return false
        try {
          const diffs = await gitApi.fileDiffs(targetProjectRoot, undefined, undefined, surface.nodeId)
          const normalizedPath = path.replace(/\\/g, '/');
          const entry = diffs.find((diff) => diff.path === normalizedPath)
            ?? diffs.find((diff) => normalizedPath.endsWith(`/${diff.path}`))
          if (!entry) return false
          await openReviewDiff(path, entry.original, currentContent || entry.modified)
          return true
        } catch {
          return false
        }
      }

      const backupRes = await fetch(`${API_URL}/api/project/backup?path=${encodeURIComponent(filePath)}${surfaceQuery}`, { headers })

      if (backupRes.ok) {
        const data = await backupRes.json() as { path: string; originalContent: string | null; currentContent: string }
        await openReviewDiff(data.path, data.originalContent, data.currentContent)
        return
      }

      const file = await projectRef.current?.readFileByPath(filePath)
      if (file) {
        if (await openGitDiffFallback(file.path, file.content)) return
        await openReviewDiff(file.path, file.content, file.content)
        return
      }
      const readRes = await fetch(`${API_URL}/api/project/read?path=${encodeURIComponent(filePath)}${surfaceQuery}`, { headers })
      if (!readRes.ok) return
      const readData = await readRes.json() as { path: string; content: string }
      if (await openGitDiffFallback(readData.path, readData.content)) return
      await openReviewDiff(readData.path, readData.content, readData.content)
    } catch {
      // silently ignore
    }
  }, [openPairedFile, surfaceForFile, resolveKnownProjectRootForFile, token, showProject, showProjectEditorPanel, projectRef, setShowProject, showProjectRef])

  /**
   * The project file whose path ends with `relative`, via the gateway's file
   * search (the panel's own tree only knows directories that were expanded).
   */
  const findProjectFileBySuffix = useCallback(async (relative: string, projectRoot: string, surfaceId: string): Promise<string | null> => {
    const baseName = relative.split('/').pop() ?? relative
    const query = new URLSearchParams({ query: baseName, mode: 'files', limit: '50' })
    query.set('surfaceId', surfaceId)
    const headers: Record<string, string> = {}
    if (token) headers.Authorization = `Bearer ${token}`
    try {
      const response = await fetch(`${API_URL}/api/project/search?${query}`, { headers })
      if (!response.ok) return null
      const data = await response.json() as { files?: Array<{ path: string }> }
      const matches = (data.files ?? []).map((file) => file.path.replace(/\\/g, '/'))
        .filter((path) => path === relative || path.endsWith(`/${relative}`))
      // Search can be truncated at the requested limit. Never guess when the
      // suffix is ambiguous or when further matches may have been omitted.
      if ((data.files?.length ?? 0) >= 50 || matches.length !== 1) return null
      return resolveProjectPath(matches[0]!, projectRoot)
    } catch {
      return null
    }
  }, [token])

  const handleOpenMessagePath = useCallback(async (rawPath: string, line?: number) => {
    try {
      const projectRoot = activeProject?.projectRoot ?? activeProjectRecord?.rootPath
      if (projectRoot && !isAbsoluteProjectPath(rawPath) && !isPathWithinProject(rawPath, projectRoot)) {
        toast('This file link points outside the current project.')
        return
      }
      const filePath = resolveProjectPath(rawPath, projectRoot)
      let targetProjectRoot = resolveKnownProjectRootForFile(filePath)
      let outsideSurface: ProjectOpenData | undefined

      if (!targetProjectRoot) {
        const existing = projectFiles.find((file) => file.path === filePath)
        if (existing) {
          mergeProjectFiles([existing])
          setActiveProjectFileId(existing.id)
          if (!showProject) {
            showProjectRef.current = true
            setShowProject(true)
          }
          showProjectEditorPanel()
          return
        }
        if (!isAbsoluteProjectPath(filePath) || !activeSessionId) {
          toast('An absolute file path and an active chat are required to open this document.')
          return
        }
        const normalized = filePath.replace(/\\/g, '/')
        const slash = normalized.lastIndexOf('/')
        const directory = slash === 0 ? '/' : slash === 2 && /^[A-Za-z]:/.test(normalized) ? normalized.slice(0, 3) : normalized.slice(0, slash)
        if (!directory || normalized.split('/').some((part) => part === '..')) {
          toast('Cannot open this file path.')
          return
        }
        if (activeProject?.readOnly) {
          toast('Open this folder on the paired device to browse it.')
          return
        }
        const node = projectNodeId
        if (!await confirm({
          title: `Open ${filePath} on ${node}?`,
          description: `This opens its directory as the project and grants access to ${directory}.`,
          confirmLabel: 'Open directory',
        })) return
        outsideSurface = await openRemoteProjectOnGateway(directory, node, activeSessionId, true, true)
        targetProjectRoot = directory
      }

      if (!outsideSurface && /\.html?$/i.test(filePath) && line == null) {
        await openHtmlPresentation(filePath, async () => {
          const surface = await surfaceForFile(targetProjectRoot)
          const headers: Record<string, string> = {}
          if (token) headers.Authorization = `Bearer ${token}`
          const query = new URLSearchParams({ path: filePath })
          query.set('surfaceId', surface.surfaceId)
          const response = await fetch(`${API_URL}/api/project/read?${query}`, { headers })
          if (!response.ok) throw new Error(`Failed to open presentation: ${response.status}`)
          return (await response.json() as { content: string }).content
        })
        return
      }

      const surface = outsideSurface ?? await surfaceForFile(targetProjectRoot)
      if (surface.readOnly) return await openPairedFile(filePath, surface.surfaceId)

      // On mobile the project panel only exists while it is shown, and a freshly
      // opened project still has to load its file tree — so show it first and
      // give the tree a moment before falling back to a plain text read (which
      // cannot display images or PDFs).
      if (!showProject) {
        showProjectRef.current = true
        setShowProject(true)
      }
      showProjectEditorPanel()
      if (!projectRef.current) await loadProjectPanel()
      // Agents often name files relative to a sub-package (`lib/a.ts` for
      // `apps/web/src/lib/a.ts`); if the root-relative guess is not a file,
      // take the project file whose path ends with what was written.
      const relative = isAbsoluteProjectPath(rawPath) ? null : rawPath.replace(/\\/g, '/').replace(/^\.\//, '')
      let checkSuffix = Boolean(relative)
      for (let attempt = 0; attempt < 20; attempt++) {
        const panel = projectRef.current
        if (panel && await panel.openFileByPath(filePath)) {
          showProjectEditorPanel()
          return
        }
        if (panel && relative && checkSuffix && attempt >= 2) {
          checkSuffix = false
          const hit = await findProjectFileBySuffix(relative, targetProjectRoot, surface.surfaceId)
          if (hit && await panel.openFileByPath(hit)) {
            showProjectEditorPanel()
            return
          }
        }
        await new Promise<void>((resolve) => setTimeout(resolve, 150))
      }

      if (outsideSurface) throw new Error('The directory opened, but the document could not be loaded. Try opening it from the project panel.')
      const existing = projectFiles.find((file) => file.path === filePath)
      if (existing) {
        mergeProjectFiles([existing])
        setActiveProjectFileId(existing.id)
      } else {
        // The plain-text fallback below would show an image or PDF as garbage.
        if (isProjectBinaryPreview(filePath)) throw new Error(`Could not open ${filePath.split(/[\\/]/).pop()} — it was not found in the project.`)
        const headers: Record<string, string> = {}
        if (token) headers.Authorization = `Bearer ${token}`
        const query = new URLSearchParams({ path: filePath })
        query.set('surfaceId', surface.surfaceId)
        const readRes = await fetch(`${API_URL}/api/project/read?${query}`, { headers })
        if (!readRes.ok) throw new Error(`Failed to open file: ${readRes.status}`)

        const readData = await readRes.json() as { path: string; content: string }
        const name = filePath.split(/[\\/]/).pop() ?? filePath
        const file: ProjectFile = {
          id: readData.path,
          name,
          path: readData.path,
          content: readData.content,
          language: projectLanguageForPath(name),
        }
        mergeProjectFiles([file])
        setActiveProjectFileId(file.id)
      }

      if (!showProject) {
        showProjectRef.current = true
        setShowProject(true)
      }
      showProjectEditorPanel()
    } catch (err) {
      toast(err instanceof Error ? err.message : 'Failed to open linked file')
    }
  }, [activeSessionId, activeProject, activeProjectRecord?.rootPath, confirm, findProjectFileBySuffix, mergeProjectFiles, openPairedFile, openRemoteProjectOnGateway, projectNodeId, resolveKnownProjectRootForFile, surfaceForFile, showProject, showProjectEditorPanel, token, projectFiles, projectRef, setActiveProjectFileId, setShowProject, showProjectRef])

  const handleApplyProjectDiff = useCallback(async (filePath: string, resultContent: string) => {
    if (activeProject?.readOnly || (projectNodeId !== 'gateway' && !activeProject?.surfaceId)) {
      toast('This device only supports browsing project files.')
      return
    }
    try {
      const headers: Record<string, string> = { 'Content-Type': 'application/json' }
      if (token) headers.Authorization = `Bearer ${token}`
      const response = await fetch(`${API_URL}/api/project/apply-diff`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ path: filePath, content: resultContent, surfaceId: activeProject?.surfaceId }),
      })
      if (!response.ok) throw new Error()
      acceptFile(filePath)
    } catch {
      toast('Could not apply the file changes.')
    }
  }, [token, acceptFile, activeProject, projectNodeId])

  const handleFileDrop = useCallback(async (dropped: FileList | File[]) => {
    const list = Array.from(dropped)
    const resolved = await Promise.all(
      list
        .filter((file) => file.size < 1024 * 1024)
        .map(async (file) => {
          const content = await file.text()
          const path = file.webkitRelativePath || file.name
          return {
            id: `${path}-${file.lastModified}`,
            name: file.name,
            path,
            content,
            language: projectLanguageForPath(path),
          } satisfies ProjectFile
        }),
    )
    mergeProjectFiles(resolved)
  }, [mergeProjectFiles])

  const handleSearchFiles = useCallback(async (query: string, limit: number, signal?: AbortSignal) => {
    return projectRef.current?.searchFiles(query, limit, signal) ?? []
  }, [projectRef])

  return {
    handleApplyProjectDiff,
    handleChangedFileClick,
    handleFileDrop,
    handleOpenMessagePath,
    handleSearchFiles,
    mergeProjectFiles,
    resolveKnownProjectRootForFile,
  }
}
