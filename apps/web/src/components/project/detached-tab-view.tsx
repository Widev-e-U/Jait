import { useCallback, useEffect, useState } from 'react'
import Editor from '@monaco-editor/react'
import { Boxes, Loader2, Save, X } from 'lucide-react'
import { ArchitectureWorkspace } from './architecture-workspace'
import { ReadOnlyDiffView } from '@/components/diff/read-only-diff-view'
import { ReviewableEditor } from './reviewable-editor'
import { Button } from '@/components/ui/button'
import { FileIcon } from '@/components/icons/file-icons'
import { getApiUrl } from '@/lib/gateway-url'
import { getRelativeProjectPath } from '@/lib/project-path'
import { cn } from '@/lib/utils'
import { clearDetachedProjectTab, loadDetachedProjectTab, type DetachedProjectTabPayload } from '@/lib/detached-project-tab'
import { applyActiveMonacoTheme } from '@/lib/vscode-theme-store'
import { useConfiguredTheme } from '@/hooks/use-configured-theme'

async function saveProjectFile(path: string, content: string, surfaceId?: string | null): Promise<void> {
  const res = await fetch(`${getApiUrl()}/api/project/write`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ path, content, surfaceId }),
  })
  if (!res.ok) {
    const data = await res.json().catch(() => ({})) as { message?: string }
    throw new Error(data.message || `Failed to save file: ${res.statusText}`)
  }
}

export function DetachedTabView({ detachedTabId }: { detachedTabId: string }) {
  const [payload, setPayload] = useState<DetachedProjectTabPayload | null>(() => loadDetachedProjectTab(detachedTabId))
  const [fileContent, setFileContent] = useState(payload?.tab.content ?? '')
  const [isSaving, setIsSaving] = useState(false)
  const [saveError, setSaveError] = useState<string | null>(null)
  const { monacoThemeName } = useConfiguredTheme(payload?.theme ?? 'dark')

  useEffect(() => {
    const sync = () => setPayload(loadDetachedProjectTab(detachedTabId))
    sync()
    window.addEventListener('storage', sync)
    return () => window.removeEventListener('storage', sync)
  }, [detachedTabId])

  useEffect(() => {
    if (!payload) return
    document.title = payload.title || payload.tab.label || 'Jait'
  }, [payload])

  useEffect(() => {
    setFileContent(payload?.tab.content ?? '')
  }, [payload?.tab.content])

  const handleClose = useCallback(() => {
    clearDetachedProjectTab(detachedTabId)
    window.close()
  }, [detachedTabId])

  const handleSave = useCallback(async () => {
    if (!payload || payload.tab.type !== 'file') return
    setIsSaving(true)
    setSaveError(null)
    try {
      await saveProjectFile(payload.tab.path, fileContent, payload.surfaceId ?? null)
    } catch (error) {
      setSaveError(error instanceof Error ? error.message : 'Failed to save file')
    } finally {
      setIsSaving(false)
    }
  }, [fileContent, payload])

  if (!payload) {
    return (
      <div className="flex h-screen items-center justify-center bg-background text-sm text-muted-foreground">
        Detached tab not found.
      </div>
    )
  }

  const isArchitecture = payload.tab.type === 'architecture'
  const projectPath = isArchitecture ? payload.projectRoot : getRelativeProjectPath(payload.tab.path, payload.projectRoot ?? null)
  const showPath = projectPath && projectPath !== payload.title

  return (
    <div className="flex h-dvh flex-col bg-background text-foreground">
      <header className="ui-panel-toolbar !gap-2 !px-3">
        {isArchitecture ? (
          <Boxes aria-hidden="true" className="size-icon-md shrink-0 text-muted-foreground" />
        ) : (
          <FileIcon filename={payload.tab.path} className="size-icon-md shrink-0" />
        )}
        <div className="flex min-w-0 flex-1 items-center gap-2">
          <h1 className="ui-workspace-heading truncate" title={payload.title}>{payload.title}</h1>
          {showPath && <span className="ui-meta min-w-0 truncate" title={projectPath}>{projectPath}</span>}
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {payload.tab.type === 'file' && (
            <Button type="button" variant="ghost" size="panel" onClick={() => { void handleSave() }} disabled={isSaving}>
              {isSaving ? <Loader2 aria-hidden="true" className="animate-spin" /> : <Save aria-hidden="true" />}
              Save
            </Button>
          )}
          <Button type="button" variant="ghost" size="panel-icon" onClick={handleClose} aria-label="Close tab">
            <X aria-hidden="true" />
          </Button>
        </div>
      </header>

      {saveError ? (
        <div role="alert" className="border-b px-3 py-2 text-xs text-destructive">{saveError}</div>
      ) : null}

      <div className={cn('min-h-0 flex-1 overflow-hidden', !isArchitecture && 'ui-inset-surface m-2 rounded-lg border border-border/60')}>
        {payload.tab.type === 'diff' ? (
          <ReadOnlyDiffView
            className="h-full"
            editorClassName="h-full"
            original={payload.tab.originalContent ?? ''}
            modified={payload.tab.modifiedContent ?? ''}
            language={payload.tab.language ?? 'plaintext'}
            renderSideBySide
            options={{ minimap: { enabled: false } }}
          />
        ) : payload.tab.type === 'architecture' ? (
          <ArchitectureWorkspace
            projectRoot={payload.projectRoot}
            theme={payload.theme}
          />
        ) : payload.tab.originalContent != null ? (
          <ReviewableEditor
            path={payload.tab.path}
            language={payload.tab.language ?? 'plaintext'}
            value={fileContent}
            originalContent={payload.tab.originalContent}
            theme={monacoThemeName}
            onChange={(value) => setFileContent(value ?? '')}
          />
        ) : (
          <Editor
            height="100%"
            beforeMount={(monaco) => applyActiveMonacoTheme(monaco, monacoThemeName)}
            theme={monacoThemeName}
            path={payload.tab.path}
            language={payload.tab.language ?? 'plaintext'}
            value={fileContent}
            onChange={(value) => setFileContent(value ?? '')}
            options={{
              minimap: { enabled: false },
              'semanticHighlighting.enabled': true,
              fontSize: 13,
              automaticLayout: true,
            }}
          />
        )}
      </div>
    </div>
  )
}
