import { describe, expect, it, vi } from 'vitest'
import { createElement, type ComponentProps } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'

const mocks = vi.hoisted(() => ({ approve: vi.fn(), refresh: vi.fn(), message: vi.fn() }))
vi.mock('@/lib/agents-api', () => ({ agentsApi: { approveToolCall: mocks.approve } }))
vi.mock('@/components/chat', () => ({
  Conversation: ({ children }: any) => children,
  Message: (props: any) => { mocks.message(props); return null },
  TodoList: () => null,
  MessageQueue: () => null,
  PromptInput: (props: any) => createElement('output', {
    'data-provider': props.provider,
    'data-model': props.cliModel ?? '',
    'data-effort': props.reasoningEffort ?? '',
    'data-runtime': props.providerRuntimeMode,
    'data-runtime-locked': String(Boolean(props.runtimeSelectorDisabled)),
    'data-locked': String(Boolean(props.controlsDisabled)),
    'data-steer': String(Boolean(props.onSteer)),
  }),
}))
vi.mock('@/components/manager/manager-thread-ui', () => ({
  ManagerRepoPicker: () => null,
  ManagerThreadListItem: () => null,
  getVisibleThreadPrState: () => null,
}))
vi.mock('./thread-approval-notice', () => ({ ThreadApprovalNotice: () => null }))
import { ThreadsPage } from './threads-page'

function render(
  selectedThread: Record<string, unknown> | null,
  messages: unknown[] = [],
  threadSelectionOverride?: Record<string, unknown> | null,
  automationOverrides?: Record<string, unknown>,
) {
  return renderToStaticMarkup(createElement(ThreadsPage, {
    automation: {
      selectedThread,
      selectedThreadTodos: [],
      repositories: [],
      threadPrStates: {},
      refreshSelectedThread: mocks.refresh,
      ...automationOverrides,
    },
    automationMessages: messages, managerThreads: [], selectedManagerQueue: [],
    availableFiles: [], availableSkills: [],
    chatProvider: 'jait', cliModel: 'default-model', chatReasoningEffort: 'low',
    chatProviderRuntimeMode: 'full-access', chatResponseStyle: 'normal',
    inputValueRef: { current: '' }, promptInputRef: { current: null }, inputVersion: 0,
    onSteerManagerMessage: () => {},
    threadSelectionOverride,
  } as unknown as ComponentProps<typeof ThreadsPage>))
}

describe('thread composer execution selection', () => {
  it.each(['running', 'idle', 'completed', 'interrupted'])('shows the selected %s thread rather than the project default', (status) => {
    const html = render({ id: 'codex-thread', status, providerId: 'codex-account', model: 'gpt-6', reasoningEffort: 'high' })
    expect(html).toContain('data-provider="codex-account"')
    expect(html).toContain('data-model="gpt-6"')
    expect(html).toContain('data-effort="high"')
    expect(html).not.toContain('data-runtime=')
  })

  it('locks the selection only while the thread is running', () => {
    const base = { id: 'codex-thread', providerId: 'codex-account', model: 'gpt-6', reasoningEffort: 'high' }
    expect(render({ ...base, status: 'running' })).toContain('data-locked="true"')
    for (const status of ['idle', 'completed', 'error', 'blocked', 'interrupted']) {
      expect(render({ ...base, status })).toContain('data-locked="false"')
    }
  })

  it('shows a stopped thread picked override instead of its stored selection', () => {
    const html = render(
      { id: 'codex-thread', status: 'error', providerId: 'codex', model: 'old-model', reasoningEffort: 'low' },
      [],
      { providerId: 'claude-code', model: 'new-model', reasoningEffort: 'high' },
    )
    expect(html).toContain('data-provider="claude-code"')
    expect(html).toContain('data-model="new-model"')
    expect(html).toContain('data-effort="high"')
    expect(html).not.toContain('data-runtime=')
    expect(html).toContain('data-locked="false"')
  })

  it('omits the runtime selector for a persona thread', () => {
    const html = render({ id: 'agent-thread', status: 'error', personaAgentId: 'agent-1', providerId: 'codex', model: null, reasoningEffort: null })
    expect(html).toContain('data-locked="false"')
    expect(html).not.toContain('data-runtime=')
  })

  it('keeps null thread model/effort instead of borrowing defaults', () => {
    const html = render({ id: 'thread', status: 'running', providerId: 'claude-code', model: null, reasoningEffort: null })
    expect(html).toContain('data-model=""')
    expect(html).toContain('data-effort=""')
  })

  it('offers steering only while the thread is running', () => {
    expect(render({ id: 'thread', status: 'running' })).toContain('data-steer="true"')
    expect(render({ id: 'thread', status: 'idle' })).toContain('data-steer="false"')
  })

  it('uses editable defaults when creating a new thread', () => {
    const html = render(null)
    expect(html).toContain('data-provider="jait"')
    expect(html).toContain('data-model="default-model"')
    expect(html).toContain('data-locked="false"')
  })

  it('shows a loading state instead of the threads list while a linked thread is resolving', () => {
    const html = render(null, [], null, { selectedThreadId: 'linked-thread-1', loadingSelectedThread: true })
    expect(html).toContain('Loading thread')
    expect(html).not.toContain('What do you want to build?')
  })

  it('shows an unavailable message with recovery actions when a linked thread fails to load', () => {
    const html = render(null, [], null, { selectedThreadId: 'missing-thread', selectedThreadLoadError: 'Not found' })
    expect(html).toContain('This thread is unavailable.')
    expect(html).toContain('Retry')
    expect(html).toContain('All threads')
    expect(html).not.toContain('What do you want to build?')
  })
})


describe('thread approval response', () => {
  it.each([true, false])('sends the explicit %s decision and refreshes recorded activity', async (approved) => {
    mocks.approve.mockReset().mockResolvedValue(undefined)
    mocks.refresh.mockReset().mockResolvedValue(undefined)
    mocks.message.mockClear()
    render({ id: 'thread-1', status: 'running' }, [{ id: 'message', role: 'assistant', content: '' }])
    const respond = mocks.message.mock.calls[0][0].onApprovalResponse
    await respond('request-1', approved)
    expect(mocks.approve).toHaveBeenCalledWith('thread-1', 'request-1', approved)
    expect(mocks.refresh).toHaveBeenCalledOnce()
  })

  it('waits for the submission before refreshing activity', async () => {
    let resolveSubmission!: () => void
    mocks.approve.mockReset().mockReturnValue(new Promise<void>((resolve) => { resolveSubmission = resolve }))
    mocks.refresh.mockReset().mockResolvedValue(undefined)
    mocks.message.mockClear()
    render({ id: 'thread-1', status: 'running' }, [{ id: 'message', role: 'assistant', content: '' }])
    const pending = mocks.message.mock.calls[0][0].onApprovalResponse('request-1', true)
    expect(mocks.refresh).not.toHaveBeenCalled()
    resolveSubmission()
    await pending
    expect(mocks.refresh).toHaveBeenCalledOnce()
  })

  it('propagates submission failure without refreshing or claiming success', async () => {
    mocks.approve.mockReset().mockRejectedValue(new Error('No active session'))
    mocks.refresh.mockReset()
    mocks.message.mockClear()
    render({ id: 'thread-1', status: 'running' }, [{ id: 'message', role: 'assistant', content: '' }])
    await expect(mocks.message.mock.calls[0][0].onApprovalResponse('request-1', false)).rejects.toThrow('No active session')
    expect(mocks.refresh).not.toHaveBeenCalled()
  })
})
