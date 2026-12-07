import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  buildTerminalSubscribeMessage,
  findToolTerminal,
  findToolTerminalExecution,
  getTerminalContextMenuPosition,
  getToolTerminalExecution,
  handleTerminalContextMenuAction,
  isTerminalBackgroundWaiting,
  isTerminalPasteShortcut,
  pasteClipboardEventTextIntoTerminal,
  pasteClipboardTextIntoTerminal,
  shouldUseTerminalCustomContextMenu,
  shouldSuppressTerminalPasteControlData,
  terminalBelongsToProject,
  terminalTouchDeltaToRows,
  TerminalTabs,
  type TerminalInfo,
} from './terminal-view'
import { clampTerminalRows, countTerminalContentRows } from './terminal-emulator'

describe('terminalTouchDeltaToRows', () => {
  it('moves the viewport with the finger in the expected mobile direction', () => {
    expect(terminalTouchDeltaToRows(-34, 17)).toBe(2)
    expect(terminalTouchDeltaToRows(34, 17)).toBe(-2)
  })

  it('waits until a complete row has been dragged', () => {
    expect(terminalTouchDeltaToRows(-16, 17)).toBe(0)
  })
})

const originalWindow = globalThis.window

describe('buildTerminalSubscribeMessage', () => {
  it('includes a command-local output offset when provided', () => {
    expect(buildTerminalSubscribeMessage('term-1', 12)).toEqual({
      type: 'terminal.subscribe',
      terminalId: 'term-1',
      outputOffset: 12,
    })
  })

  it('includes a completed command end offset', () => {
    expect(buildTerminalSubscribeMessage('term-1', 12, 18)).toEqual({
      type: 'terminal.subscribe',
      terminalId: 'term-1',
      outputOffset: 12,
      outputEndOffset: 18,
    })
  })

  it('keeps ordinary terminal subscriptions unscoped', () => {
    expect(buildTerminalSubscribeMessage('term-1')).toEqual({
      type: 'terminal.subscribe',
      terminalId: 'term-1',
    })
  })
})

afterEach(() => {
  if (originalWindow === undefined) {
    Reflect.deleteProperty(globalThis, 'window')
  } else {
    globalThis.window = originalWindow
  }
})

describe('pasteClipboardTextIntoTerminal', () => {
  it('sends non-empty clipboard text', async () => {
    const sendInput = vi.fn()

    await expect(pasteClipboardTextIntoTerminal({
      readText: vi.fn().mockResolvedValue('echo pasted'),
    }, sendInput)).resolves.toBe(true)

    expect(sendInput).toHaveBeenCalledWith('echo pasted')
  })

  it('ignores empty or unavailable clipboard text', async () => {
    const sendInput = vi.fn()

    await expect(pasteClipboardTextIntoTerminal({
      readText: vi.fn().mockResolvedValue(''),
    }, sendInput)).resolves.toBe(false)
    await expect(pasteClipboardTextIntoTerminal(null, sendInput)).resolves.toBe(false)

    expect(sendInput).not.toHaveBeenCalled()
  })

  it('returns false when clipboard reads are blocked', async () => {
    const sendInput = vi.fn()

    await expect(pasteClipboardTextIntoTerminal({
      readText: vi.fn().mockRejectedValue(new DOMException('blocked', 'NotAllowedError')),
    }, sendInput)).resolves.toBe(false)

    expect(sendInput).not.toHaveBeenCalled()
  })

  it('uses the desktop clipboard bridge when available', async () => {
    const sendInput = vi.fn()
    const browserClipboard = { readText: vi.fn().mockResolvedValue('browser clipboard') }
    globalThis.window = {
      jaitDesktop: {
        readClipboardText: vi.fn().mockResolvedValue('desktop clipboard'),
      },
    } as unknown as Window & typeof globalThis

    await expect(pasteClipboardTextIntoTerminal(browserClipboard, sendInput)).resolves.toBe(true)

    expect(sendInput).toHaveBeenCalledWith('desktop clipboard')
    expect(browserClipboard.readText).not.toHaveBeenCalled()
  })

  it('falls back to the browser clipboard when the desktop bridge fails', async () => {
    const sendInput = vi.fn()
    const browserClipboard = { readText: vi.fn().mockResolvedValue('browser clipboard') }
    globalThis.window = {
      jaitDesktop: {
        readClipboardText: vi.fn().mockRejectedValue(new Error('blocked')),
      },
    } as unknown as Window & typeof globalThis

    await expect(pasteClipboardTextIntoTerminal(browserClipboard, sendInput)).resolves.toBe(true)

    expect(sendInput).toHaveBeenCalledWith('browser clipboard')
    expect(browserClipboard.readText).toHaveBeenCalledTimes(1)
  })
})

describe('handleTerminalContextMenuAction', () => {
  it('copies the current terminal selection on right click', async () => {
    const sendInput = vi.fn()
    const clipboard = {
      readText: vi.fn(),
      writeText: vi.fn().mockResolvedValue(undefined),
    }

    await expect(handleTerminalContextMenuAction(clipboard, 'echo selected', sendInput)).resolves.toBe('copied')

    expect(clipboard.writeText).toHaveBeenCalledWith('echo selected')
    expect(clipboard.readText).not.toHaveBeenCalled()
    expect(sendInput).not.toHaveBeenCalled()
  })

  it('pastes clipboard contents when nothing is selected', async () => {
    const sendInput = vi.fn()
    const clipboard = {
      readText: vi.fn().mockResolvedValue('echo pasted'),
      writeText: vi.fn(),
    }

    await expect(handleTerminalContextMenuAction(clipboard, '', sendInput)).resolves.toBe('pasted')

    expect(clipboard.readText).toHaveBeenCalledTimes(1)
    expect(clipboard.writeText).not.toHaveBeenCalled()
    expect(sendInput).toHaveBeenCalledWith('echo pasted')
  })

  it('returns noop when copy and paste are unavailable', async () => {
    const sendInput = vi.fn()

    await expect(handleTerminalContextMenuAction(null, 'selected', sendInput)).resolves.toBe('noop')
    await expect(handleTerminalContextMenuAction({
      readText: vi.fn().mockRejectedValue(new DOMException('blocked', 'NotAllowedError')),
      writeText: vi.fn(),
    }, '', sendInput)).resolves.toBe('noop')

    expect(sendInput).not.toHaveBeenCalled()
  })

  it('trims whitespace-only selections and pastes instead', async () => {
    const sendInput = vi.fn()
    const clipboard = {
      readText: vi.fn().mockResolvedValue('from-clipboard'),
      writeText: vi.fn(),
    }

    await expect(handleTerminalContextMenuAction(clipboard, '   \n  ', sendInput)).resolves.toBe('pasted')

    expect(clipboard.writeText).not.toHaveBeenCalled()
    expect(sendInput).toHaveBeenCalledWith('from-clipboard')
  })

  it('copies multiline selections', async () => {
    const sendInput = vi.fn()
    const clipboard = {
      readText: vi.fn(),
      writeText: vi.fn().mockResolvedValue(undefined),
    }

    const multiline = 'line 1\nline 2\nline 3'
    await expect(handleTerminalContextMenuAction(clipboard, multiline, sendInput)).resolves.toBe('copied')

    expect(clipboard.writeText).toHaveBeenCalledWith(multiline)
    expect(sendInput).not.toHaveBeenCalled()
  })

  it('preserves selected whitespace when copying terminal text', async () => {
    const sendInput = vi.fn()
    const clipboard = {
      readText: vi.fn(),
      writeText: vi.fn().mockResolvedValue(undefined),
    }

    const selection = '  indented value  \n'
    await expect(handleTerminalContextMenuAction(clipboard, selection, sendInput)).resolves.toBe('copied')

    expect(clipboard.writeText).toHaveBeenCalledWith(selection)
    expect(sendInput).not.toHaveBeenCalled()
  })
})

describe('pasteClipboardEventTextIntoTerminal', () => {
  it('sends clipboard text from a paste event', () => {
    const sendInput = vi.fn()
    const preventDefault = vi.fn()

    const pasted = pasteClipboardEventTextIntoTerminal({
      clipboardData: {
        getData: vi.fn().mockReturnValue('echo from event'),
      } as unknown as DataTransfer,
      preventDefault,
    }, sendInput)

    expect(pasted).toBe(true)
    expect(preventDefault).toHaveBeenCalledTimes(1)
    expect(sendInput).toHaveBeenCalledWith('echo from event')
  })

  it('ignores paste events without text', () => {
    const sendInput = vi.fn()
    const preventDefault = vi.fn()

    const pasted = pasteClipboardEventTextIntoTerminal({
      clipboardData: {
        getData: vi.fn().mockReturnValue(''),
      } as unknown as DataTransfer,
      preventDefault,
    }, sendInput)

    expect(pasted).toBe(false)
    expect(preventDefault).not.toHaveBeenCalled()
    expect(sendInput).not.toHaveBeenCalled()
  })

  it('falls back to text clipboard data when text/plain is unavailable', () => {
    const sendInput = vi.fn()
    const preventDefault = vi.fn()

    const pasted = pasteClipboardEventTextIntoTerminal({
      clipboardData: {
        getData: vi.fn((type: string) => type === 'text' ? 'echo fallback' : ''),
      } as unknown as DataTransfer,
      preventDefault,
    }, sendInput)

    expect(pasted).toBe(true)
    expect(preventDefault).toHaveBeenCalledTimes(1)
    expect(sendInput).toHaveBeenCalledWith('echo fallback')
  })
})

describe('isTerminalPasteShortcut', () => {
  it('accepts ctrl+v and cmd+v keydown shortcuts', () => {
    expect(isTerminalPasteShortcut({
      type: 'keydown',
      key: 'v',
      ctrlKey: true,
      metaKey: false,
      altKey: false,
      shiftKey: false,
    })).toBe(true)

    expect(isTerminalPasteShortcut({
      type: 'keydown',
      key: 'V',
      ctrlKey: false,
      metaKey: true,
      altKey: false,
      shiftKey: false,
    })).toBe(true)
  })

  it('rejects modified or non-keydown shortcuts', () => {
    expect(isTerminalPasteShortcut({
      type: 'keyup',
      key: 'v',
      ctrlKey: true,
      metaKey: false,
      altKey: false,
      shiftKey: false,
    })).toBe(false)

    expect(isTerminalPasteShortcut({
      type: 'keydown',
      key: 'v',
      ctrlKey: true,
      metaKey: false,
      altKey: true,
      shiftKey: false,
    })).toBe(false)
  })
})

describe('shouldSuppressTerminalPasteControlData', () => {
  it('suppresses raw ctrl+v data immediately after a paste shortcut', () => {
    expect(shouldSuppressTerminalPasteControlData('\x16', 1000, 1100)).toBe(true)
  })

  it('allows normal input and stale ctrl+v data', () => {
    expect(shouldSuppressTerminalPasteControlData('v', 1000, 1100)).toBe(false)
    expect(shouldSuppressTerminalPasteControlData('\x16', 1000, 1300)).toBe(false)
  })
})

describe('shouldUseTerminalCustomContextMenu', () => {
  it('always shows the custom context menu', () => {
    expect(shouldUseTerminalCustomContextMenu(true)).toBe(true)
    expect(shouldUseTerminalCustomContextMenu(false)).toBe(true)
  })
})

describe('getTerminalContextMenuPosition', () => {
  it('keeps the menu below the click when there is room', () => {
    expect(getTerminalContextMenuPosition(100, 100, 400, 400)).toEqual({ left: 100, top: 100 })
  })

  it('flips the menu upward near the bottom of the viewport', () => {
    expect(getTerminalContextMenuPosition(100, 390, 400, 400)).toEqual({ left: 100, top: 318 })
  })

  it('clamps the menu inside the viewport horizontally', () => {
    expect(getTerminalContextMenuPosition(390, 100, 400, 400)).toEqual({ left: 252, top: 100 })
  })
})

describe('terminalBelongsToProject', () => {
  const baseTerminal = (overrides: Partial<TerminalInfo> = {}): TerminalInfo => ({
    id: 'term-1',
    type: 'terminal',
    state: 'running',
    sessionId: 's1',
    projectRoot: '/remote/project',
    metadata: {},
    ...overrides,
  })

  it('matches a gateway terminal to a gateway project by projectRoot', () => {
    expect(terminalBelongsToProject(
      baseTerminal({ projectRoot: '/home/me/project' }),
      '/home/me/project',
      'gateway',
    )).toBe(true)
  })

  it('matches a remote-node terminal to the same node + projectRoot', () => {
    const t = baseTerminal({ projectRoot: '/remote/project', metadata: { nodeId: 'node-A', remote: true, cwd: '/remote/project' } })
    expect(terminalBelongsToProject(t, '/remote/project', 'node-A')).toBe(true)
  })

  it('rejects a remote-node terminal when the project is on a different node', () => {
    const t = baseTerminal({ projectRoot: '/remote/project', metadata: { nodeId: 'node-A', remote: true, cwd: '/remote/project' } })
    expect(terminalBelongsToProject(t, '/remote/project', 'node-B')).toBe(false)
  })

  it('rejects a gateway terminal when the project is on a remote node', () => {
    // A gateway-owned terminal must not be reused for a remote-node project,
    // otherwise opening the terminal would spawn it on the wrong host.
    const t = baseTerminal({ projectRoot: '/remote/project', metadata: { cwd: '/remote/project' } })
    expect(terminalBelongsToProject(t, '/remote/project', 'node-A')).toBe(false)
  })

  it('treats an undefined nodeId as gateway', () => {
    const t = baseTerminal({ projectRoot: '/home/me/project', metadata: { cwd: '/home/me/project' } })
    expect(terminalBelongsToProject(t, '/home/me/project', undefined)).toBe(true)
    expect(terminalBelongsToProject(t, '/home/me/project', 'gateway')).toBe(true)
  })

  it('normalizes backslash paths and case-insensitively compares roots', () => {
    const t = baseTerminal({ projectRoot: 'C:\\Projects\\App', metadata: { cwd: 'C:\\Projects\\App' } })
    expect(terminalBelongsToProject(t, 'c:/projects/app', 'gateway')).toBe(true)
  })

  it('rejects terminals without a projectRoot', () => {
    expect(terminalBelongsToProject(baseTerminal({ projectRoot: null as unknown as string }), '/any', 'gateway')).toBe(false)
  })
})


describe('tool terminal resolution', () => {
  const makeTerminal = (
    id: string,
    sessionId: string,
    execution?: { command: string; startedAt: string; isBackground?: boolean; watched?: boolean },
  ): TerminalInfo => ({
    id,
    type: 'terminal',
    state: 'running',
    sessionId,
    projectRoot: '/project',
    metadata: execution ? {
      toolExecution: {
        command: execution.command,
        actionId: 'action-' + id,
        startedAt: execution.startedAt,
        isBackground: execution.isBackground === true,
        watched: execution.watched ?? null,
      },
    } : {},
  })

  it('prefers an explicit terminal id', () => {
    const explicit = makeTerminal('term-explicit', 'session-1')
    const managed = makeTerminal('term-managed', 'session-1', {
      command: 'bun test',
      startedAt: '2026-08-24T18:00:00.000Z',
    })

    expect(findToolTerminal([managed, explicit], {
      terminalId: explicit.id,
      sessionId: 'session-1',
      command: 'bun test',
    })).toBe(explicit)
  })

  it('matches a running managed terminal by session and exact command', () => {
    const other = makeTerminal('term-other', 'session-1', {
      command: 'bun run build',
      startedAt: '2026-08-24T18:01:00.000Z',
    })
    const expected = makeTerminal('term-test', 'session-1', {
      command: 'bun test',
      startedAt: '2026-08-24T18:00:00.000Z',
    })

    expect(findToolTerminal([other, expected], {
      sessionId: 'session-1',
      command: 'bun test',
    })).toBe(expected)
  })

  it('does not attach a tool card to an ordinary user terminal', () => {
    expect(findToolTerminal([
      makeTerminal('term-user', 'session-1'),
    ], {
      sessionId: 'session-1',
      command: 'bun test',
    })).toBeNull()
  })

  it('finds a completed execution by action id after the terminal is reused', () => {
    const terminal = makeTerminal('term-history', 'session-1')
    terminal.metadata.toolExecutions = [
      {
        command: 'bun test',
        actionId: 'action-old',
        startedAt: '2026-08-24T18:00:00.000Z',
        completedAt: '2026-08-24T18:00:01.000Z',
        outputOffset: 4,
        outputEndOffset: 7,
        output: '3 tests passed',
        isBackground: true,
        watched: false,
      },
      {
        command: 'bun run build',
        actionId: 'action-new',
        startedAt: '2026-08-24T18:01:00.000Z',
        completedAt: '2026-08-24T18:01:01.000Z',
        outputOffset: 8,
        outputEndOffset: 12,
        output: 'built',
        isBackground: false,
        watched: null,
      },
    ]

    expect(findToolTerminalExecution(terminal, {
      actionId: 'action-old',
      command: 'bun test',
      outputOffset: 4,
    })).toMatchObject({
      outputEndOffset: 7,
      output: '3 tests passed',
    })
  })

  it('recognizes watched background execution metadata', () => {
    const terminal = makeTerminal('term-background', 'session-1', {
      command: 'bun test',
      startedAt: '2026-08-24T18:00:00.000Z',
      isBackground: true,
      watched: true,
    })

    expect(getToolTerminalExecution(terminal)).toMatchObject({
      command: 'bun test',
      isBackground: true,
      watched: true,
    })
    expect(isTerminalBackgroundWaiting(terminal)).toBe(true)
  })
})

describe('terminal content sizing', () => {
  function makeBuffer(lines: string[]) {
    return {
      length: lines.length,
      getLine(y: number) {
        const line = lines[y]
        return line === undefined ? undefined : { translateToString: () => line }
      },
    }
  }

  it('counts only up to the last row with content', () => {
    // xterm pads the buffer out to the viewport height; those blank rows must
    // not make a one-line command render as a tall box.
    expect(countTerminalContentRows(makeBuffer(['$ pwd', '/home/jakob', '', '', '']))).toBe(2)
  })

  it('counts blank rows that sit between output', () => {
    expect(countTerminalContentRows(makeBuffer(['a', '', 'b', '']))).toBe(3)
  })

  it('reports no rows for an empty buffer', () => {
    expect(countTerminalContentRows(makeBuffer(['', '   ', '']))).toBe(0)
    expect(countTerminalContentRows(makeBuffer([]))).toBe(0)
  })

  it('clamps into the allowed row range', () => {
    expect(clampTerminalRows(0, 1, 12)).toBe(1)
    expect(clampTerminalRows(5, 1, 12)).toBe(5)
    expect(clampTerminalRows(400, 1, 12)).toBe(12)
  })

  it('keeps the minimum when it exceeds the maximum', () => {
    expect(clampTerminalRows(1, 6, 3)).toBe(6)
  })
})


describe('TerminalTabs toolbar', () => {
  it('keeps create and panel actions together after the terminal tabs', () => {
    const markup = renderToStaticMarkup(createElement(TerminalTabs, {
      terminals: [{ id: 'term-one', type: 'shell', state: 'running', sessionId: 'one', projectRoot: null, metadata: {} }],
      activeTerminalId: 'term-one',
      onSelect: () => {},
      onCreate: () => {},
      onKill: () => {},
      toolbarActions: createElement('button', { 'aria-label': 'Close terminal panel' }, 'Close'),
    }))

    expect(markup.indexOf('term-one')).toBeLessThan(markup.indexOf('aria-label="New terminal"'))
    expect(markup.indexOf('aria-label="New terminal"')).toBeLessThan(markup.indexOf('aria-label="Close terminal panel"'))
  })
})
