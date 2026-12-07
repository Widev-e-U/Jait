import { forwardRef, lazy, Suspense } from 'react'
import type { TerminalViewHandle, TerminalViewProps } from './terminal-emulator'

const TerminalEmulator = lazy(() => import('./terminal-emulator').then(({ TerminalView }) => ({ default: TerminalView })))

export const TerminalView = forwardRef<TerminalViewHandle, TerminalViewProps>(function LazyTerminalView(props, ref) {
  return (
    <Suspense fallback={<div role="status" className={`p-2 text-sm text-muted-foreground ${props.className ?? ''}`}>Loading terminal…</div>}>
      <TerminalEmulator {...props} ref={ref} />
    </Suspense>
  )
})
