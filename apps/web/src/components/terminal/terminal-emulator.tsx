import { useEffect, useRef, useCallback, useState, forwardRef, useImperativeHandle } from 'react'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import { WebLinksAddon } from '@xterm/addon-web-links'
import '@xterm/xterm/css/xterm.css'
import { Copy, ClipboardPaste } from 'lucide-react'
import { getApiUrl, getWsUrl } from '@/lib/gateway-url'
import { useResolvedTheme } from '@/hooks/use-resolved-theme'
import { detectTouchDevice } from '@/lib/device-layout'
import { shouldAcceptTerminalOutput, type TerminalOutputPayload } from './terminal-stream'
import { subscribeSoftKeyboardOpen } from './soft-keyboard'
import { TerminalSoftKeyBar } from './terminal-soft-key-bar'
import { ProgramStatusPanel } from './program-status-panel'
import { installProgramStatus, type ProgramStatusRecord } from './program-status'
import {
  authHeaders,
  buildTerminalSubscribeMessage,
  getTerminalContextMenuPosition,
  isTerminalPasteShortcut,
  pasteClipboardEventTextIntoTerminal,
  pasteClipboardTextIntoTerminal,
  shouldSuppressTerminalPasteControlData,
  shouldUseTerminalCustomContextMenu,
  terminalTouchDeltaToRows,
} from './terminal-view'

const GATEWAY = getApiUrl()
const WS_URL = getWsUrl()

function getCssVarColor(styles: CSSStyleDeclaration, name: string, fallback: string): string {
  const value = styles.getPropertyValue(name).trim()
  return value ? `hsl(${value})` : fallback
}

function getTerminalTheme(): {
  background: string
  foreground: string
  cursor: string
  cursorAccent: string
  selectionBackground: string
} {
  const styles = getComputedStyle(document.documentElement)
  return {
    background: getCssVarColor(styles, '--background', '#0a0a0a'),
    foreground: getCssVarColor(styles, '--foreground', '#e4e4e7'),
    cursor: getCssVarColor(styles, '--foreground', '#e4e4e7'),
    cursorAccent: getCssVarColor(styles, '--background', '#0a0a0a'),
    selectionBackground: getCssVarColor(styles, '--primary', '#2563eb'),
  }
}

const TERMINAL_FALLBACK_ROW_HEIGHT = 17

interface TerminalBufferLike {
  readonly length: number
  getLine(y: number): { translateToString(trimRight?: boolean): string } | undefined
}

/**
 * Rows of actual content in a buffer, ignoring the blank rows xterm keeps to
 * fill its viewport. Used to size a terminal to what it is showing rather than
 * to a fixed box — a one-line command should render as one line.
 */
export function countTerminalContentRows(buffer: TerminalBufferLike): number {
  for (let y = buffer.length - 1; y >= 0; y--) {
    if (buffer.getLine(y)?.translateToString(true).trim()) return y + 1
  }
  return 0
}

export function clampTerminalRows(contentRows: number, minRows: number, maxRows: number): number {
  const upper = Math.max(minRows, maxRows)
  return Math.min(Math.max(contentRows, minRows), upper)
}

export interface TerminalViewProps {
  terminalId?: string | null
  className?: string
  token?: string | null
  projectRoot?: string | null
  readOnly?: boolean
  outputOffset?: number | null
  outputEndOffset?: number | null
  /**
   * Render a finished command's captured output through xterm instead of
   * subscribing to a live terminal. ANSI is parsed, so a past (non-live) tool
   * card looks exactly like the console did — colours included — with no
   * socket, no scrolling stream and no input.
   */
  staticOutput?: string | null
  /** Display-only command being authored; never sent as shell input. */
  streamingCommand?: string | null
  /**
   * Grow the terminal with its content between these row counts instead of
   * filling the container. Both must be set to take effect.
   */
  minRows?: number
  maxRows?: number
  onReferenceSelection?: (terminalId: string, selection: string, projectRoot?: string | null, startLine?: number, endLine?: number) => void
}

export interface TerminalViewHandle {
  focus(): void
}

export const TerminalView = forwardRef<TerminalViewHandle, TerminalViewProps>(function TerminalView({ terminalId = null, className, token, projectRoot, readOnly = false, outputOffset, outputEndOffset, staticOutput, streamingCommand, minRows, maxRows, onReferenceSelection }, ref) {
  const containerRef = useRef<HTMLDivElement>(null)
  const termRef = useRef<Terminal | null>(null)
  const fitRef = useRef<FitAddon | null>(null)
  const wsRef = useRef<WebSocket | null>(null)
  // The renderer survives command chunks and the transition to a live socket.
  const contentConfig = { terminalId, token, outputOffset, outputEndOffset, staticOutput, streamingCommand }
  const contentConfigRef = useRef(contentConfig)
  contentConfigRef.current = contentConfig
  const updateContentRef = useRef<((config: typeof contentConfig) => void) | null>(null)
  const lastSelectionKeyRef = useRef<string | null>(null)
  const rightClickSelectionRef = useRef<string>('')
  const resolvedTheme = useResolvedTheme()
  const [contextMenu, setContextMenu] = useState<{ left: number; top: number; hasSelection: boolean } | null>(null)
  const [pasteCapture, setPasteCapture] = useState(false)
  const pasteCaptureRef = useRef<HTMLInputElement>(null)
  const [contentHeight, setContentHeight] = useState<number | null>(null)
  const [programRecords, setProgramRecords] = useState<ProgramStatusRecord[]>([])
  const autoHeight = minRows != null && maxRows != null
  // Mobile soft-keyboard accessory bar (arrow keys, Ctrl/C, copy/paste, …).
  const sendInputRef = useRef<((data: string) => void) | null>(null)
  const [touchDevice] = useState(() => (typeof window === 'undefined' ? false : detectTouchDevice()))
  const [keyboardOpen, setKeyboardOpen] = useState(false)
  const [keyBarCollapsed, setKeyBarCollapsed] = useState(false)
  const showSoftKeyBar = !readOnly && touchDevice && !autoHeight && keyboardOpen && !keyBarCollapsed
  // Embedded (readOnly) console scroll rail: 'top' | 'bottom' | 'middle';
  // null = pinned to the latest output. Touch-only affordance for the
  // auto-sized partial console rendered inside tool cards, where the xterm
  // viewport otherwise has no reliable mobile scroll control.

  // Track soft-keyboard visibility (visualViewport heuristics on mobile).
  useEffect(() => {
    if (!touchDevice || readOnly || autoHeight) return
    const unsubscribe = subscribeSoftKeyboardOpen((open) => {
      setKeyboardOpen(open)
      // Re-show the bar next time the keyboard opens after a manual collapse.
      if (!open) setKeyBarCollapsed(false)
    })
    return unsubscribe
  }, [touchDevice, readOnly, autoHeight])

  useImperativeHandle(ref, () => ({
    focus() {
      termRef.current?.focus()
    },
  }), [])

  useEffect(() => {
    if (!containerRef.current) return

    let { terminalId, token, outputOffset, outputEndOffset } = contentConfigRef.current
    let isStatic = !!contentConfigRef.current.staticOutput
    let renderedText = ''
    let resetOnOutput = true
    let replySocket: WebSocket | null = null

    const term = new Terminal({
      cursorBlink: !readOnly && !isStatic,
      disableStdin: readOnly,
      fontSize: 13,
      fontFamily: "'Cascadia Code', 'Fira Code', 'JetBrains Mono', monospace",
      theme: getTerminalTheme(),
      allowProposedApi: true,
    })

    const fitAddon = new FitAddon()
    const linksAddon = new WebLinksAddon()

    term.loadAddon(fitAddon)
    if (!readOnly) term.loadAddon(linksAddon)
    term.open(containerRef.current)

    // --- Embedded console scroll control (mobile) -----------------------
    // The auto-sized partial console in tool cards renders xterm's viewport
    // which has no native touch scrolling; give it swipe-to-scroll.

    const swipe = { active: false, axis: 'none' as 'none' | 'x' | 'y', startX: 0, startY: 0, lastY: 0, accY: 0 }
    const rowHeight = () => {
      const el = containerRef.current?.querySelector('.xterm-rows') as HTMLElement | null
      const measured = el?.firstElementChild instanceof HTMLElement ? el.firstElementChild.getBoundingClientRect().height : 0
      return measured > 0 ? measured : 17
    }
    const handleTouchStart = (e: TouchEvent) => {
      if (e.touches.length !== 1) { swipe.active = false; return }
      swipe.active = true
      swipe.axis = 'none'
      swipe.startX = e.touches[0].clientX
      swipe.startY = e.touches[0].clientY
      swipe.lastY = e.touches[0].clientY
      swipe.accY = 0
    }
    const handleTouchMove = (e: TouchEvent) => {
      if (!swipe.active) return
      const touch = e.touches[0]
      const dx = touch.clientX - swipe.startX
      const dy = touch.clientY - swipe.startY
      if (swipe.axis === 'none') {
        // Horizontal movement stays with xterm (text selection); only claim
        // unambiguous vertical drags for viewport scrolling.
        if (Math.abs(dx) > Math.abs(dy) + 4) { swipe.axis = 'x'; return }
        if (Math.abs(dy) < 6) return
        swipe.axis = 'y'
      }
      if (swipe.axis !== 'y') return
      e.preventDefault()
      swipe.accY += touch.clientY - swipe.lastY
      swipe.lastY = touch.clientY
      const height = rowHeight()
      const rows = terminalTouchDeltaToRows(swipe.accY, height)
      if (rows !== 0) {
        term.scrollLines(rows)
        swipe.accY += rows * height
      }
    }
    const handleTouchEnd = () => { swipe.active = false }
    const embedTouchEl = touchDevice && readOnly ? containerRef.current : null
    if (embedTouchEl) {
      embedTouchEl.addEventListener('touchstart', handleTouchStart, { passive: true })
      embedTouchEl.addEventListener('touchmove', handleTouchMove, { passive: false })
      embedTouchEl.addEventListener('touchend', handleTouchEnd, { passive: true })
    }

    const pendingInput: string[] = []
    const flushPendingInput = () => {
      if (!ws || ws.readyState !== WebSocket.OPEN) return
      while (pendingInput.length > 0) {
        const data = pendingInput.shift()
        if (data != null) ws.send(JSON.stringify({ type: 'terminal.input', terminalId, data }))
      }
    }
    const sendTerminalInput = (data: string) => {
      if (readOnly) return
      if (ws && ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: 'terminal.input', terminalId, data }))
        return
      }
      pendingInput.push(data)
    }
    sendInputRef.current = sendTerminalInput
    let pasteShortcutAt = 0
    let pasteEventAt = 0
    let pasteFallbackTimer: ReturnType<typeof setTimeout> | null = null

    const schedulePasteFallback = () => {
      if (pasteFallbackTimer) clearTimeout(pasteFallbackTimer)
      pasteFallbackTimer = setTimeout(() => {
        pasteFallbackTimer = null
        if (pasteEventAt >= pasteShortcutAt) return
        void pasteClipboardTextIntoTerminal(navigator.clipboard, sendTerminalInput)
      }, 30)
    }

    if (!readOnly) term.attachCustomKeyEventHandler((event) => {
      if (!isTerminalPasteShortcut(event)) return true
      pasteShortcutAt = Date.now()
      schedulePasteFallback()
      return true
    })

    const emitSelectionReference = () => {
      if (!terminalId) return
      const selection = term.getSelection().trim()
      if (!selection) {
        lastSelectionKeyRef.current = null
        return
      }
      const selectionKey = `${terminalId}:${selection}`
      if (lastSelectionKeyRef.current === selectionKey) return
      lastSelectionKeyRef.current = selectionKey
      const range = term.getSelectionPosition()
      onReferenceSelection?.(terminalId, selection, projectRoot, range?.start.y, range?.end.y)
    }

    // Size the box to the output rather than the other way round. The row
    // count is derived from the buffer's *content*, not from `term.rows`, so
    // growing the container (which grows `term.rows`, which appends blank
    // rows) cannot feed back into another growth step.
    let measureFrame: number | null = null
    const measureContentHeight = () => {
      measureFrame = null
      if (minRows == null || maxRows == null) return
      const rowsEl = term.element?.querySelector('.xterm-rows')
      const measuredRowHeight = rowsEl && term.rows > 0
        ? rowsEl.getBoundingClientRect().height / term.rows
        : 0
      const rowHeight = measuredRowHeight > 0 ? measuredRowHeight : TERMINAL_FALLBACK_ROW_HEIGHT
      // Keep the cursor row visible too: a trailing newline otherwise scrolls
      // the only output line out of a one-row embedded console.
      const contentRows = Math.max(countTerminalContentRows(term.buffer.active), term.buffer.active.baseY + term.buffer.active.cursorY + 1)
      const rows = clampTerminalRows(contentRows, minRows, maxRows)
      setContentHeight(Math.ceil(rows * rowHeight))
    }
    const scheduleContentMeasure = () => {
      if (minRows == null || maxRows == null || measureFrame !== null) return
      measureFrame = requestAnimationFrame(measureContentHeight)
    }
    const writeParsedListener = minRows != null && maxRows != null
      ? term.onWriteParsed(scheduleContentMeasure)
      : null

    // Initial fit + focus so the terminal can receive keyboard input
    requestAnimationFrame(() => {
      fitAddon.fit()
      // Replay captured output after the first fit so it reflows to the final
      // column count, then let `onWriteParsed` drive the auto-height measure.
      updateContentRef.current?.(contentConfigRef.current)
      if (!readOnly && !isStatic) term.focus()
      scheduleContentMeasure()
    })
    // Retry focus after layout settles (some browsers need a longer delay)
    const focusRetryId = setTimeout(() => {
      fitAddon.fit()
      if (!readOnly && !isStatic) term.focus()
      scheduleContentMeasure()
    }, 150)

    termRef.current = term
    fitRef.current = fitAddon

    // --- WebSocket with auto-reconnect (exponential backoff) ---
    let ws: WebSocket | null = null
    let reconnectTimer: ReturnType<typeof setTimeout> | null = null
    let disposed = false
    let reconnectDelay = 1000
    let pausedForHiddenDocument = false
    const MAX_RECONNECT_DELAY = 30000
    const lastSeqByStream = new Map<string, number>()

    setProgramRecords([])
    const programStatus = installProgramStatus(term, setProgramRecords, data => {
      // Reply only on the current writable connection. Replayed output and
      // queued writes from a previous socket must never send input.
      if (readOnly || isStatic || !replySocket || replySocket !== ws
        || replySocket.readyState !== WebSocket.OPEN) return
      replySocket.send(JSON.stringify({ type: 'terminal.input', terminalId, data }))
    })

    function clearReconnectTimer() {
      if (reconnectTimer) {
        clearTimeout(reconnectTimer)
        reconnectTimer = null
      }
    }

    function closeSocket() {
      if (!ws) return
      ws.onopen = null
      ws.onmessage = null
      ws.onerror = null
      ws.onclose = null
      ws.close()
      ws = null
      wsRef.current = null
    }

    function connect() {
      if (disposed) return
      if (typeof document !== 'undefined' && document.hidden) return
      // Authored commands and static transcripts have no live subscription yet.
      if (!terminalId) return
      const subscribedTerminalId = terminalId
      const query = token ? `?token=${encodeURIComponent(token)}` : ''
      const socket = new WebSocket(`${WS_URL}${query}`)
      ws = socket
      wsRef.current = socket

      ws.onopen = () => {
        reconnectDelay = 1000 // reset on successful connect
        lastSeqByStream.clear()
        resetOnOutput = true
        ws!.send(JSON.stringify(buildTerminalSubscribeMessage(subscribedTerminalId, outputOffset, outputEndOffset)))
        flushPendingInput()
      }

      ws.onmessage = (e) => {
        try {
          const msg = JSON.parse(e.data as string) as { type?: string; payload?: TerminalOutputPayload }
          if ((msg.type === 'terminal.exit' || msg.payload?.type === 'terminal.exit')
            && msg.payload?.terminalId === subscribedTerminalId) {
            term.write('', programStatus.endActivity)
            return
          }
          if (shouldAcceptTerminalOutput(lastSeqByStream, subscribedTerminalId, msg.payload, outputEndOffset)) {
            const data = msg.payload.data ?? ''
            if (data) {
              // Replace the authored command with the authoritative PTY replay
              // atomically, without replacing xterm or duplicating the echo.
              // xterm consumes writes asynchronously. Set the reply target in its
              // queue so replay and output from a previous socket stay inert.
              term.write('', () => { replySocket = msg.payload?.replay ? null : socket })
              term.write((resetOnOutput ? '\x1bc' : '') + data, () => { replySocket = null })
              resetOnOutput = false
              term.options.cursorBlink = !readOnly
              renderedText = ''
            }
          }
        } catch {
          // ignore
        }
      }

      ws.onclose = () => {
        if (!disposed && !pausedForHiddenDocument) {
          reconnectTimer = setTimeout(connect, reconnectDelay)
          reconnectDelay = Math.min(reconnectDelay * 1.5, MAX_RECONNECT_DELAY)
        }
      }

      ws.onerror = () => {
        // onclose will fire after onerror, which triggers reconnect
      }
    }

    const handleVisibilityChange = () => {
      const hidden = typeof document !== 'undefined' && document.hidden
      pausedForHiddenDocument = hidden
      if (hidden) {
        clearReconnectTimer()
        closeSocket()
        return
      }
      reconnectDelay = 1000
      if (!ws) connect()
    }

    updateContentRef.current = (next) => {
      const connectionChanged = terminalId !== next.terminalId || token !== next.token
        || isStatic !== !!next.staticOutput
      const boundsChanged = outputOffset !== next.outputOffset || outputEndOffset !== next.outputEndOffset
      terminalId = next.terminalId
      token = next.token
      outputOffset = next.outputOffset
      outputEndOffset = next.outputEndOffset
      isStatic = !!next.staticOutput
      if (connectionChanged) {
        clearReconnectTimer()
        closeSocket()
        lastSeqByStream.clear()
        resetOnOutput = true
        term.write('\x1bc')
        renderedText = ''
        if (!isStatic) connect()
      } else if (boundsChanged && terminalId && ws?.readyState === WebSocket.OPEN) {
        lastSeqByStream.clear()
        resetOnOutput = true
        ws.send(JSON.stringify(buildTerminalSubscribeMessage(terminalId, outputOffset, outputEndOffset)))
      }
      // Stream ordinary characters into the existing emulator. Strip control
      // characters from authored commands so they cannot act as ANSI/OSC.
      // eslint-disable-next-line no-control-regex
      const command = next.streamingCommand?.replace(/[\x00-\x09\x0b-\x1f\x7f-\x9f]/g, '')
      const text = isStatic ? next.staticOutput!.replace(/\r?\n/g, '\r\n')
        : (command != null && resetOnOutput ? '$ ' + command.replace(/\n/g, '\r\n') : '')
      if (text && text !== renderedText) {
        const append = renderedText.length > 0 && text.startsWith(renderedText)
        term.write(append ? text.slice(renderedText.length) : '\x1bc' + text)
        renderedText = text
      }
      term.options.cursorBlink = !readOnly || (!isStatic && resetOnOutput && command != null)
    }
    if (!isStatic) connect()
    document.addEventListener('visibilitychange', handleVisibilityChange)

    // Forward user input to the terminal via WS
    term.onData((data) => {
      if (shouldSuppressTerminalPasteControlData(data, pasteShortcutAt, Date.now())) return
      sendTerminalInput(data)
    })

    // Forward resize events
    term.onResize(({ cols, rows }) => {
      // A static replay is a local recording: resizing it must not reach the
      // gateway, and a console without an id has nothing to resize.
      if (readOnly || isStatic || !terminalId) return
      if (ws && ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: 'terminal.resize', terminalId, cols, rows }))
      }
      void fetch(`${GATEWAY}/api/terminals/${terminalId}/resize`, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          ...authHeaders(token),
        },
        body: JSON.stringify({ cols, rows }),
      })
    })

    // Handle window resize
    const resizeObserver = new ResizeObserver(() => {
      requestAnimationFrame(() => fitAddon.fit())
    })
    resizeObserver.observe(containerRef.current)

    const rootEl = containerRef.current
    const handleMouseUp = () => {
      window.setTimeout(emitSelectionReference, 0)
    }
    const handleKeyUp = () => {
      window.setTimeout(emitSelectionReference, 0)
    }
    // Snapshot selection on right-click mousedown (capture phase) before xterm.js
    // can clear it or swallow the event (e.g. when mouse tracking is active in bash).
    const handleRightMouseDown = (event: MouseEvent) => {
      if (event.button !== 2) return
      rightClickSelectionRef.current = term.getSelection()
      // Prevent xterm.js from processing the right-click (which can clear
      // selection or consume the event when mouse tracking is enabled).
      event.stopPropagation()
    }
    const handleContextMenu = (event: MouseEvent) => {
      if (!shouldUseTerminalCustomContextMenu(!!window.jaitDesktop)) {
        term.focus()
        setContextMenu(null)
        return
      }
      event.preventDefault()
      event.stopPropagation()
      const selection = rightClickSelectionRef.current || term.getSelection()
      const pos = getTerminalContextMenuPosition(event.clientX, event.clientY, window.innerWidth, window.innerHeight)
      setContextMenu({
        left: pos.left,
        top: pos.top,
        hasSelection: !!selection.trim(),
      })
    }
    const handlePaste = (event: ClipboardEvent) => {
      if (pasteClipboardEventTextIntoTerminal(event, sendTerminalInput)) {
        pasteEventAt = Date.now()
      }
    }
    rootEl.addEventListener('mousedown', handleRightMouseDown, { capture: true })
    rootEl.addEventListener('mouseup', handleMouseUp)
    rootEl.addEventListener('keyup', handleKeyUp)
    rootEl.addEventListener('contextmenu', handleContextMenu, { capture: true })
    if (!readOnly) rootEl.addEventListener('paste', handlePaste, { capture: true })

    return () => {
      disposed = true
      clearTimeout(focusRetryId)
      if (measureFrame !== null) cancelAnimationFrame(measureFrame)
      writeParsedListener?.dispose()
      if (pasteFallbackTimer) clearTimeout(pasteFallbackTimer)
      clearReconnectTimer()
      if (typeof document !== 'undefined') {
        document.removeEventListener('visibilitychange', handleVisibilityChange)
      }
      resizeObserver.disconnect()
      if (embedTouchEl) {
        embedTouchEl.removeEventListener('touchstart', handleTouchStart)
        embedTouchEl.removeEventListener('touchmove', handleTouchMove)
        embedTouchEl.removeEventListener('touchend', handleTouchEnd)
      }
      rootEl.removeEventListener('mousedown', handleRightMouseDown, { capture: true })
      rootEl.removeEventListener('mouseup', handleMouseUp)
      rootEl.removeEventListener('keyup', handleKeyUp)
      rootEl.removeEventListener('contextmenu', handleContextMenu, { capture: true })
      if (!readOnly) rootEl.removeEventListener('paste', handlePaste, { capture: true })
      closeSocket()
      updateContentRef.current = null
      programStatus.dispose()
      term.dispose()
      termRef.current = null
      fitRef.current = null
      wsRef.current = null
    }
  }, [projectRoot, readOnly, minRows, maxRows, onReferenceSelection])

  useEffect(() => {
    updateContentRef.current?.(contentConfigRef.current)
  }, [terminalId, token, outputOffset, outputEndOffset, staticOutput, streamingCommand, projectRoot, readOnly, minRows, maxRows, onReferenceSelection])

  useEffect(() => {
    const term = termRef.current
    if (!term) return
    term.options.theme = getTerminalTheme()
  }, [resolvedTheme])

  const handleCopy = useCallback(() => {
    const term = termRef.current
    if (!term) return
    const selection = (rightClickSelectionRef.current || term.getSelection()).trim()
    if (selection && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(selection)
    }
    rightClickSelectionRef.current = ''
    setContextMenu(null)
    term.focus()
  }, [])

  const handlePaste = useCallback(() => {
    const term = termRef.current
    if (!term) return
    rightClickSelectionRef.current = ''
    // `term.paste` honours bracketed-paste mode and routes through onData, which queues until the socket is open.
    void pasteClipboardTextIntoTerminal(navigator.clipboard, (text) => term.paste(text)).then((pasted) => {
      if (pasted) {
        setContextMenu(null)
        term.focus()
        return
      }
      // Reading the clipboard directly is blocked (insecure context or denied permission):
      // let the user paste into a focused field, which always works via the paste event.
      setPasteCapture(true)
      requestAnimationFrame(() => pasteCaptureRef.current?.focus())
    })
  }, [])

  const handlePasteCapture = useCallback((event: React.ClipboardEvent<HTMLInputElement>) => {
    event.preventDefault()
    const text = event.clipboardData.getData('text/plain')
    const term = termRef.current
    if (text && term) term.paste(text)
    setPasteCapture(false)
    setContextMenu(null)
    term?.focus()
  }, [])

  const handleSoftKeyData = useCallback((data: string) => {
    const send = sendInputRef.current
    if (send) send(data)
    // Keep focus (and therefore the soft keyboard) attached to the terminal.
    requestAnimationFrame(() => termRef.current?.focus())
  }, [])

  return (
    <div
      data-terminal-id={terminalId ?? undefined}
      className={`relative w-full overflow-hidden ${className ?? ''}`}
      style={autoHeight
        ? { height: contentHeight ?? (minRows ?? 1) * TERMINAL_FALLBACK_ROW_HEIGHT }
        : undefined}
      tabIndex={-1}
      onMouseDown={(e) => {
        // Close context menu on any click outside it
        if (contextMenu) {
          rightClickSelectionRef.current = ''
          setContextMenu(null)
        }
        // Only focus terminal if user clicked directly on the terminal area
        if (!readOnly && (e.target === e.currentTarget || containerRef.current?.contains(e.target as Node))) {
          requestAnimationFrame(() => termRef.current?.focus())
        }
      }}
    >
      <div className="flex h-full w-full flex-col">
        {!autoHeight && !staticOutput && <ProgramStatusPanel key={terminalId} records={programRecords} />}
        <div ref={containerRef} className="min-h-0 w-full flex-1" style={{ minHeight: 0 }} />
        {showSoftKeyBar && (
          <TerminalSoftKeyBar
            onData={handleSoftKeyData}
            onCopy={handleCopy}
            onPaste={handlePaste}
            onCollapse={() => setKeyBarCollapsed(true)}
          />
        )}
      </div>
      {contextMenu && (
        <div
          className="fixed z-50 min-w-[140px] rounded-md border border-border bg-popover py-1 shadow-md"
          style={{ left: contextMenu.left, top: contextMenu.top }}
          onMouseDown={(e) => e.stopPropagation()}
        >
          <button
            type="button"
            className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-sm text-popover-foreground hover:bg-accent hover:text-accent-foreground disabled:opacity-40 disabled:pointer-events-none"
            disabled={!contextMenu.hasSelection}
            onClick={handleCopy}
          >
            <Copy className="h-3.5 w-3.5" />
            Copy
          </button>
          {!readOnly && !pasteCapture && <button
            type="button"
            className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-sm text-popover-foreground hover:bg-accent hover:text-accent-foreground"
            onClick={handlePaste}
          >
            <ClipboardPaste className="h-3.5 w-3.5" />
            Paste
          </button>}
          {!readOnly && pasteCapture && (
            <input
              ref={pasteCaptureRef}
              readOnly
              placeholder="Press Ctrl+V to paste"
              className="mx-2 my-1 w-[160px] rounded border border-border bg-transparent px-2 py-1 text-sm outline-none"
              onPaste={handlePasteCapture}
              onBlur={() => setPasteCapture(false)}
            />
          )}
        </div>
      )}
    </div>
  )
})
