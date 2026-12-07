import { ExternalLink, Loader2, Maximize2, Minimize2, X } from 'lucide-react'
import { Suspense, type RefObject } from 'react'

import { ErrorBoundary } from '@/components/error-boundary'
import { ProjectPanel } from '@/components/project/lazy-project-panel'
import { TerminalTabs, TerminalView } from '@/components/terminal'
import type { ProviderId } from '@/lib/agents-api'
import type { ActiveProjectState } from '@/lib/active-project'

interface DeveloperWorkspacePanesProps {
  activeProject: ActiveProjectState
  activeProjectId: string | null
  activeProjectFileId: string | null
  activeProjectRoot: string | null
  activeSessionId: string | null
  activeTerminalId: string | null
  architectureDiagram: string | null
  architectureGenerating: boolean
  architectureRequest: unknown
  changedPaths: string[]
  chatCollapsed: boolean
  chatProvider: ProviderId
  cliModel: string | null
  devPreviewTarget: string | null
  fsWatcherPayload: unknown
  fsWatcherVersion: number
  isMobile: boolean
  mobileTreeTab: 'files' | 'git'
  previewProjectRoot: string | null
  projectFiles: unknown[]
  projectPreviewRequest: unknown
  projectRef: RefObject<any>
  projectRestoreRef: RefObject<any>
  projectStateReady: boolean
  projectTabsState: unknown
  projectTerminals: unknown[]
  showDesktopProject: boolean
  showMobileProjectFullscreen: boolean
  showMobileTerminalFullscreen: boolean
  showProjectEditor: boolean
  showProjectTree: boolean
  showTerminal: boolean
  sourceControlRefreshSignal: number
  terminalColumnWidth: number
  terminalFullscreen: boolean
  terminalHeight: number
  terminalHeightBeforeFullscreenRef: RefObject<number>
  terminalShells: unknown[]
  terminalViewRef: RefObject<any>
  token: string | null
  onActiveProjectFileChange: (fileId: string | null) => void
  onApplyDiff: (filePath: string, resultContent: string) => void | Promise<void>
  onArchitectureOpenChange: (open: boolean) => void
  onArchitectureRenderResult: (result: any) => void
  onAvailableFilesChange: (files: any) => void
  onCloseTerminal: () => void
  onCreateTerminal: (shell?: string) => void
  onDetachTerminal: (terminalId: string) => void
  onFileDrop: (files: FileList | File[]) => void
  onGenerateArchitecture: () => void
  onKillTerminal: (terminalId: string) => void
  onPreviewOpenChange: (state: { open: boolean; target: string | null }) => void
  onReferenceFile: (file: any) => void
  onReferenceFileSelection: (file: any, selection: string, startLine: number, endLine: number) => void
  onReferencePreviewElement: (element: any) => void
  onReferenceTerminalSelection: (terminalId: string, selection: string, projectRoot?: string | null, startLine?: number, endLine?: number) => void
  onSetChatCollapsed: (collapsed: boolean) => void
  onSetMobileTreeTab: (tab: 'files' | 'git') => void
  onSetTerminalFullscreen: (fullscreen: boolean) => void
  onSetTerminalHeight: (height: number) => void
  onTabsStateChange: (state: any) => void
  onTerminalColumnDragStart: (event: React.MouseEvent<HTMLDivElement>) => void
  onTerminalDragStart: (event: React.MouseEvent<HTMLDivElement>) => void
  onTerminalSelect: (terminalId: string) => void
  onToggleProjectEditor: () => void
  onToggleProjectTree: () => void
  savedPanelSize?: number | null
  savedTreeSize?: number | null
  sidebarWidth?: number | null
  onSidebarWidthChange?: (width: number) => void
  onLayoutSizeChange?: (panelSize: number, treeSize: number) => void
}

export function DeveloperWorkspacePanes({
  activeProject,
  activeProjectId,
  activeProjectFileId,
  activeProjectRoot,
  activeSessionId,
  activeTerminalId,
  architectureDiagram,
  architectureGenerating,
  architectureRequest,
  changedPaths,
  chatCollapsed,
  chatProvider,
  cliModel,
  devPreviewTarget,
  fsWatcherPayload,
  fsWatcherVersion,
  isMobile,
  mobileTreeTab,
  previewProjectRoot,
  projectFiles,
  projectPreviewRequest,
  projectRef,
  projectRestoreRef,
  projectStateReady,
  projectTabsState,
  projectTerminals,
  showDesktopProject,
  showMobileProjectFullscreen,
  showMobileTerminalFullscreen,
  showProjectEditor,
  showProjectTree,
  showTerminal,
  sourceControlRefreshSignal,
  terminalColumnWidth,
  terminalFullscreen,
  terminalHeight,
  terminalHeightBeforeFullscreenRef,
  terminalShells,
  terminalViewRef,
  token,
  onActiveProjectFileChange,
  onApplyDiff,
  onArchitectureOpenChange,
  onArchitectureRenderResult,
  onAvailableFilesChange,
  onCloseTerminal,
  onCreateTerminal,
  onDetachTerminal,
  onFileDrop,
  onGenerateArchitecture,
  onKillTerminal,
  onPreviewOpenChange,
  onReferenceFile,
  onReferenceFileSelection,
  onReferencePreviewElement,
  onReferenceTerminalSelection,
  onSetChatCollapsed,
  onSetMobileTreeTab,
  onSetTerminalFullscreen,
  onSetTerminalHeight,
  onTabsStateChange,
  onTerminalColumnDragStart,
  onTerminalDragStart,
  onTerminalSelect,
  onToggleProjectEditor,
  onToggleProjectTree,
  savedPanelSize,
  savedTreeSize,
  sidebarWidth,
  onSidebarWidthChange,
  onLayoutSizeChange,
}: DeveloperWorkspacePanesProps) {
  const shouldShowDesktopPanes = !isMobile && (showDesktopProject || showTerminal)
  const shouldShowProject = showDesktopProject && Boolean(activeProject)
  const shouldShowMobileProject = showMobileProjectFullscreen && Boolean(activeProject)

  const renderProjectPanel = (mobile = false) => (
    <div className={mobile ? 'relative flex h-full min-h-0 flex-col' : 'relative flex min-h-0 flex-1 flex-col'}>
    {activeProject?.opening && (
      <div className="pointer-events-none absolute inset-x-0 top-3 z-20 flex justify-center px-4">
        <div role="status" className="flex max-w-full items-center gap-2 rounded-full border border-border bg-background/90 px-3 py-1.5 text-xs text-muted-foreground shadow-sm backdrop-blur">
          <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin" />
          <span className="truncate">Opening project…</span>
        </div>
      </div>
    )}
    <ErrorBoundary
      name="Editor project"
      variant="section"
      className="flex-1 min-h-0"
      resetKeys={[activeProject?.projectRoot, showProjectTree, showProjectEditor, mobileTreeTab]}
    >
      <Suspense fallback={<div role="status" className="p-3 text-sm text-muted-foreground">Loading project panel…</div>}>
        <ProjectPanel
          key={activeProjectId ?? `${activeProject?.nodeId ?? 'gateway'}:${activeProject?.projectRoot ?? 'project'}`}
          ref={projectRef}
          autoOpenRemotePath={activeProject?.opening ? null : activeProject?.projectRoot ?? null}
          surfaceId={activeProject?.surfaceId || null}
          projectNodeId={activeProject?.nodeId ?? null}
          files={projectFiles as any}
          activeFileId={activeProjectFileId}
          onActiveFileChange={onActiveProjectFileChange}
          onFileDrop={onFileDrop}
          onReferenceFile={onReferenceFile}
          onReferenceSelection={onReferenceFileSelection}
          onReferencePreviewElement={onReferencePreviewElement}
          onAvailableFilesChange={onAvailableFilesChange}
          showTree={showProjectTree}
          showEditor={showProjectEditor}
          onToggleTree={onToggleProjectTree}
          onToggleEditor={onToggleProjectEditor}
          treeTab={mobileTreeTab}
          onTreeTabChange={onSetMobileTreeTab}
          changedPaths={changedPaths}
          fsWatcherVersion={fsWatcherVersion}
          fsWatcherPayload={fsWatcherPayload as any}
          sourceControlRefreshSignal={sourceControlRefreshSignal}
          isMobile={mobile || undefined}
          savedTabsState={projectTabsState as any}
          stateReady={projectStateReady}
          previewRequest={projectPreviewRequest as any}
          onTabsStateChange={onTabsStateChange}
          onPreviewOpenChange={onPreviewOpenChange}
          previewSessionId={activeSessionId}
          previewToken={token}
          previewProjectRoot={previewProjectRoot}
          previewInitialTarget={devPreviewTarget}
          architectureDiagram={architectureDiagram}
          architectureGenerating={architectureGenerating}
          architectureRequest={architectureRequest as any}
          onArchitectureOpenChange={onArchitectureOpenChange}
          onArchitectureRenderResult={onArchitectureRenderResult as any}
          onGenerateArchitecture={onGenerateArchitecture}
          onApplyDiff={onApplyDiff as any}
          provider={chatProvider}
          cliModel={cliModel}
          onMaxCollapsedChange={mobile ? undefined : onSetChatCollapsed}
          restoreRef={mobile ? undefined : projectRestoreRef}
          savedPanelSize={mobile ? undefined : savedPanelSize}
          savedTreeSize={mobile ? undefined : savedTreeSize}
          sidebarWidth={mobile ? undefined : sidebarWidth}
          onSidebarWidthChange={mobile ? undefined : onSidebarWidthChange}
          onLayoutSizeChange={mobile ? undefined : onLayoutSizeChange}
        />
      </Suspense>
    </ErrorBoundary>
    </div>
  )

  const renderTerminalBody = () => activeTerminalId ? (
    <ErrorBoundary name="Terminal" variant="section" className="flex-1 min-h-0" resetKeys={[activeTerminalId, activeProjectRoot]}>
      <TerminalView
        ref={terminalViewRef}
        terminalId={activeTerminalId}
        className="flex-1 min-h-0"
        token={token}
        projectRoot={activeProjectRoot ?? undefined}
        onReferenceSelection={onReferenceTerminalSelection}
      />
    </ErrorBoundary>
  ) : (
    <div className="flex items-center justify-center flex-1 text-sm text-muted-foreground">
      <button
        onClick={() => onCreateTerminal()}
        className="hover:text-foreground transition-colors"
      >
        + New Terminal
      </button>
    </div>
  )

  return (
    <>
      {shouldShowDesktopPanes && (
        <div
          className={`relative flex min-h-0 flex-col ${!showDesktopProject && showTerminal ? 'flex-1 min-w-0' : chatCollapsed ? 'flex-1 min-w-0' : 'shrink-0'}`}
          style={!showDesktopProject && showTerminal ? { width: terminalColumnWidth, maxWidth: '70vw' } : undefined}
        >
          {!showDesktopProject && showTerminal && (
            <div
              onMouseDown={onTerminalColumnDragStart}
              className="absolute inset-y-0 right-0 w-3 translate-x-1/2 cursor-col-resize touch-none sash-handle z-10"
            />
          )}
          {shouldShowProject && (
            <div className="flex min-h-0 flex-1">
              {renderProjectPanel()}
            </div>
          )}
          {showTerminal && !isMobile && (
            <div className={`flex min-h-0 flex-col bg-background ${terminalFullscreen ? 'absolute inset-0 z-20 border-r' : `relative border-r border-t ${showDesktopProject ? 'shrink-0' : 'flex-1'}`}`} style={terminalFullscreen || !showDesktopProject ? undefined : { height: terminalHeight }}>
              {!terminalFullscreen && (
                <div
                  onMouseDown={onTerminalDragStart}
                  className="absolute inset-x-0 top-0 h-3 -translate-y-1/2 cursor-row-resize touch-none sash-handle sash-handle-horizontal z-20"
                />
              )}
              <TerminalTabs
                terminals={projectTerminals as any}
                activeTerminalId={activeTerminalId}
                onSelect={onTerminalSelect}
                onCreate={(shell) => onCreateTerminal(shell)}
                onKill={onKillTerminal}
                onDetach={onDetachTerminal}
                availableShells={terminalShells as any}
                toolbarActions={<>
                  {showDesktopProject && (
                    <button
                      onClick={() => {
                        if (terminalFullscreen) {
                          onSetTerminalFullscreen(false)
                          onSetTerminalHeight(terminalHeightBeforeFullscreenRef.current)
                        } else {
                          terminalHeightBeforeFullscreenRef.current = terminalHeight
                          onSetTerminalFullscreen(true)
                        }
                      }}
                      className="rounded p-1 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
                      aria-label={terminalFullscreen ? 'Exit fullscreen' : 'Fullscreen terminal'}
                    >
                      {terminalFullscreen ? <Minimize2 className="h-4 w-4" /> : <Maximize2 className="h-4 w-4" />}
                    </button>
                  )}
                  <button
                    onClick={() => { if (activeTerminalId) onDetachTerminal(activeTerminalId) }}
                    disabled={!activeTerminalId}
                    className="rounded p-1 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground disabled:opacity-50"
                    aria-label="Open terminal in new window"
                  >
                    <ExternalLink className="h-4 w-4" />
                  </button>
                  <button
                    onClick={onCloseTerminal}
                    className="rounded p-1 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
                    aria-label="Close terminal panel"
                  >
                    <X className="h-4 w-4" />
                  </button>
                </>}
              />
              {renderTerminalBody()}
            </div>
          )}
        </div>
      )}

      {showMobileTerminalFullscreen && (
        <section className="flex flex-1 min-h-0 flex-col overflow-hidden border-b bg-background pt-16">
          <TerminalTabs
            terminals={projectTerminals as any}
            activeTerminalId={activeTerminalId}
            onSelect={onTerminalSelect}
            onCreate={(shell) => onCreateTerminal(shell)}
            onKill={onKillTerminal}
            availableShells={terminalShells as any}
            toolbarActions={
              <button
                onClick={onCloseTerminal}
                className="rounded p-1 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
                aria-label="Close terminal panel"
              >
                <X className="h-4 w-4" />
              </button>
            }
          />
          {renderTerminalBody()}
        </section>
      )}

      {shouldShowMobileProject && (
        <section className="flex-1 min-h-0 overflow-hidden border-b bg-background pt-16">
          {renderProjectPanel(true)}
        </section>
      )}
    </>
  )
}
