import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { Message } from './message'
import { personaProviderDisplay } from './persona-provider-chip'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'

const persona = { id: 'speaker-a', name: 'Captain <Standup>', avatar: 'creature-2', providerId: 'codex', model: 'saved-model' }

describe('saved agent message header', () => {
  it('renders the saved name, avatar, provider and model with escaped profile text', () => {
    const markup = renderToStaticMarkup(<ConfirmDialogProvider><Message role="assistant" content="Response" persona={persona} /></ConfirmDialogProvider>)
    expect(markup).toContain('data-persona-agent-id="speaker-a"')
    expect(markup).toContain('Captain &lt;Standup&gt;')
    expect(markup).toContain('saved-model')
    expect(markup).toContain('agent-creature')
    expect(markup).toContain('data-persona-bubble')
    expect(markup).toContain('Codex')
  })
  it('shows a scoped Jait model decoded like the composer provider select', () => {
    const scoped = { ...persona, providerId: 'jait', model: 'jait://opencode-go/6aa9259d-6341-480d-87c1-efc3d269cd31/muse-ember-1.1-free%23max' }
    const markup = renderToStaticMarkup(<ConfirmDialogProvider><Message role="assistant" content="Response" persona={scoped} /></ConfirmDialogProvider>)
    expect(markup).toContain('opencode-go · muse-ember-1.1-free#max')
    expect(markup).not.toContain('%23max')
  })
  it('links an invited reply to the originating work thread', () => {
    const markup = renderToStaticMarkup(<ConfirmDialogProvider><Message role="assistant" content="Response" persona={{ ...persona, sourceThreadId: 'thread #1', sourceSessionId: 'source' }} /></ConfirmDialogProvider>)
    expect(markup).toContain('href="/threads?threadId=thread%20%231"')
    expect(markup).toContain('aria-label="Open Captain &lt;Standup&gt;’s work thread"')
  })

  it('links to the source conversation when a work thread is unavailable', () => {
    const markup = renderToStaticMarkup(<ConfirmDialogProvider><Message role="assistant" content="Response" persona={{ ...persona, sourceSessionId: 'source' }} /></ConfirmDialogProvider>)
    expect(markup).toContain('href="/chat?sessionId=source"')
    expect(markup).toContain('aria-label="Open Captain &lt;Standup&gt;’s conversation"')
  })

  it('does not attribute ordinary assistant messages to an agent', () => {
    const markup = renderToStaticMarkup(<ConfirmDialogProvider><Message role="assistant" content="Response" /></ConfirmDialogProvider>)
    expect(markup).not.toContain('data-persona-agent-id')
    expect(markup).not.toContain('data-persona-bubble')
  })
})

describe('personaProviderDisplay', () => {
  it('keeps a plain provider and model verbatim', () => {
    expect(personaProviderDisplay({ providerId: 'codex', model: 'saved-model' })).toEqual({
      providerLabel: 'Codex',
      modelLabel: 'saved-model',
      rawLabel: 'codex · saved-model',
      ariaLabel: 'Provider Codex, model saved-model',
    })
  })
  it('decodes scoped Jait model ids but preserves the raw pair for the tooltip', () => {
    const display = personaProviderDisplay({ providerId: 'jait', model: 'jait://opencode-go/6aa9259d-6341-480d-87c1-efc3d269cd31/muse-ember-1.1-free%23max' })
    expect(display.providerLabel).toBe('Jait')
    expect(display.modelLabel).toBe('opencode-go · muse-ember-1.1-free#max')
    expect(display.rawLabel).toBe('jait · jait://opencode-go/6aa9259d-6341-480d-87c1-efc3d269cd31/muse-ember-1.1-free%23max')
  })
  it('prefers the resolved account label and falls back to Default model', () => {
    expect(personaProviderDisplay({ providerId: 'codex', model: null }, 'Codex: Work').providerLabel).toBe('Codex: Work')
    expect(personaProviderDisplay({ providerId: 'codex', model: null }).modelLabel).toBe('Default')
    expect(personaProviderDisplay({ providerId: 'codex', model: null }).rawLabel).toBe('codex · Default model')
  })
})
