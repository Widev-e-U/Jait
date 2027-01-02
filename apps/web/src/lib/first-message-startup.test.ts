import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'

describe('first-message startup', () => {
  it('starts the optimistic send before a new session request resolves', () => {
    const source = readFileSync(new URL('../App.tsx', import.meta.url), 'utf8')
    const start = source.indexOf('const chatSendOptions =')
    const typed = source.indexOf('const handleSubmit = async', start)
    const end = source.indexOf('/** Submit to an automation thread', typed)
    const shared = source.slice(start, typed)
    const handleSubmit = source.slice(typed, end)

    expect(shared).toContain('onSendStart: startSessionSend')
    expect(shared).toContain('createSession: sid ? undefined : async (adoptDraft) =>')
    expect(shared).toMatch(/createSession\(undefined, undefined, \{[\s\S]*?beforeActivate: id => \{\s*spoken\?\.onCreated\(id\)\s*adoptDraft\(id\)/)
    expect(shared).toContain('sendMessage(turn.text, chatSendOptions(turn.text, turn))')
    expect(handleSubmit).toContain('const options = chatSendOptions(displayContent)')
    expect(handleSubmit).toMatch(/sendMessage\(promptText, \{\s*\.\.\.options,/)

    const chatSource = readFileSync(new URL('../hooks/useChat.ts', import.meta.url), 'utf8')
    const sendStart = chatSource.indexOf('const sendMessage = useCallback(async')
    const sendEnd = chatSource.indexOf('// --- Message queue', sendStart)
    const sendMessage = chatSource.slice(sendStart, sendEnd)
    const startIndicator = sendMessage.indexOf('options.onSendStart?.(requestSessionId)')
    expect(startIndicator).toBeGreaterThan(sendMessage.indexOf('await options.createSession'))
    expect(startIndicator).toBeLessThan(sendMessage.indexOf('await fetch('))
    expect(sendMessage).toMatch(/finally\s*\{\s*finishSend\?\.\(accepted\)/)
    expect(sendMessage.indexOf('setState(prev => {')).toBeLessThan(
      sendMessage.indexOf('await options.createSession'),
    )
  })

  it('carries the device picked before the first message into session creation', () => {
    const source = readFileSync(new URL('../App.tsx', import.meta.url), 'utf8')
    const start = source.indexOf('const chatSendOptions =')
    const end = source.indexOf('const sendSpokenTurn =', start)
    expect(source.slice(start, end)).toContain('nodeId: draftChatNodeId')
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
