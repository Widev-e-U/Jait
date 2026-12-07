import { lazy } from 'react'

export function loadProjectPanel() {
  return import('./project-panel')
}

export const ProjectPanel = lazy(() => loadProjectPanel().then(({ ProjectPanel }) => ({ default: ProjectPanel })))
