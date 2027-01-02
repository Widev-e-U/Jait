import { describe, expect, it } from 'vitest'
import { toAgentControlMembers } from './useAgentControl'
import type { PersonaAgentDraft } from '@/lib/persona-agents'

type ProfileSlice = Pick<PersonaAgentDraft, 'id' | 'name' | 'avatar' | 'chatSessionId' | 'reportsToId' | 'providerId' | 'model' | 'liveState'>

const profile = (overrides: Partial<ProfileSlice> = {}): ProfileSlice => ({
  id: 'agent-1',
  name: 'Agent One',
  avatar: 'Nova',
  chatSessionId: 'chat-1',
  reportsToId: null,
  providerId: 'jait',
  model: null,
  liveState: null,
  ...overrides,
})

describe('toAgentControlMembers', () => {
  it('keeps the gateway liveState so sidebar agents can spin while working', () => {
    expect(toAgentControlMembers([profile({ liveState: 'running' })])).toEqual([
      expect.objectContaining({ id: 'agent-1', chatSessionId: 'chat-1', liveState: 'running' }),
    ])
  })

  it('keeps the paused flag for an agent’s direct call button', () => {
    expect(toAgentControlMembers([{ ...profile(), paused: true }])[0].paused).toBe(true)
  })

  it('drops unknown liveState values crossing the API to null (idle)', () => {
    const [member] = toAgentControlMembers([profile({ liveState: 'exploded' as never })])
    expect(member?.liveState).toBeNull()
  })

  it('keeps null liveState as null', () => {
    const [member] = toAgentControlMembers([profile()])
    expect(member?.liveState).toBeNull()
  })
})
