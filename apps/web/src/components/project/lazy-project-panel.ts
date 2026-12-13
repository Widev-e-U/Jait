import { lazyContent } from '@/components/app-shell/lazy-content'

export function loadProjectPanel() {
  return import('./project-panel')
}

export const ProjectPanel = lazyContent(() => loadProjectPanel().then(({ ProjectPanel }) => ({ default: ProjectPanel })))
