import { describe, expect, it } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'

import { AuthProvider } from '@/hooks/useAuth'
import { TooltipProvider } from '@/components/ui/tooltip'
import { PromptInput } from './prompt-input'

const baseProps = {
  value: 'watch the failing test',
  onChange: () => {},
  onSubmit: () => {},
}

describe('PromptInput send button while streaming', () => {
  it('defaults to steer and hides the other actions behind the caret menu', () => {
    const markup = renderToStaticMarkup(
      <PromptInput
        {...baseProps}
        isLoading
        onQueue={() => {}}
        onSteer={() => {}}
        onAskInParallel={() => {}}
      />,
    )

    // One primary button for the default action plus a caret for the rest.
    expect(markup).toContain('aria-label="Steer the running agent (Enter)"')
    expect(markup).toContain('aria-label="More send options"')
    expect(markup).not.toContain('aria-label="Add to queue (Enter)"')
    expect(markup).not.toContain('aria-label="Ask in parallel"')
    // Labels come from tooltips, not native title attributes.
    expect(markup).not.toContain('title="Steer the running agent (Enter)"')
    expect(markup).not.toContain('title="More send options"')
  })

  it('promotes steer to the primary button when the configured default is steer', () => {
    const markup = renderToStaticMarkup(
      <PromptInput
        {...baseProps}
        isLoading
        defaultStreamingAction="steer"
        onQueue={() => {}}
        onSteer={() => {}}
      />,
    )

    expect(markup).toContain('aria-label="Steer the running agent (Enter)"')
    expect(markup).toContain('aria-label="More send options"')
    expect(markup).not.toContain('aria-label="Add to queue (Enter)"')
  })

  it('keeps the queue-only fallback without a caret when no steer handler is provided', () => {
    const markup = renderToStaticMarkup(
      <PromptInput
        {...baseProps}
        isLoading
        onQueue={() => {}}
      />,
    )

    expect(markup).toContain('aria-label="Add to queue (Enter)"')
    expect(markup).not.toContain('aria-label="More send options"')
    expect(markup).not.toContain('aria-label="Steer the running agent (Enter)"')
  })

  it('renders the plain submit button when not loading', () => {
    const markup = renderToStaticMarkup(
      <PromptInput {...baseProps} />,
    )

    expect(markup).not.toContain('title="Steer the running agent (Enter)"')
    expect(markup).not.toContain('title="Add to queue"')
  })

  it('never offers steering for the thread target while streaming', () => {
    const markup = renderToStaticMarkup(
      <PromptInput
        {...baseProps}
        isLoading
        sendTarget="thread"
        onQueue={() => {}}
        onSteer={() => {}}
      />,
    )

    expect(markup).toContain('aria-label="Send message"')
    expect(markup).not.toContain('aria-label="Steer the running agent (Enter)"')
    expect(markup).not.toContain('aria-label="More send options"')
  })
})

describe('PromptInput footer selectors', () => {
  it('hides every selector when the values are passed without change handlers', () => {
    // Mirrors the parallel-chat panel regression: passing `mode`, `provider`,
    // `providerRuntimeMode`, `responseStyle` and `reasoningEffort` as values
    // without their `on*Change` callbacks collapsed the whole footer control
    // row, so the panel showed a composer with no buttons at all.
    const markup = renderToStaticMarkup(
      <PromptInput
        {...baseProps}
        mode="agent"
        provider="jait"
        providerRuntimeMode="full-access"
        responseStyle="concise"
        reasoningEffort="medium"
      />,
    )

    expect(markup).not.toContain('aria-label="Provider ')
    expect(markup).not.toContain('aria-label="Runtime:')
  })

  it('renders the footer selectors once their handlers are wired up', () => {
    const markup = renderToStaticMarkup(
      <PromptInput
        {...baseProps}
        mode="agent"
        onModeChange={() => {}}
        provider="jait"
        providerRuntimeMode="full-access"
        onProviderRuntimeModeChange={() => {}}
        responseStyle="concise"
        onResponseStyleChange={() => {}}
      />,
    )

    expect(markup).toContain('aria-label="Runtime:')
    // The provider/model selector needs an auth context, so it stays out of
    // this SSR test — the runtime selector alone proves the row renders.
    expect(markup).not.toContain('aria-label="Provider ')
  })

  it('replaces the provider selector with a disabled spinner while the chat provider is loading', () => {
    const markup = renderToStaticMarkup(
      <AuthProvider>
        <TooltipProvider>
          <PromptInput
            {...baseProps}
            mode="agent"
            onModeChange={() => {}}
            provider="jait"
            providerLoading
            onProviderChange={() => {}}
            cliModel="gpt-5"
            onCliModelChange={() => {}}
            providerRuntimeMode="full-access"
            onProviderRuntimeModeChange={() => {}}
          />
        </TooltipProvider>
      </AuthProvider>,
    )

    expect(markup).toContain('aria-label="Loading provider"')
    expect(markup).toContain('aria-busy="true"')
    expect(markup).toContain('loading-indicator')
    expect(markup).not.toContain('aria-label="Provider ')
    expect(markup).not.toContain('aria-label="Mode:')
  })
})
describe('PromptInput messenger composer row', () => {
  const messengerProps = {
    variant: 'messenger' as const,
    onChange: () => {},
    onSubmit: () => {},
    onVoiceInput: () => {},
    onVoiceStop: () => {},
    placeholder: 'Write a message…',
  }

  it('renders emoji and text input on the left with attach on the right', () => {
    const markup = renderToStaticMarkup(<PromptInput {...messengerProps} value="" />)
    const emoji = markup.indexOf('aria-label="Emoji"')
    const input = markup.indexOf('role="textbox"')
    const attach = markup.indexOf('aria-label="Attach files"')
    const mic = markup.indexOf('aria-label="Dictate"')
    expect(emoji).toBeGreaterThan(-1)
    expect(input).toBeGreaterThan(emoji)
    expect(attach).toBeGreaterThan(input)
    expect(mic).toBeGreaterThan(attach)
    // Each control appears exactly once — the assistant footer must not double up.
    expect(markup.split('aria-label="Attach files"')).toHaveLength(2)
    expect(markup.split('aria-label="Emoji"')).toHaveLength(2)
  })

  it('shows only the microphone while empty and adds send beside it once text is typed', () => {
    const empty = renderToStaticMarkup(<PromptInput {...messengerProps} value="" />)
    expect(empty).toContain('aria-label="Dictate"')
    expect(empty).not.toContain('aria-label="Send message"')

    const typed = renderToStaticMarkup(<PromptInput {...messengerProps} value="hi" />)
    expect(typed).toContain('aria-label="Dictate"')
    expect(typed).toContain('aria-label="Send message"')
    // Send stays on the trailing edge, after the mic.
    expect(typed.indexOf('aria-label="Send message"')).toBeGreaterThan(typed.indexOf('aria-label="Dictate"'))
  })
})

describe('PromptInput dictation meter', () => {
  it('renders exactly one voice meter and finish-dictation button while recording', () => {
    const markup = renderToStaticMarkup(
      <PromptInput
        {...baseProps}
        value=""
        onVoiceInput={() => {}}
        onVoiceStop={() => {}}
        voiceRecording
        voiceLevels={[0.1, 0.4, 0.8, 0.3]}
      />,
    )
    expect(markup.split('data-testid="composer-inline-voice-meter"')).toHaveLength(2)
    expect(markup.split('aria-label="Finish dictation"')).toHaveLength(2)
  })
})

describe('PromptInput edit attachments', () => {
  it('never renders a separate attachment bar for images or files', () => {
    const markup = renderToStaticMarkup(
      <PromptInput {...baseProps} initialAttachments={[
        { name: 'screen.png', mimeType: 'image/png', data: 'abc123', preview: 'data:image/png;base64,abc123' },
        { name: 'notes.txt', mimeType: 'text/plain', data: 'aGVsbG8=' },
      ]} />,
    )
    // Images and files hydrate as inline editor chips after mount, so the server markup has neither.
    expect(markup).not.toContain('data-attachment-list')
    expect(markup).not.toContain('Remove screen.png')
    expect(markup).not.toContain('Remove notes.txt')
  })
})
