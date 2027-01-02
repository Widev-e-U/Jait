import { useEffect, useRef, type CSSProperties } from 'react'
import { AgentAvatar } from '@/components/manager/agent-avatar'
import { TeamAvatar } from '@/components/manager/team-avatar'
import { TooltipHint } from '@/components/ui/tooltip'
import type { ChatCallView } from '@/lib/chat-call'
import type { CallAgent } from '@/lib/chat-call-routing'
import { voiceMotions, type VoiceOrbState } from './voice-wireframe'
import './voice-call-participants.css'

interface ParticipantProps {
  call: ChatCallView
  state: VoiceOrbState
  animate: boolean
}

export function VoiceCallAvatar({ call, state, animate, agent, compact }: ParticipantProps & {
  agent?: CallAgent
  compact?: boolean
}) {
  const ring = useRef<HTMLSpanElement>(null)
  const { colors, period } = voiceMotions[state]
  useEffect(() => {
    const element = ring.current
    if (!element || !animate || state !== 'speaking') return
    let frame = 0
    const draw = () => {
      element.style.setProperty('--speech-level', String(call.getPlaybackLevel()))
      frame = requestAnimationFrame(draw)
    }
    draw()
    return () => {
      cancelAnimationFrame(frame)
      element.style.removeProperty('--speech-level')
    }
  }, [animate, call.getPlaybackLevel, state])
  return <span ref={ring} aria-hidden="true" data-call-phase={state} data-animate={animate}
    style={{ '--call-color': colors[1], '--call-highlight': colors[2], '--call-period': period + 'ms' } as CSSProperties}
    className={'voice-call-avatar relative grid shrink-0 place-items-center rounded-full ' + (compact ? 'size-full' : 'size-24 sm:size-28')}>
    <span className="voice-call-halo absolute inset-[6%] rounded-full" />
    <span className="voice-call-orbit absolute inset-[5%] rounded-full" />
    {agent ? <AgentAvatar avatar={agent.avatar} className="voice-call-face relative size-[76%]" />
      : <TeamAvatar members={call.members} size={48} />}
  </span>
}

export function VoiceCallRoster({ call, state, animate }: ParticipantProps) {
  const row = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const current = row.current?.querySelector<HTMLElement>('[data-speaking="true"]')
    if (current) current.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: animate ? 'smooth' : 'instant' })
  }, [call.speaker?.id, animate])
  return <div ref={row} role="list" aria-label="On this call"
    className="col-span-3 flex max-w-full items-start gap-1 overflow-x-auto px-1 py-1">
    {call.members.map(member => {
      const speaking = call.speaker?.id === member.id
      const waiting = call.waitingFor.includes(member.id)
      const phase = speaking ? 'speaking' : waiting ? 'thinking' : call.speaker || call.waitingFor.length ? 'idle' : state
      return <div key={member.id} role="listitem" aria-label={member.name} data-speaking={speaking}
        className="flex min-w-[4.5rem] flex-1 flex-col items-center gap-1 first:ml-auto last:mr-auto">
        <span className="size-[4.5rem] sm:size-20">
          <VoiceCallAvatar call={call} compact agent={member} state={phase} animate={animate} />
        </span>
        <TooltipHint content={member.name}>
          <span tabIndex={0} className={'max-w-full truncate rounded px-1 text-xs ' + (speaking ? 'font-semibold text-primary' : 'text-foreground')}>
            {member.name}
          </span>
        </TooltipHint>
      </div>
    })}
  </div>
}
