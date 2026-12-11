import { describe, expect, it } from 'vitest'

import { formatTerminalCommandNotice } from './terminal-command-notice'

describe('formatTerminalCommandNotice', () => {
  it('hides the terminal and execution UUIDs from a persisted receipt', () => {
    const content = 'Background terminal result · Background terminal #term-01a26422-849c-7a37-b026-e306e8bb81e6 finished in ~52s (exit 0) · terminal term-01a26422-849c-7a37-b026-e306e8bb81e6, execution 01a26424-7f5f-7ae3-8570-ac873ea0649d.'
    const formatted = formatTerminalCommandNotice(content)
    expect(formatted).toBe('Terminal command finished in ~52s (exit 0)')
    expect(formatted).not.toContain('term-01a26422')
    expect(formatted).not.toContain('01a26424')
  })

  it('keeps the outcome, duration, and exit code for a failed receipt', () => {
    expect(formatTerminalCommandNotice(
      'Background terminal result · Background terminal #tty1 failed in ~9s (exit 1) · terminal tty1, execution run-3.',
    )).toBe('Terminal command failed in ~9s (exit 1)')
  })

  it('reads a bare receipt result as a sentence', () => {
    expect(formatTerminalCommandNotice('Background terminal result · failed (exit 1)'))
      .toBe('Terminal command failed (exit 1)')
  })

  it('preserves the cancelled wording without the receipt reference', () => {
    expect(formatTerminalCommandNotice(
      'Background terminal result · Background terminal cancelled or its watcher closed · terminal term-x, execution y.',
    )).toBe('Terminal command cancelled or its watcher closed')
  })

  it('drops the terminal reference from a plain background terminal notice', () => {
    expect(formatTerminalCommandNotice('Background terminal #tty1 finished in ~5s (exit 0)'))
      .toBe('Terminal command finished in ~5s (exit 0)')
  })

  it('renames only the legacy completed prefix and leaves the output intact', () => {
    expect(formatTerminalCommandNotice('Background terminal completed: Long command output with details.'))
      .toBe('Terminal command completed: Long command output with details.')
  })

  it('leaves unrelated notices unchanged', () => {
    expect(formatTerminalCommandNotice('Your answer was received. Continuing…'))
      .toBe('Your answer was received. Continuing…')
  })
})
