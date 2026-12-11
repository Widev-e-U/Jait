import { useEffect, useRef, useState } from 'react'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import { WebLinksAddon } from '@xterm/addon-web-links'
import '@xterm/xterm/css/xterm.css'
import { ProgramStatusPanel } from './program-status-panel'
import { installProgramStatus, type ProgramStatusRecord } from './program-status'
import { Button } from '@/components/ui/button'
import { agentsApi, type ProviderId } from '@/lib/agents-api'

export default function ProviderLoginTerminalView({ providerId, terminalId, onComplete }: {
  providerId: ProviderId
  terminalId: string
  onComplete: () => void
}) {
  const containerRef = useRef<HTMLDivElement>(null)
  const sendInputRef = useRef<(data: string) => void>(() => {})
  const onCompleteRef = useRef(onComplete)
  onCompleteRef.current = onComplete
  const [programRecords, setProgramRecords] = useState<ProgramStatusRecord[]>([])
  const [status, setStatus] = useState<{ ok: boolean; message: string } | null>(null)

  useEffect(() => {
    const container = containerRef.current
    if (!container) return
    const controller = new AbortController()
    const { signal } = controller
    let cursor = 0
    let timer: number | undefined
    let requests = Promise.resolve()
    const terminal = new Terminal({
      cursorBlink: true, fontSize: 13, scrollback: 100,
      theme: { background: '#101216', foreground: '#e4e4e7' },
    })
    const fit = new FitAddon()
    terminal.loadAddon(fit)
    terminal.loadAddon(new WebLinksAddon())
    terminal.open(container)
    terminal.textarea?.setAttribute('aria-label', 'OpenCode login terminal')
    terminal.focus()

    function update(input: { data: string } | { cols: number; rows: number }) {
      requests = requests.then(async () => {
        if (signal.aborted || terminal.options.disableStdin) return
        await agentsApi.updateProviderLoginTerminal(providerId, terminalId, input, signal)
      }).catch(() => {
        if (!signal.aborted && !terminal.options.disableStdin) {
          setStatus({ ok: false, message: 'Could not send input to OpenCode. Wait for the prompt before trying again.' })
        }
      })
    }

    setProgramRecords([])
    const programStatus = installProgramStatus(terminal, setProgramRecords, data => update({ data }))
    sendInputRef.current = data => update({ data })
    terminal.onData(sendInputRef.current)
    terminal.onResize(({ cols, rows }) => update({ cols, rows }))
    const observer = new ResizeObserver(() => fit.fit())
    observer.observe(container)
    fit.fit()

    async function read() {
      try {
        const result = await agentsApi.readProviderLoginTerminal(providerId, terminalId, cursor, signal)
        if (signal.aborted) return
        cursor = result.cursor
        if (result.output) terminal.write(result.output)
        if (result.status === 'running') {
          timer = window.setTimeout(() => void read(), 200)
          return
        }
        terminal.options.disableStdin = true
        terminal.write('', programStatus.endActivity)
        const ok = result.status === 'completed'
        setStatus({ ok, message: ok ? 'OpenCode login completed.' : result.message ?? 'OpenCode login failed.' })
        if (ok) onCompleteRef.current()
      } catch (error) {
        if (signal.aborted) return
        terminal.options.disableStdin = true
        terminal.write('', programStatus.endActivity)
        setStatus({ ok: false, message: error instanceof Error ? error.message : 'OpenCode login failed.' })
      }
    }
    void read()

    return () => {
      controller.abort()
      window.clearTimeout(timer)
      sendInputRef.current = () => {}
      observer.disconnect()
      programStatus.dispose()
      terminal.dispose()
    }
  }, [providerId, terminalId])

  return (
    <div className="min-w-0 space-y-2">
      <div className="rounded-md border bg-[#101216] p-2">
        <ProgramStatusPanel key={terminalId} records={programRecords} />
        <div ref={containerRef} className="h-[min(15rem,38dvh)]" />
      </div>
      {status && (
        <p role="status" className={status.ok ? 'text-sm text-foreground' : 'text-sm text-destructive'}>{status.message}</p>
      )}
      <div className="hidden gap-2 pointer-coarse:flex">
        <Button size="sm" variant="outline" aria-label="Up arrow" onClick={() => sendInputRef.current('\x1b[A')}>↑</Button>
        <Button size="sm" variant="outline" aria-label="Down arrow" onClick={() => sendInputRef.current('\x1b[B')}>↓</Button>
        <Button size="sm" variant="outline" onClick={() => sendInputRef.current('\r')}>Enter</Button>
      </div>
    </div>
  )
}
