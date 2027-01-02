import { createContext, useCallback, useContext, useId, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { callTitle, ChatCall, type ChatCallView } from '@/lib/chat-call'
import type { CallSource } from '@/lib/chat-call-routing'
import { playVoiceControlSound } from '@/components/voice/voice-control-sounds'

interface CallHost {
  active?: ChatCall
  blocked: boolean
  start: (owner: string, source: CallSource) => void
}

export const ChatCallContext = createContext<CallHost | null>(null)

/** The shell owns the microphone lock and renders the shared voice controls. */
export function useChatCallHost(token: string | null, blocked: boolean) {
  const active = useRef<ChatCall | undefined>(undefined)
  const [view, setView] = useState<ChatCallView | null>(null)
  useLayoutEffect(() => () => active.current?.disconnect(), [token])
  useLayoutEffect(() => { if (blocked) active.current?.disconnect() }, [blocked])
  const start = useCallback((owner: string, source: CallSource) => {
    if (active.current || !token || blocked) return
    const call = new ChatCall(owner, source, token, next => {
      if (active.current !== call) return
      if (!next) active.current = undefined
      setView(next)
    })
    active.current = call
    void call.connect()
  }, [token, blocked])
  const current = active.current
  const host = useMemo(() => ({ active: current, blocked: !token || blocked, start }), [current, token, blocked, start])
  return { host, view }
}

/** Keep ownership above PromptInput, which remounts when the first reply arrives. */
export function useComposerCall(source?: CallSource, disabled = false) {
  const host = useContext(ChatCallContext)
  const owner = useId()
  const call = host?.active?.owner === owner ? host.active : undefined
  useLayoutEffect(() => { call?.update(source) })
  useLayoutEffect(() => () => call?.disconnect(), [call])

  if (!host || !source) return
  const unavailable = source.kind === 'team'
    ? !source.snapshot.members.some(member => !member.paused) : source.agent?.paused
  return {
    active: Boolean(call),
    disabled: Boolean(disabled || unavailable || host.blocked || host.active),
    label: call ? 'End call' : source.kind === 'chat' && !source.agent ? 'Call this chat' : 'Call ' + callTitle(source),
    onClick: () => {
      if (call) {
        call.disconnect()
        playVoiceControlSound('hangup')
      } else host.start(owner, source)
    },
  }
}
