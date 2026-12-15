import { useRef, useState } from 'react'
import { ArrowLeft, GitBranch, Map as MapIcon, Maximize, Minimize } from 'lucide-react'
import { LazyContent, lazyContent } from '@/components/app-shell/lazy-content'
import { Button } from '@/components/ui/button'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { cn } from '@/lib/utils'
import { FloorplanMap } from './floorplan-map'

const CodeGraphPanel = lazyContent(() => import('./code-graph-panel').then((module) => ({ default: module.CodeGraphPanel })))

export interface ArchitectureWorkspaceProps {
  projectRoot?: string | null
  theme?: 'dark' | 'light'
}

export interface ArchitectureViewControls {
  actionsContainer: HTMLElement | null
  menuContainer?: HTMLElement | null
}

type WorkspaceTab = 'overview' | 'graph'

export function ArchitectureWorkspace({ projectRoot, theme }: ArchitectureWorkspaceProps) {
  const [activeTab, setActiveTab] = useState<WorkspaceTab>('overview')
  const [queryOpen, setQueryOpen] = useState(false)
  const [fullscreen, setFullscreen] = useState(false)
  const [dialog, setDialog] = useState<HTMLDialogElement | null>(null)
  const fullscreenButton = useRef<HTMLButtonElement>(null)
  const modalOpen = useRef(false)
  const [actionsContainer, setActionsContainer] = useState<HTMLDivElement | null>(null)
  const fullscreenLabel = fullscreen ? 'Exit Architecture fullscreen' : 'Enter Architecture fullscreen'

  function toggleFullscreen() {
    if (!dialog) return
    // Keep the map iframe and graph canvas mounted while moving the surface to the browser's top layer.
    if (fullscreen) {
      if (modalOpen.current) {
        dialog.close()
        dialog.show()
        modalOpen.current = false
      }
      setFullscreen(false)
    } else {
      if (typeof dialog.showModal === 'function') {
        dialog.close()
        try {
          dialog.showModal()
          modalOpen.current = true
        } catch {
          // Some embedded hosts restrict native modal dialogs. Use the viewport layout there.
          dialog.open = true
        }
      }
      setFullscreen(true)
    }
    fullscreenButton.current?.focus()
  }

  function renderToolbar() {
    return (
      <div className="ui-panel-toolbar justify-between bg-background pl-1.5 pr-1">
        <TabsList aria-label="Architecture view" className="h-auto min-w-0 justify-start gap-0.5 overflow-x-auto bg-transparent p-0 scrollbar-none">
          <TabsTrigger value="overview" className="h-11 shrink-0 gap-1.5 rounded-md px-2 py-0 text-xs data-[state=active]:bg-accent data-[state=active]:shadow-none [@media(pointer:fine)]:h-8">
            <MapIcon aria-hidden="true" className="size-icon-sm" />
            Floor plan
          </TabsTrigger>
          <TabsTrigger value="graph" className="h-11 shrink-0 gap-1.5 rounded-md px-2 py-0 text-xs data-[state=active]:bg-accent data-[state=active]:shadow-none [@media(pointer:fine)]:h-8">
            <GitBranch aria-hidden="true" className="size-icon-sm" />
            Code graph
          </TabsTrigger>
        </TabsList>
        <div className="ml-auto flex shrink-0 items-center gap-0.5 text-muted-foreground">
          <div ref={setActionsContainer} className="flex items-center gap-0.5" />
          <Button ref={fullscreenButton} size="panel-icon" variant="ghost" onClick={toggleFullscreen} title={fullscreenLabel} aria-label={fullscreenLabel}>
            {fullscreen ? <Minimize aria-hidden="true" /> : <Maximize aria-hidden="true" />}
          </Button>
        </div>
      </div>
    )
  }

  const controls: ArchitectureViewControls = {
    actionsContainer,
    menuContainer: fullscreen ? dialog : undefined,
  }

  return (
    <dialog
      ref={setDialog}
      open
      role={fullscreen ? 'dialog' : 'region'}
      aria-label="Architecture"
      onCancel={(event) => {
        event.preventDefault()
        if (fullscreen) toggleFullscreen()
      }}
      onKeyDown={(event) => {
        if (event.key === 'Escape' && fullscreen && !modalOpen.current && !event.defaultPrevented) {
          event.stopPropagation()
          toggleFullscreen()
        }
      }}
      className={cn(
        'm-0 max-h-none max-w-none overflow-hidden border-0 bg-background p-0 text-foreground',
        fullscreen ? 'fixed inset-0 z-40 h-dvh w-full' : 'relative inset-auto h-full w-full',
      )}
    >
      <Tabs
        value={activeTab}
        onValueChange={(value) => {
          setActiveTab(value as WorkspaceTab)
          setQueryOpen(false)
        }}
        className="flex h-full min-h-0 flex-col"
      >
        {renderToolbar()}
        <TabsContent value={activeTab} className="mt-0 flex min-h-0 min-w-0 flex-1 flex-col">
          {activeTab === 'overview' ? (
            <FloorplanMap key={projectRoot} projectRoot={projectRoot} theme={theme} controls={controls} />
          ) : (
            <LazyContent name="Code graph" variant="section" className="flex min-h-0 flex-1 flex-col">
              <CodeGraphPanel
                key={projectRoot}
                projectRoot={projectRoot}
                mode={queryOpen ? 'query' : 'graph'}
                fullscreen={fullscreen}
                onQuery={() => setQueryOpen(true)}
                queryBack={(
                  <Button size="panel-icon" variant="ghost" aria-label="Back to code graph" title="Back to code graph" onClick={() => setQueryOpen(false)}>
                    <ArrowLeft aria-hidden="true" />
                  </Button>
                )}
                theme={theme}
                controls={controls}
              />
            </LazyContent>
          )}
        </TabsContent>
      </Tabs>
    </dialog>
  )
}
