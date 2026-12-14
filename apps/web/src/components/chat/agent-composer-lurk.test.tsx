import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { AgentComposerLurk } from './agent-composer-lurk'

const james = { name: 'James', avatar: 'Nova' }
const composer = <div data-testid="chat-composer">Message James…</div>

describe('AgentComposerLurk', () => {
  it('leaves the composer untouched when no agent is addressed', () => {
    expect(renderToStaticMarkup(<AgentComposerLurk running={false}>{composer}</AgentComposerLurk>))
      .toBe('<div data-testid="chat-composer">Message James…</div>')
  })

  it('puts the agent behind the composer instead of in a column beside it', () => {
    const html = renderToStaticMarkup(<AgentComposerLurk agent={james} running={false}>{composer}</AgentComposerLurk>)
    expect(html).toMatch(/^<div data-testid="agent-chat-composer" class="agent-composer-lurk"><span aria-hidden="true" data-agent-lurker="" class="agent-composer-lurker"><span data-agent-lurker-sprite="" class="agent-composer-lurker-sprite"><svg [^>]*class="agent-creature /)
    // Painted first, so the composer card covers the creature's lower body.
    expect(html.indexOf('data-agent-lurker')).toBeLessThan(html.indexOf('data-testid="chat-composer"'))
    expect(html).toContain('<div class="agent-composer-lurk-cover"><div data-testid="chat-composer">')
    expect(html).not.toContain('grid-cols')
  })

  it('renders an interactive button when clicking the agent opens its panel', () => {
    const html = renderToStaticMarkup(
      <AgentComposerLurk agent={james} running={false} panelOpen={false} onAgentClick={vi.fn()}>
        {composer}
      </AgentComposerLurk>,
    )
    expect(html).toContain('<button type="button" data-agent-lurker="" data-panel-open="false" aria-expanded="false" aria-label="Open James panel"')
    expect(html).toContain('agent-composer-lurker-interactive')
    expect(html).toContain('data-agent-lurker-sprite=""')
  })

  it('reflects open panel state in button attributes', () => {
    const html = renderToStaticMarkup(
      <AgentComposerLurk agent={james} running={false} panelOpen onAgentClick={vi.fn()}>
        {composer}
      </AgentComposerLurk>,
    )
    expect(html).toContain('data-panel-open="true"')
    expect(html).toContain('aria-expanded="true"')
    expect(html).toContain('aria-label="Close James panel"')
  })

  it('keeps the working motion but drops the badge the card would cover', () => {
    const html = renderToStaticMarkup(<AgentComposerLurk agent={james} running>{composer}</AgentComposerLurk>)
    expect(html).toContain('agent-creature-working')
    expect(html).not.toContain('data-agent-state')
  })
})
