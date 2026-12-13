import { useState } from 'react'
import { createRoot } from 'react-dom/client'

import { TerminalTabs, type TerminalInfo } from '@/components/terminal/terminal-view'
import { TerminalView } from '@/components/terminal/lazy-terminal-view'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

function makeTerminal(id: string, waiting = false): TerminalInfo {
  return {
    id: `term-${id}`,
    type: 'shell',
    state: 'running',
    sessionId: 'sample-session',
    projectRoot: null,
    metadata: waiting ? { toolExecution: { actionId: id, command: 'bun run test', isBackground: true, watched: true } } : {},
  }
}

const initialTerminals = [
  makeTerminal('503ce9b3'),
  makeTerminal('d02f6b82', true),
  makeTerminal('51f44a1c'),
  makeTerminal('b3e20ac4', true),
  makeTerminal('cb73f012'),
]
const shells = [{ shell: 'bash', label: 'Bash' }, { shell: 'zsh', label: 'Zsh' }]
const sampleOutput = 'jakob@workspace:~/jait$ bun run test\r\nRunning terminal and workspace tests…\r\n✓ Terminal selection\r\n✓ Workspace layout\r\n'

function TerminalHeaderFixture() {
  const live = new URLSearchParams(location.search).has('live')
  const [terminals, setTerminals] = useState(initialTerminals)
  const [selected, setActive] = useState<string | null>(initialTerminals[1].id)
  const active = terminals.find(({ id }) => id === selected)?.id ?? terminals[0]?.id
  const [panelOpen, setPanelOpen] = useState(true)
  const isMobile = window.matchMedia('(max-width: 767px)').matches

  if (!panelOpen) return <p>Terminal panel closed</p>

  return (
    <main className="flex h-dvh flex-col overflow-hidden bg-background text-foreground sm:max-w-[480px]">
      <TerminalTabs
        terminals={terminals}
        activeTerminalId={active ?? null}
        availableShells={shells}
        onSelect={setActive}
        onCreate={(shell = 'bash') => {
          const terminal = makeTerminal(`${shell}-${terminals.length}`)
          setTerminals([...terminals, terminal])
          setActive(terminal.id)
        }}
        onKill={(id) => {
          setTerminals((current) => current.filter((terminal) => terminal.id !== id))
        }}
        onClosePanel={() => setPanelOpen(false)}
        isMobile={isMobile}
      />
      {active && (live
        ? <TerminalView className="min-h-0 flex-1" terminalId={active} />
        : <TerminalView className="min-h-0 flex-1" readOnly staticOutput={sampleOutput} />)}
    </main>
  )
}

createRoot(document.getElementById('root')!).render(<TooltipProvider><TerminalHeaderFixture /></TooltipProvider>)
