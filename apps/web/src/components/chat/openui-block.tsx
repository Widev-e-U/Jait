import { Component, useCallback, useMemo, type ReactNode } from 'react'
import { Renderer } from '@openuidev/react-lang'
import {
  formatOpenUIActionMessage,
  OpenUIActionContext,
  openuiLibrary,
  useOpenUIAction,
  type OpenUIActionContextValue,
} from './openui-components'

export { OpenUIActionContext, openuiLibrary, formatOpenUIActionMessage }
export type { OpenUIActionContextValue }

class OpenUIBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false }
  static getDerivedStateFromError() {
    return { failed: true }
  }
  render() {
    return this.state.failed ? (
      <p role="alert" className="text-xs text-muted-foreground">
        Unable to render this OpenUI block.
      </p>
    ) : (
      this.props.children
    )
  }
}

export function OpenUIBlock({
  code,
  isStreaming,
  onSendReply,
  disabled,
}: {
  code: string
  isStreaming: boolean
  onSendReply?: (message: string) => void
  disabled?: boolean
}) {
  const inherited = useOpenUIAction()
  const effectiveSendReply = onSendReply ?? inherited.onSendReply
  const effectiveDisabled = disabled ?? inherited.disabled ?? false

  const contextValue = useMemo<OpenUIActionContextValue>(
    () => ({ onSendReply: effectiveSendReply, disabled: effectiveDisabled }),
    [effectiveDisabled, effectiveSendReply],
  )

  const handleAction = useCallback(
    (event: Parameters<typeof formatOpenUIActionMessage>[0]) => {
      if (!effectiveSendReply || effectiveDisabled || isStreaming) return
      const message = formatOpenUIActionMessage(event)
      if (message) {
        effectiveSendReply(message)
      }
    },
    [effectiveDisabled, effectiveSendReply, isStreaming],
  )

  return (
    <OpenUIActionContext.Provider value={contextValue}>
      <div className="not-prose">
        <OpenUIBoundary key={code}>
          <Renderer
            response={code}
            library={openuiLibrary}
            isStreaming={isStreaming}
            onAction={handleAction}
          />
        </OpenUIBoundary>
        {!isStreaming && (
          <details className="mt-1 text-xs text-muted-foreground">
            <summary className="cursor-pointer select-none">OpenUI source</summary>
            <pre className="mt-1 overflow-x-auto whitespace-pre-wrap rounded-md border border-border bg-muted/40 p-2 font-mono text-2xs">
              {code}
            </pre>
          </details>
        )}
      </div>
    </OpenUIActionContext.Provider>
  )
}
