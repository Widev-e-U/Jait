import { afterEach, describe, expect, it, vi } from 'vitest'
import { deriveSessionTitle, historyTitle, revealTitle, shouldAutoTitleSession, titleChunks } from './session-title'

describe('shouldAutoTitleSession', () => {
  it('auto-titles empty or whitespace-only names', () => {
    expect(shouldAutoTitleSession(null)).toBe(true)
    expect(shouldAutoTitleSession(undefined)).toBe(true)
    expect(shouldAutoTitleSession('')).toBe(true)
    expect(shouldAutoTitleSession('   ')).toBe(true)
  })

  it('auto-titles placeholder names', () => {
    expect(shouldAutoTitleSession('New Chat')).toBe(true)
    expect(shouldAutoTitleSession('New chat')).toBe(true)
    expect(shouldAutoTitleSession('Session 42')).toBe(true)
    expect(shouldAutoTitleSession('  Session 7  ')).toBe(true)
  })

  it('does not auto-title a bare "Session" without a number', () => {
    expect(shouldAutoTitleSession('Session')).toBe(false)
    expect(shouldAutoTitleSession('Session  ')).toBe(false)
  })

  it('keeps real user-provided titles', () => {
    expect(shouldAutoTitleSession('Session naming fixes')).toBe(false)
    expect(shouldAutoTitleSession('Fix the login bug')).toBe(false)
    expect(shouldAutoTitleSession('  My Title  ')).toBe(false)
  })
})

describe('historyTitle', () => {
  const first = { id: '1', role: 'user' as const, content: 'Expanded context', displayContent: 'Review   changes\nDetails' }

  it('uses the first visible user prompt, skipping notices and assistant replies', () => {
    expect(historyTitle([
      { ...first, kind: 'system-notice', displayContent: 'Terminal finished' },
      { id: '2', role: 'assistant', content: 'Hello' },
      first,
      { ...first, id: '3', displayContent: 'Later request' },
    ])).toBe('Review changes')
  })

  it('ignores unsent text and keeps expanded content out of attachment titles', () => {
    expect(historyTitle([])).toBe('')
    expect(historyTitle([{ ...first, optimistic: true }])).toBe('')
    expect(historyTitle([{ ...first, displayContent: '' }])).toBe('')
    expect(historyTitle([{ ...first, displayContent: '', attachments: [
      { name: 'design.png', mimeType: 'image/png', data: 'unused' },
    ] }])).toBe('Uploaded design.png')
  })
})

describe('titleChunks', () => {
  it('reveals words and long tokens without breaking emoji or accents', () => {
    const title = 'Review 👨‍👩‍👧‍👦 café deployment'
    const chunks = titleChunks(title)
    expect(chunks.join('')).toBe(title)
    expect(chunks).toEqual(['Review ', '👨‍👩‍👧‍👦 ', 'café ', 'depl', 'oyme', 'nt'])
  })
})

describe('revealTitle', () => {
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  it('reveals words, finishes with the full label and cancels on rename', () => {
    vi.useFakeTimers()
    vi.stubGlobal('window', globalThis)
    const show = vi.fn()
    revealTitle('Check chat names', show)
    expect(show).toHaveBeenLastCalledWith('Check ')
    vi.advanceTimersByTime(95)
    expect(show).toHaveBeenLastCalledWith('Check chat ')
    vi.advanceTimersByTime(95)
    expect(show).toHaveBeenLastCalledWith(null)
    expect(vi.getTimerCount()).toBe(0)
    const stop = revealTitle('Second name', show)
    stop?.()
    expect(vi.getTimerCount()).toBe(0)
  })

  it('skips the animation for reduced motion', () => {
    vi.stubGlobal('window', { matchMedia: () => ({ matches: true }) })
    const show = vi.fn()
    revealTitle('Check chat names', show)
    expect(show).not.toHaveBeenCalled()
  })
})

describe('deriveSessionTitle', () => {
  it('returns empty string for empty or whitespace-only input', () => {
    expect(deriveSessionTitle('')).toBe('')
    expect(deriveSessionTitle('   ')).toBe('')
    expect(deriveSessionTitle('\n\n  \n')).toBe('')
  })

  it('uses the first non-empty line', () => {
    expect(deriveSessionTitle('first line\nsecond line')).toBe('first line')
    expect(deriveSessionTitle('\n\n  hello world  \nnext')).toBe('hello world')
  })

  it('normalizes CRLF and CR line endings', () => {
    expect(deriveSessionTitle('line one\r\nline two')).toBe('line one')
    expect(deriveSessionTitle('line one\rline two')).toBe('line one')
  })

  it('collapses internal whitespace', () => {
    expect(deriveSessionTitle('  hello    world  ')).toBe('hello world')
  })

  it('truncates long titles to 80 chars with an ellipsis', () => {
    const long = 'a'.repeat(100)
    const result = deriveSessionTitle(long)
    expect(result).toBe(`${'a'.repeat(77)}...`)
    expect(result.length).toBe(80)
  })

  it('keeps titles at or under 80 chars unchanged', () => {
    const exact = 'b'.repeat(80)
    expect(deriveSessionTitle(exact)).toBe(exact)
    const short = 'short title'
    expect(deriveSessionTitle(short)).toBe(short)
  })
})
