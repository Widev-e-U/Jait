import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { Message } from './message'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'

const persona = { id: 'speaker-a', name: 'Captain <Standup>', avatar: 'creature-2', providerId: 'codex', model: 'saved-model' }

describe('saved agent message header', () => {
  it('renders the saved name, avatar, provider and model with escaped profile text', () => {
    const markup = renderToStaticMarkup(<ConfirmDialogProvider><Message role="assistant" content="Response" persona={persona} /></ConfirmDialogProvider>)
    expect(markup).toContain('data-persona-agent-id="speaker-a"')
    expect(markup).toContain('Captain &lt;Standup&gt;')
    expect(markup).toContain('saved-model')
    expect(markup).toContain('agent-creature')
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
    expect(renderToStaticMarkup(<ConfirmDialogProvider><Message role="assistant" content="Response" /></ConfirmDialogProvider>)).not.toContain('data-persona-agent-id')
  })
})
