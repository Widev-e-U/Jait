import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  submit: vi.fn(async () => true),
  cancel: vi.fn(async () => true),
  formProps: null as null | {
    request: { id: string; title: string; questions: Array<{ id: string }> }
    answers: Record<string, unknown>
    onSubmit: () => void | Promise<void>
    onCancel: () => void | Promise<void>
  },
}))

vi.mock('@/hooks/useAuth', () => ({
  useAuth: () => ({ token: 'room-token', user: { id: 'owner-1', username: 'owner' } }),
}))
vi.mock('sonner', () => ({ toast: { error: vi.fn(), success: vi.fn(), info: vi.fn() } }))
vi.mock('@/components/prompts/input-prompts', () => ({
  UserQuestionForm: (props: NonNullable<typeof mocks.formProps>) => {
    mocks.formProps = props
    return createElement('div', { 'data-testid': 'mock-user-question-form' })
  },
  blankUserQuestionAnswers: (questions: Array<{ id: string }>) =>
    Object.fromEntries(questions.map(q => [q.id, { selected: [], freeText: null, skipped: false }])),
  submitUserQuestionAnswers: mocks.submit,
  cancelUserQuestionRequest: mocks.cancel,
}))

import { TeamRoomQuestionCard } from './team-room'
import type { PendingTeamQuestion } from '@jait/shared'

const question: PendingTeamQuestion = {
  id: 'q-room-1',
  title: 'Which deploy window?',
  attention: 'normal',
  questions: [{ id: 'window', header: 'Deploy window', question: 'Pick a window', options: [{ label: 'Friday' }, { label: 'Monday' }] }],
  sessionId: 'session-asker',
  userId: 'owner-1',
  roomId: 'room-1',
  requestedBy: 'Developer',
  expiresAt: null,
  createdAt: '2026-01-01T00:00:00.000Z',
}

function renderCard(isOwner: boolean, onDone?: () => void) {
  return renderToStaticMarkup(createElement(TeamRoomQuestionCard, { question, isOwner, onDone }))
}

beforeEach(() => {
  mocks.submit.mockClear()
  mocks.cancel.mockClear()
  mocks.formProps = null
})

describe('TeamRoomQuestionCard (#271)', () => {
  it('shows a waiting notice to non-owners and does not render the answer form', () => {
    const html = renderCard(false)
    expect(html).toContain('data-testid="team-room-question-notice"')
    expect(html).toContain('waiting for the room owner')
    expect(html).not.toContain('mock-user-question-form')
    expect(mocks.formProps).toBeNull()
  })

  it('renders the answer form for the owner with the converted request', () => {
    const html = renderCard(true)
    expect(html).toContain('data-testid="team-room-question-card"')
    expect(html).toContain('Which deploy window?')
    expect(mocks.formProps?.request.id).toBe('q-room-1')
    expect(mocks.formProps?.request.questions.map(q => q.id)).toEqual(['window'])
    expect(mocks.formProps?.answers).toEqual({ window: { selected: [], freeText: null, skipped: false } })
  })

  it('submits the owner answer through the shared helper and calls onDone', async () => {
    const onDone = vi.fn()
    renderCard(true, onDone)
    await mocks.formProps!.onSubmit()
    expect(mocks.submit).toHaveBeenCalledWith('q-room-1', { window: { selected: [], freeText: null, skipped: false } }, 'room-token')
    expect(onDone).toHaveBeenCalledOnce()
  })

  it('cancels through the shared helper and calls onDone', async () => {
    const onDone = vi.fn()
    renderCard(true, onDone)
    await mocks.formProps!.onCancel()
    expect(mocks.cancel).toHaveBeenCalledWith('q-room-1', 'room-token')
    expect(onDone).toHaveBeenCalledOnce()
  })
})
