import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'

import { ManagerRepositoryPanel } from './manager-thread-ui'
import type { AutomationRepository } from '@/lib/automation-repositories'

function repo(overrides: Partial<AutomationRepository>): AutomationRepository {
  return {
    id: 'repo-1',
    name: 'Barkeeper PC',
    defaultBranch: 'main',
    localPath: '/home/jakob/Barkeeper PC',
    source: 'local',
    ...overrides,
  }
}

function renderPanel(repositories: AutomationRepository[], selectedRepoId: string | null = 'repo-1') {
  return renderToStaticMarkup(
    <ManagerRepositoryPanel
      repositories={repositories}
      selectedRepoId={selectedRepoId}
      onSelect={vi.fn()}
      onAddRepository={vi.fn()}
      onRemoveRepository={vi.fn()}
      onOpenStrategy={vi.fn()}
      onOpenPlan={vi.fn()}
    />,
  )
}

describe('ManagerRepositoryPanel', () => {
  it('lists each repository on a single line without gateway or provider detail', () => {
    const markup = renderPanel([
      repo({ id: 'repo-1', name: 'Barkeeper PC' }),
      repo({ id: 'repo-2', name: 'Barkeeper', source: 'shared', localPath: '/srv/Barkeeper' }),
    ])

    expect(markup).toContain('aria-label="Repositories"')
    expect(markup).toContain('title="Barkeeper PC"')
    expect(markup).toContain('>main</span>')
    expect(markup).toContain('Shared')
    expect(markup).toContain('aria-label="Actions for Barkeeper PC"')
    expect(markup).toContain('aria-pressed="true"')
    expect(markup).not.toContain('Gateway')
    expect(markup).not.toContain('OpenCode')
    expect(markup).not.toContain('Codex')
    expect(markup).not.toContain('Offline')
  })

  it('shows the empty state with an add action', () => {
    const markup = renderPanel([], null)

    expect(markup).toContain('No repositories yet.')
    expect(markup).toContain('Add one')
  })
})
