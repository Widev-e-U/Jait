import { describe, expect, it } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'

import { TooltipProvider } from '@/components/ui/tooltip'
import { createMessageStream } from '@/lib/message-stream'
import { AssistantBody } from './assistant-body'

describe('AssistantBody message-part reveal', () => {
  it('height-reveals text, error, and steering segments', () => {
    const markup = renderToStaticMarkup(
      <AssistantBody
        segments={[
          { type: 'text', content: 'Answer text' },
          { type: 'error', content: 'Something failed' },
          { type: 'steering', content: 'Try another path' },
        ]}
      />,
    )

    expect(markup.match(/class="chat-message-part-reveal"/g)).toHaveLength(3)
    expect(markup.match(/chat-message-part-reveal-inner/g)).toHaveLength(3)
  })

  it('renders a steering segment whose image payload was stripped for size', () => {
    const markup = renderToStaticMarkup(
      <AssistantBody
        segments={[
          {
            type: 'steering',
            content: 'Look at this screenshot',
            attachments: [{ name: 'shot.png', mimeType: 'image/png', data: '' }],
          },
        ]}
      />,
    )

    expect(markup).toContain('Look at this screenshot')
    expect(markup).toContain('shot.png')
    expect(markup).not.toContain('<img')
  })

  it('renders persisted text fragments together across Markdown tokens', () => {
    const markup = renderToStaticMarkup(
      <AssistantBody segments={[
        { type: 'text', content: 'I' },
        { type: 'text', content: '’ll **trace' },
        { type: 'text', content: ' this**.' },
        { type: 'terminal_notice', content: 'Command finished' },
        { type: 'text', content: 'Done.' },
      ]} />,
    )

    expect(markup).toContain('I’ll <strong>trace this</strong>.')
    expect(markup.match(/data-message-from="assistant"/g)).toHaveLength(2)
  })

  it('height-reveals the empty streaming indicator', () => {
    const markup = renderToStaticMarkup(
      <AssistantBody segments={[]} isStreaming />,
    )

    expect(markup).toContain('class="chat-message-part-reveal"')
    expect(markup).toContain('chat-message-part-reveal-inner')
  })
})


describe('AssistantBody error retry', () => {
  const error = { type: 'error' as const, content: 'The model provider is experiencing issues (502). Please try again later.' }

  it('offers Retry for a final provider error when a handler is available', () => {
    const markup = renderToStaticMarkup(<AssistantBody segments={[error]} onTryContinue={() => {}} />)
    expect(markup).toContain('Retry</button>')
    expect(markup).not.toContain('disabled=""')
  })

  it.each([{ isContinuing: true }, { isStreaming: true }])('disables Retry while busy: %j', (busy) => {
    const markup = renderToStaticMarkup(<AssistantBody segments={[error]} onTryContinue={() => {}} {...busy} />)
    expect(markup).toContain('disabled=""')
  })

  it('does not offer Retry without a handler or after a later response', () => {
    expect(renderToStaticMarkup(<AssistantBody segments={[error]} />)).not.toContain('Retry</button>')
    expect(renderToStaticMarkup(<AssistantBody segments={[error, { type: 'text', content: 'Recovered' }]} onTryContinue={() => {}} />)).not.toContain('Retry</button>')
  })
})

describe('AssistantBody provider retry notice', () => {
  it('renders the retry attempt, wait, and provider detail', () => {
    const markup = renderToStaticMarkup(
      <AssistantBody
        isStreaming
        segments={[{
          type: 'provider_retry',
          content: 'Rate limited — retrying in 4s (attempt 3 of 5)…',
          attempt: 3,
          maxAttempts: 5,
          delayMs: 4000,
          retryAt: Date.now() - 1000,
          reason: 'rate_limit',
          detail: 'Rate limit exceeded. Please try again later.',
        }]}
      />,
    )
    expect(markup).toContain('retrying in 4s')
    expect(markup).toContain('attempt 3 of 5')
    expect(markup).toContain('Rate limit exceeded')
    expect(markup).toContain('data-provider-retry')
  })
})

describe('chained browser actions', () => {
  it.each([undefined, 'jait'])('renders each step once after a failed chain with provider %s', provider => {
    const stream = createMessageStream()
    stream.pushToolStart('chain', 'tools.execute', { code: 'return call("browser.open", #{});' })
    stream.pushToolStart('open', 'browser.open', {}, 'chain')
    stream.pushToolResult('open', true, 'Opened', { title: 'Sample page', documentUrl: 'https://example.test/guide' }, 'chain')
    stream.pushToolStart('type', 'browser.type', { selector: '#field', text: '[provided text]' }, 'chain')
    stream.pushToolResult('type', false, 'Browser action unavailable', undefined, 'chain')
    stream.pushToolResult('chain', false, 'Stopped', undefined)

    const { toolCalls, segments } = stream.snapshot()
    const markup = renderToStaticMarkup(
      <TooltipProvider><AssistantBody provider={provider} toolCalls={toolCalls} segments={segments} /></TooltipProvider>,
    )
    expect(markup.match(/aria-label="Browser activity"/g)).toHaveLength(2)
    expect(markup).toContain('Sample page')
    expect(markup).toContain('Browser action unavailable')
    expect(markup).not.toContain('[provided text]')
    expect(markup).not.toContain('animate-spin')
  })
})

describe('AssistantBody long tool history', () => {
  it('groups adjacent Jait tool rounds while preserving the boundary at assistant text', () => {
    const calls = ['a', 'b', 'c', 'd'].map(callId => ({
      callId, tool: 'file.read', args: { path: `${callId}.txt` }, startedAt: 1,
      status: 'success' as const,
    }))
    const groups = calls.map(({ callId }) => ({ type: 'toolGroup' as const, callIds: [callId] }))
    const markup = renderToStaticMarkup(
      <AssistantBody provider="jait" toolCalls={calls} segments={[
        ...groups.slice(0, 3), { type: 'text', content: 'Updated and verified.' }, groups[3],
      ]} />,
    )
    expect(markup).toContain('3 read tool calls')
    expect(markup).toContain('Updated and verified.')
    expect(markup).toContain('d.txt')
  })

  it('only defers older finished groups, keeping approvals, live calls and the newest three ready', () => {
    const calls = Array.from({ length: 7 }, (_, i) => ({
      callId: `call-${i}`, tool: 'file.read', args: { path: `${i}.ts` }, startedAt: 1,
      status: i === 1 ? 'running' as const : 'success' as const,
      approvalState: i === 2 ? 'pending' as const : undefined,
    }))
    const segments = calls.map(({ callId }) => ({ type: 'toolGroup' as const, callIds: [callId] }))
    const markup = renderToStaticMarkup(
      <AssistantBody segments={segments} toolCalls={calls}
        renderInlineSecretPrompt={call => call.callId === 'call-3' ? <span>Enter secret</span> : null} />,
    )
    expect(markup.match(/Show earlier tool calls/g)).toHaveLength(1)
    expect(markup).toContain('Enter secret')
  })
})
