import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'

describe('first-message startup', () => {
  it('starts the optimistic send before a new session request resolves', () => {
    const source = readFileSync(new URL('../App.tsx', import.meta.url), 'utf8')
    const start = source.indexOf('const handleSubmit = async')
    const end = source.indexOf('/** Submit to an automation thread', start)
    const handleSubmit = source.slice(start, end)

    expect(handleSubmit).toContain('createSession: sid ? undefined : async (beforeActivate) =>')
    expect(handleSubmit).toMatch(/createSession\(undefined, undefined, \{ beforeActivate[ ,]/)

    const chatSource = readFileSync(new URL('../hooks/useChat.ts', import.meta.url), 'utf8')
    const sendStart = chatSource.indexOf('const sendMessage = useCallback(async')
    const sendEnd = chatSource.indexOf('// --- Message queue', sendStart)
    const sendMessage = chatSource.slice(sendStart, sendEnd)
    expect(sendMessage.indexOf('setState(prev => {')).toBeLessThan(
      sendMessage.indexOf('await options.createSession'),
    )
  })

  it('opens an unsaved draft from the composer menu', () => {
    const source = readFileSync(new URL('../App.tsx', import.meta.url), 'utf8')
    const start = source.indexOf('const handleStartNewChat = useCallback(')
    const end = source.indexOf('const forkInProgress', start)
    const handleStartNewChat = source.slice(start, end)

    expect(handleStartNewChat).toContain('startChatDraft(activeProjectId)')
    expect(handleStartNewChat).not.toContain('createSession(')
    expect(handleStartNewChat).not.toContain('clearMessages()')
  })
})
