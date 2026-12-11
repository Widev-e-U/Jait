import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { AgentControlState } from '@/lib/agent-control-api'
import { AgentControlButton } from './agent-control-button'

const props = {
  state: { halted: false, reason: null, haltedAt: null, updatedAt: null },
  runningCount: 0,
  collapsed: true,
  placement: 'header' as const,
  onOpenAgents: () => {},
  onStopAll: () => {},
  onResume: () => {},
}

function render(avatars: string[], overrides: { placement?: 'sidebar' | 'header'; collapsed?: boolean; state?: AgentControlState } = {}) {
  return renderToStaticMarkup(<TooltipProvider><AgentControlButton {...props} {...overrides} avatars={avatars} /></TooltipProvider>)
}

describe('mobile agent controls', () => {
  it('shows a skeleton until avatars are available, then shows the avatars', () => {
    const loading = render([])
    expect(loading).toContain('data-agent-avatar-skeleton')
    expect(loading).not.toContain('agent-creature')
    expect(loading).toContain('aria-label="Agent controls"')

    const loaded = render(['aurora'])
    expect(loaded).not.toContain('data-agent-avatar-skeleton')
    expect(loaded).toContain('agent-creature')
  })

  it('shows only the heads when halted, with no amber background tint', () => {
    const halted = render(['aurora'], { collapsed: true, placement: 'sidebar', state: { halted: true, reason: 'Stopped by owner', haltedAt: null, updatedAt: null } })
    expect(halted).toContain('data-agent-control="halted"')
    expect(halted).not.toContain('bg-amber-500/5')
    expect(halted).toContain('agent-control-avatars-vertical')
  })

  it('animates the heads in both halted and ready states', () => {
    const css = readFileSync(fileURLToPath(new URL('./agent-control-button.css', import.meta.url)), 'utf8')
    expect(css).toContain('[data-agent-control] .team-avatar.team-avatar-stack.agent-control-avatars .agent-creature .agent-creature-eyes')
    expect(css).toContain('[data-agent-control] .team-avatar.team-avatar-stack.agent-control-avatars .agent-creature .agent-creature-body')
    expect(css).not.toContain('[data-agent-control="ready"]')
    expect(css).toContain('animation: agent-blink 6s infinite')
    expect(css).toContain('animation: agent-work 2.8s ease-in-out infinite')
  })
})
