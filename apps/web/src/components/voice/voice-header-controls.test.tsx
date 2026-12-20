import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { TooltipProvider } from '@/components/ui/tooltip'
import { VoiceCallPanel, VoiceMicButtonMobile } from './voice-header-controls'

type MobileMicProps = Parameters<typeof VoiceMicButtonMobile>[0]

const baseProps = {
  voiceOverlayOpen: false,
  setVoiceOverlayOpen: () => {},
  wakeWord: { isSupported: true, isListening: false, isChecking: false, isRunning: true, error: null },
  wakeWordEnabled: false,
  toggleWakeWord: () => {},
  voiceAssistant: {},
  startVoiceSession: () => {},
  canStartVoice: true,
  isDesktop: false,
} as unknown as MobileMicProps

function render(overrides: Partial<MobileMicProps>) {
  return renderToStaticMarkup(
    <TooltipProvider>
      <VoiceMicButtonMobile {...baseProps} {...overrides} />
    </TooltipProvider>,
  )
}

type CallPanelProps = Parameters<typeof VoiceCallPanel>[0]

function renderCall(voiceAssistant: Record<string, unknown>) {
  const props = {
    ...baseProps,
    voiceOverlayOpen: true,
    isMobile: false,
    voiceAssistant: {
      status: 'listening', micActive: true, micReady: true, assistantSpeaking: false,
      chatSessionId: 'chat', transcript: [], toolCall: null,
      openChat: () => {}, getPlaybackLevel: () => 0, connect: async () => {}, reconnect: async () => {},
      disconnect: () => {}, toggleMic: () => {}, announce: () => {},
      ...voiceAssistant,
    },
  } as unknown as CallPanelProps
  return renderToStaticMarkup(<TooltipProvider><VoiceCallPanel {...props} /></TooltipProvider>)
}

describe('VoiceCallPanel activity', () => {
  it('keeps the compact controls while showing a running tool', () => {
    const markup = renderCall({ toolCall: { callId: 'call-1', name: 'screen.share', status: 'running' } })
    expect(markup).toContain('data-voice-orb-state="tool"')
    expect(markup).toContain('data-voice-activity="running"')
    expect(markup).toContain('Running Screen share')
    expect(markup).toContain('aria-label="Mute microphone"')
    expect(markup).toContain('aria-label="End voice conversation"')
  })

  it('makes approval review available from the existing orb', () => {
    const markup = renderCall({ toolCall: { callId: 'call-1', name: 'computer.act', status: 'approval_required' } })
    expect(markup).toContain('data-voice-orb-state="approval"')
    expect(markup).toContain('data-voice-activity="approval_required"')
    expect(markup).toContain('aria-label="Review approval in call chat"')
    expect(markup).toContain('Approval needed for Computer act')
  })

  it('directs device approvals to the target device instead of chat', () => {
    const markup = renderCall({ toolCall: { callId: 'call-1', name: 'screen.share', status: 'approval_required', approvalTarget: 'device' } })
    expect(markup).toContain('Approve Screen share on the target device to continue.')
    expect(markup).toContain('aria-label="Open call chat"')
    expect(markup).not.toContain('aria-label="Review approval in call chat"')
  })

  it('distinguishes reconnecting from the initial connection', () => {
    const markup = renderCall({ status: 'reconnecting' })
    expect(markup).toContain('data-voice-orb-state="reconnecting"')
    expect(markup).toContain('data-voice-activity="reconnecting"')
    expect(markup).toContain('Reconnecting to the call')
  })
})

describe('VoiceMicButtonMobile layout', () => {
  it('holds a compact placeholder while the layout is pending', () => {
    const markup = render({ layoutPending: true })

    expect(markup).toContain('data-voice-pending')
    expect(markup).not.toContain('aria-label="Start voice conversation"')
    expect(markup).not.toContain('aria-label="Enable wake word"')
    expect(markup).not.toContain('aria-label="Voice controls"')
  })

  it('shows the inline mic and wake-word toggle without the agent layout', () => {
    const markup = render({ compactWithAgents: false, layoutPending: false })

    expect(markup).not.toContain('data-voice-pending')
    expect(markup).toContain('aria-label="Start voice conversation"')
    expect(markup).toContain('aria-label="Enable wake word"')
  })

  it('folds the voice controls into one menu beside the agent control', () => {
    const markup = render({ compactWithAgents: true, layoutPending: false })

    expect(markup).not.toContain('data-voice-pending')
    expect(markup).toContain('aria-label="Voice controls"')
  })
})
