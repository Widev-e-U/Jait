import { forwardRef, lazy, Suspense } from 'react'
import type { TerminalViewHandle, TerminalViewProps } from './terminal-emulator'
import { LoadingState } from '@/components/ui/loading-state'

const TerminalEmulator = lazy(() => import('./terminal-emulator').then(({ TerminalView }) => ({ default: TerminalView })))

export const TerminalView = forwardRef<TerminalViewHandle, TerminalViewProps>(function LazyTerminalView(props, ref) {
  return (
    <Suspense fallback={<LoadingState label="Loading terminal…" className={props.className} />}>
      <TerminalEmulator {...props} ref={ref} />
    </Suspense>
  )
})
