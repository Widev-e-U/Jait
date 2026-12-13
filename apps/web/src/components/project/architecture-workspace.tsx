import { LazyContent, lazyContent } from '@/components/app-shell/lazy-content'
import { useState } from 'react'
import { Braces, GitBranch, Map as MapIcon } from 'lucide-react'
import { FloorplanMap } from './floorplan-map'
const CodeGraphPanel = lazyContent(() => import('./code-graph-panel').then((module) => ({ default: module.CodeGraphPanel })))

export interface ArchitectureWorkspaceProps {
  projectRoot?: string | null
  theme?: 'dark' | 'light'
}

type WorkspaceTab = 'overview' | 'graph' | 'query'

const TABS: Array<{ id: WorkspaceTab; label: string; icon: typeof MapIcon }> = [
  { id: 'overview', label: 'Floor plan', icon: MapIcon },
  { id: 'graph', label: 'Code Graph', icon: GitBranch },
  { id: 'query', label: 'Query', icon: Braces },
]

export function ArchitectureWorkspace({ projectRoot, theme }: ArchitectureWorkspaceProps) {
  const [activeTab, setActiveTab] = useState<WorkspaceTab>('overview')

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex h-9 shrink-0 items-end gap-1 border-b bg-muted/20 px-2 pt-1">
        {TABS.map(({ id, label, icon: Icon }) => (
          <button
            key={id}
            type="button"
            onClick={() => setActiveTab(id)}
            className={`flex h-8 items-center gap-1.5 rounded-t-md border border-b-0 px-3 text-xs transition-colors ${activeTab === id ? 'border-border bg-background text-foreground' : 'border-transparent text-muted-foreground hover:bg-muted/50 hover:text-foreground'}`}
          >
            <Icon className="h-3.5 w-3.5" />
            {label}
          </button>
        ))}
      </div>
      <div className="min-h-0 flex-1">
        {activeTab === 'overview' ? (
          <FloorplanMap projectRoot={projectRoot} theme={theme} />
        ) : (
          <LazyContent name="Code graph" variant="section" className="h-full">
            <CodeGraphPanel
              projectRoot={projectRoot}
              mode={activeTab === 'graph' ? 'graph' : 'query'}
              theme={theme}
            />
          </LazyContent>
        )}
      </div>
    </div>
  )
}
