import { createRoot } from 'react-dom/client'
import { Message } from '@/components/chat/message'
import { ContextIndicator } from '@/components/chat/context-indicator'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { ChatMessage, ContextUsage, LlmContextFlow } from '@/hooks/useChat'
import '@/index.css'

const truncatedFlow: LlmContextFlow = {
  provider: 'jait',
  model: 'muse-glimmer-1.5-30b',
  usageSummary: {
    durationMs: 65078,
    promptTokens: 374225,
    completionTokens: 5540,
    totalTokens: 379765,
    tokenUsageEstimated: false,
    requestCount: 13,
  },
  rounds: [
    {
      round: 1,
      createdAt: '2026-12-23T12:38:54.183Z',
      model: 'muse-glimmer-1.5-30b',
      messages: [
        { role: 'system', content: 'You are Jait.' },
        { role: 'user', content: 'you can use the sql tools to read the db about this chat here' },
      ],
      metrics: {
        requestCount: 1,
        durationMs: 8734,
        promptTokens: 12029,
        completionTokens: 127,
        totalTokens: 12156,
        tokensPerSecond: 14.5,
      },
    },
    {
      round: 12,
      createdAt: '2026-12-23T12:39:58.587Z',
      model: 'muse-glimmer-1.5-30b',
      messages: [
        { role: 'system', content: 'You are Jait.' },
      ],
      metrics: {
        requestCount: 1,
        durationMs: 4717,
        promptTokens: 41251,
        completionTokens: 407,
        totalTokens: 41658,
        tokensPerSecond: 86.3,
      },
    },
    {
      round: 13,
      createdAt: '2026-12-23T12:40:03.345Z',
      model: 'muse-glimmer-1.5-30b',
      messages: [
        { role: 'system', content: 'You are Jait.' },
      ],
      metrics: {
        requestCount: 1,
        durationMs: 6001,
        promptTokens: 43817,
        completionTokens: 734,
        totalTokens: 44551,
        tokensPerSecond: 122.3,
        contextUsage: {
          system: 3383,
          history: 7878,
          toolResults: 21681,
          tools: 10787,
          total: 43729,
          limit: 128000,
          ratio: 0.3416328125,
        },
      },
    },
  ],
}

const sampleUsage: ContextUsage = {
  system: 3383,
  history: 7878,
  toolResults: 21681,
  tools: 10787,
  total: 43729,
  limit: 128000,
  ratio: 0.3416328125,
}

const strippedHistoryMessages: ChatMessage[] = [
  { id: 'u1', role: 'user', content: 'das ist ein test für speed answer lorem ipsum 500' },
  { id: 'a1', role: 'assistant', content: 'x'.repeat(3465), thinking: 'y'.repeat(6930), hasContextFlow: true },
  { id: 'u2', role: 'user', content: 'is the token speed really over 200/s???' },
  { id: 'a2', role: 'assistant', content: 'x'.repeat(611), thinking: 'y'.repeat(535), hasContextFlow: true },
  { id: 'u3', role: 'user', content: 'you can use the sql tools to read the db about this chat here' },
  { id: 'a3', role: 'assistant', content: 'x'.repeat(775), thinking: 'y'.repeat(2764), hasContextFlow: true },
]

function Fixture() {
  const params = new URLSearchParams(location.search)
  const mode = params.get('mode') ?? 'lazy'
  if (params.has('dark')) {
    document.documentElement.classList.add('dark')
  }

  return (
    <TooltipProvider>
      <ConfirmDialogProvider>
        <main className="mx-auto max-w-3xl space-y-6 p-6">
          <div className="flex items-center justify-end">
            <ContextIndicator
              usage={sampleUsage}
              messages={strippedHistoryMessages}
              sessionId="sess-trace"
            />
          </div>

          {mode === 'lazy' && (
            <Message
              messageId="lazy-msg"
              messageIndex={1}
              sessionId="sess-trace"
              role="assistant"
              content="Hier sind genau 500 Wörter Lorem Ipsum."
              hasContextFlow
            />
          )}

          {mode === 'truncated' && (
            <Message
              messageId="truncated-msg"
              messageIndex={5}
              sessionId="sess-trace"
              role="assistant"
              content="Yes — it really was over 200 tokens/second."
              contextFlow={truncatedFlow}
            />
          )}
        </main>
      </ConfirmDialogProvider>
    </TooltipProvider>
  )
}

createRoot(document.getElementById('root')!).render(<Fixture />)
