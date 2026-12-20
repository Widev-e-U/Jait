import { useReducedMotion } from 'motion/react'
import { createRoot } from 'react-dom/client'
import { VoiceWireframe, type VoiceOrbState } from '@/components/voice/voice-wireframe'
import '@/index.css'

const states = {
  idle: 'Idle',
  connecting: 'Connecting',
  listening: 'Listening',
  thinking: 'Thinking',
  speaking: 'Speaking',
  tool: 'Tool running',
  approval: 'Approval needed',
  reconnecting: 'Reconnecting',
  error: 'Error',
} satisfies Record<VoiceOrbState, string>

function samplePlayback() {
  const time = performance.now() / 1000
  return Math.max(0, Math.sin(time * 8)) * (0.75 + 0.25 * Math.sin(time * 21))
}

function VoiceOrbPreview() {
  const reducedMotion = useReducedMotion()
  return (
    <main className="mx-auto grid w-fit grid-cols-3 gap-x-0 gap-y-3 p-3 text-center sm:gap-x-5" aria-label="Voice orb states">
      {(Object.keys(states) as VoiceOrbState[]).map(state => (
        <figure key={state} className="m-0 flex flex-col items-center">
          <VoiceWireframe state={state} getPlaybackLevel={samplePlayback} animate={!reducedMotion} />
          <figcaption className="text-sm font-medium text-[#8299b1]">{states[state]}</figcaption>
        </figure>
      ))}
    </main>
  )
}

createRoot(document.getElementById('root')!).render(<VoiceOrbPreview />)
