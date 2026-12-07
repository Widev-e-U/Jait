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
  onOpenPath,
  disabled,
}: {
  code: string
  isStreaming: boolean
  onSendReply?: (message: string) => void
  onOpenPath?: OpenUIActionContextValue['onOpenPath']
  disabled?: boolean
}) {
  const inherited = useOpenUIAction()
  const effectiveSendReply = onSendReply ?? inherited.onSendReply
  const effectiveDisabled = disabled ?? inherited.disabled ?? false

  const contextValue = useMemo<OpenUIActionContextValue>(
    () => ({ onSendReply: effectiveSendReply, onDraftReply: inherited.onDraftReply, onOpenPath, disabled: effectiveDisabled }),
    [effectiveDisabled, effectiveSendReply, inherited.onDraftReply, onOpenPath],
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
      </div>
    </OpenUIActionContext.Provider>
  )
}
