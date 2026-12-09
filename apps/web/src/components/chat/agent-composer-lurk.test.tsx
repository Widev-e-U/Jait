import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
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
    expect(html).toMatch(/^<div data-testid="agent-chat-composer" class="agent-composer-lurk"><span aria-hidden="true" data-agent-lurker="" class="agent-composer-lurker"><svg [^>]*class="agent-creature /)
    // Painted first, so the composer card covers the creature's lower body.
    expect(html.indexOf('data-agent-lurker')).toBeLessThan(html.indexOf('data-testid="chat-composer"'))
    expect(html).toContain('<div class="agent-composer-lurk-cover"><div data-testid="chat-composer">')
    expect(html).not.toContain('grid-cols')
  })

  it('keeps the working motion but drops the badge the card would cover', () => {
    const html = renderToStaticMarkup(<AgentComposerLurk agent={james} running>{composer}</AgentComposerLurk>)
    expect(html).toContain('agent-creature-working')
    expect(html).not.toContain('data-agent-state')
  })
})
