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

  it('carries the device picked before the first message into session creation', () => {
    const source = readFileSync(new URL('../App.tsx', import.meta.url), 'utf8')
    const start = source.indexOf('const handleSubmit = async')
    const end = source.indexOf('/** Submit to an automation thread', start)
    const handleSubmit = source.slice(start, end)
    expect(handleSubmit).toContain('nodeId: draftChatNodeId')
    expect(source).toContain('onDraftChatNodeChange={setDraftChatNodeId}')
    expect(source).toContain('draftChatNodeId={draftChatNodeId}')

    const projectsSource = readFileSync(new URL('../hooks/useProjects.ts', import.meta.url), 'utf8')
    expect(projectsSource).toContain('!targetProjectId && nodeId ? { nodeId } : {}')

    const promptSource = readFileSync(new URL('../components/chat/prompt-input.tsx', import.meta.url), 'utf8')
    expect(promptSource).toContain('const draftPersonalChat = personalContext && !chatId && Boolean(onDraftChatNodeChange)')
    expect(promptSource).toContain('showProviderModelSelector && showChatNodeSelector')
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
