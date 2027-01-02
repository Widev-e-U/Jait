import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import {
  BackgroundSecretPrompt,
  BrowserHandoffPrompt,
  getActiveUserQuestion,
  shouldNotifyForUserQuestion,
  shouldPresentNativeUserQuestion,
} from './input-prompts'
import type { SecretInputRequest } from '@/lib/secret-input'

function backgroundRequest(overrides: Partial<SecretInputRequest> = {}): SecretInputRequest {
  return {
    id: 'secret-background',
    sessionId: 'session-background',
    title: 'Administrator password',
    prompt: 'Password to restart the Jait gateway',
    requestedBy: 'elevated.run',
    command: 'sudo systemctl restart jait',
    expiresAt: new Date(Date.now() + 60_000).toISOString(),
    status: 'pending',
    ...overrides,
  }
}

describe('BrowserHandoffPrompt', () => {
  it('disables all three choices while a reply is being submitted', () => {
    const prompt = (submitting: boolean) => renderToStaticMarkup(
      <BrowserHandoffPrompt message="Check the example" submitting={submitting} onRespond={async () => {}} />,
    )
    const pending = prompt(true)
    expect(pending).toContain('Check the example')
    expect(pending).toContain('Enter passwords directly in the browser')
    expect(pending.match(/<button[^>]*\sdisabled=""/g)).toHaveLength(3)
    expect(prompt(false)).not.toMatch(/<button[^>]*\sdisabled=""/)
  })
})

describe('BackgroundSecretPrompt', () => {
  it('offers opt-in storage and explicit password reuse for eligible prompts', () => {
    const render = (overrides: Partial<SecretInputRequest>) => renderToStaticMarkup(
      <BackgroundSecretPrompt request={backgroundRequest(overrides)} submitting={false}
        onSubmit={vi.fn(async () => {})} onCancel={vi.fn(async () => {})} onOpenChat={vi.fn()} />,
    )
    const markup = render({ rememberable: true, secretType: 'terminal-password', savedSecretId: 'saved' })
    expect(markup).toContain('Remember password if this command succeeds')
    expect(markup).toContain('Use saved password')
    expect(markup).not.toContain('checked=')
    expect(render({ prompt: 'Verification code:' })).not.toContain('Remember')
  })

  it('shows command context, a masked input, and a chat navigation action', () => {
    const markup = renderToStaticMarkup(
      <BackgroundSecretPrompt
        request={backgroundRequest()}
        submitting={false}
        onSubmit={vi.fn(async () => {})}
        onCancel={vi.fn(async () => {})}
        onOpenChat={vi.fn()}
      />,
    )

    expect(markup).toContain('Password needed in another chat')
    expect(markup).toContain('sudo systemctl restart jait')
    expect(markup).toContain('type="password"')
    expect(markup).toContain('Open chat')
    expect(markup).toContain('not sent to the model')
  })

  it('falls back to the requesting tool when no command is available', () => {
    const markup = renderToStaticMarkup(
      <BackgroundSecretPrompt
        request={backgroundRequest({ command: undefined })}
        submitting={false}
        onSubmit={vi.fn(async () => {})}
        onCancel={vi.fn(async () => {})}
        onOpenChat={vi.fn()}
      />,
    )

    expect(markup).toContain('elevated.run')
  })
})

describe('shouldPresentNativeUserQuestion', () => {
  it('opens questions in the Android presenter', () => {
    expect(shouldPresentNativeUserQuestion({
      hasAndroidPresenter: true,
    })).toBe(true)
  })

  it('keeps the inline prompt when no Android presenter exists', () => {
    expect(shouldPresentNativeUserQuestion({
      hasAndroidPresenter: false,
    })).toBe(false)
  })
})

describe('user question chat scoping', () => {
  const requests = [
    { id: 'question-other', sessionId: 'chat-other' },
    { id: 'question-active', sessionId: 'chat-active' },
  ]

  it('renders only the question belonging to the active chat', () => {
    expect(getActiveUserQuestion(requests, 'chat-active')?.id).toBe('question-active')
    expect(getActiveUserQuestion(requests, 'chat-missing')).toBeNull()
  })

  const agentQuestion = {
    sessionId: 'thread-1',
    requestedBy: 'user.ask',
    agentNotification: { title: 'James', agentName: 'James', agentAvatar: 'Nova', link: '/threads?threadId=thread-1' },
  }

  it('notifies for a saved agent question in a background thread', () => {
    expect(shouldNotifyForUserQuestion({
      request: agentQuestion,
      activeSessionId: 'chat-active',
      appIsBackgrounded: false,
    })).toBe(true)
  })

  it('alerts for ordinary chat questions while the app is backgrounded', () => {
    expect(shouldNotifyForUserQuestion({
      request: { sessionId: 'chat-other', requestedBy: 'user.ask' },
      activeSessionId: 'chat-active',
      appIsBackgrounded: true,
    })).toBe(true)
  })

  it('leaves room-only questions in the team room', () => {
    expect(shouldNotifyForUserQuestion({
      request: { sessionId: 'thread', roomId: 'room', requestedBy: 'user.ask' },
      activeSessionId: 'chat-active',
      appIsBackgrounded: true,
    })).toBe(false)
  })

  it('avoids a second alert for the agent question already visible inline', () => {
    expect(shouldNotifyForUserQuestion({
      request: agentQuestion,
      activeSessionId: agentQuestion.sessionId,
      appIsBackgrounded: false,
    })).toBe(false)
  })

  it('keeps browser handoff alerts available', () => {
    expect(shouldNotifyForUserQuestion({
      request: { sessionId: 'chat-other', requestedBy: 'browser.handoff' },
      activeSessionId: 'chat-active',
      appIsBackgrounded: false,
    })).toBe(true)
  })
})
