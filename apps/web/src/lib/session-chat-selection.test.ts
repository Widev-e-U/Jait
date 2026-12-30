import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'

import { SessionChatIcon } from '@/components/chat/session-chat-icon'
import {
  formatSessionChatSelectionLabel,
  getSessionSelectionSyncKey,
  normalizeSessionReasoningEffort,
  parseSessionChatError,
  parseSessionChatSelection,
  parseTerminalChatSelection,
} from './session-chat-selection'

describe('session chat selection', () => {
  it('accepts a complete paired selection, including default resets and exact model IDs', () => {
    const selection = { provider: 'jait', model: 'jait://api/instance/Model%2Fversion', reasoningEffort: 'high', mode: 'plan' }
    expect(parseTerminalChatSelection(selection)).toEqual(selection)
    const reset = { provider: 'auto', model: null, reasoningEffort: null, mode: 'agent' }
    expect(parseTerminalChatSelection(reset)).toEqual(reset)
    for (const invalid of [{ provider: 'acp' }, { mode: 'swarm' }, { reasoningEffort: 'not valid' }, { model: {} }]) {
      expect(parseTerminalChatSelection({ ...selection, ...invalid })).toBeNull()
    }
    expect(parseTerminalChatSelection({ provider: 'jait' })).toBeNull()
  })

  it('keeps persistence deduplication scoped to the active chat', () => {
    expect(getSessionSelectionSyncKey('chat-a', 'codex')).not.toBe(
      getSessionSelectionSyncKey('chat-b', 'codex'),
    )
  })

  it('normalizes persisted reasoning effort without losing explicit defaults', () => {
    expect(normalizeSessionReasoningEffort('high')).toBe('high')
    expect(normalizeSessionReasoningEffort('ultra')).toBe('ultra')
    expect(normalizeSessionReasoningEffort(null)).toBeNull()
    expect(normalizeSessionReasoningEffort('invalid effort')).toBeUndefined()
  })

  it('formats the complete Codex provider, model, and effort label', () => {
    const metadata = JSON.stringify({
      chat: { provider: 'codex', model: 'gpt-5.4', reasoningEffort: 'high' },
    })
    const selection = parseSessionChatSelection(metadata)

    expect(selection).not.toBeNull()
    expect(formatSessionChatSelectionLabel(selection!)).toBe('Codex · GPT 5.4 · High effort')

    const markup = renderToStaticMarkup(createElement(SessionChatIcon, { metadata }))
    expect(markup).not.toContain('title="Codex · GPT 5.4 · High effort"')
    expect(markup).toContain('aria-label="Codex · GPT 5.4 · High effort"')
  })

  it('formats UUID-backed ACP provider account ids cleanly across all ACP providers', () => {
    const metadata = JSON.stringify({
      chat: {
        provider: 'antigravity-acp-01a2378e-a65b-71ff-a4b7-1e7334f6be5b',
        model: 'gemini-4-neon',
        reasoningEffort: 'medium',
      },
    })
    const selection = parseSessionChatSelection(metadata)

    expect(selection).not.toBeNull()
    expect(formatSessionChatSelectionLabel(selection!)).toBe('Antigravity · Gemini 4 Neon · Medium effort')
    expect(formatSessionChatSelectionLabel(selection!, 'Google Antigravity: Privat'))
      .toBe('Google Antigravity: Privat · Gemini 4 Neon · Medium effort')

    const markup = renderToStaticMarkup(createElement(SessionChatIcon, { metadata }))
    expect(markup).toContain('<title>Antigravity</title>')
    expect(markup).not.toContain('lucide-network')

    expect(formatSessionChatSelectionLabel({
      provider: 'github-copilot-cli-01a2378e-a65b-71ff-a4b7-1e7334f6be5b',
      model: null,
      reasoningEffort: null,
    })).toBe('GitHub Copilot CLI')

    expect(formatSessionChatSelectionLabel({
      provider: 'opencode-01a2378e-a65b-71ff-a4b7-1e7334f6be5b',
      model: null,
      reasoningEffort: null,
    })).toBe('OpenCode')
  })

  it('renders the Muse glyph (not the generic network icon) for Muse Code account chats', () => {
    const metadata = JSON.stringify({
      chat: {
        provider: 'muse-code-01a26032-2c10-727e-a35a-4aa0d78f0e21',
        model: 'muse-spark',
        reasoningEffort: null,
      },
    })
    const markup = renderToStaticMarkup(createElement(SessionChatIcon, { metadata }))
    // MuseIcon's registry sparkle path — present only when the Muse matcher hits.
    expect(markup).toContain('M9.12 5.39')
    expect(markup).not.toContain('lucide-network')
  })
})

describe('session chat error', () => {
  it('reads a recorded failure with its timestamp', () => {
    const metadata = JSON.stringify({
      chat: {
        provider: 'codex',
        lastError: 'Provider request failed with status 429',
        lastErrorAt: '2026-08-01T10:00:00.000Z',
      },
    })

    expect(parseSessionChatError(metadata)).toEqual({
      message: 'Provider request failed with status 429',
      at: '2026-08-01T10:00:00.000Z',
    })
  })

  it('treats a cleared or missing marker as healthy', () => {
    expect(parseSessionChatError(JSON.stringify({ chat: { lastError: '' } }))).toBeNull()
    expect(parseSessionChatError(JSON.stringify({ chat: { lastError: '   ' } }))).toBeNull()
    expect(parseSessionChatError(JSON.stringify({ chat: { provider: 'codex' } }))).toBeNull()
    expect(parseSessionChatError('{}')).toBeNull()
    expect(parseSessionChatError(null)).toBeNull()
    expect(parseSessionChatError('not json')).toBeNull()
  })

  it('still reports a failure when the timestamp is absent', () => {
    const metadata = JSON.stringify({ chat: { lastError: 'Aborted by provider' } })

    expect(parseSessionChatError(metadata)).toEqual({
      message: 'Aborted by provider',
      at: null,
    })
  })
})
