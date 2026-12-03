import React, { useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { Conversation } from '../../../apps/web/src/components/chat/conversation'
import '../../../apps/web/src/index.css'

// Opening a chat: the transcript mounts empty while history loads, the newest
// window arrives (INITIAL_CHAT_HISTORY_MESSAGE_LIMIT = 5), and an older batch
// is lazy-loaded right after. Rows render at heights that differ from their
// text estimates, like markdown/tool cards do, and some settle a moment later.

type Msg = { id: string; role: 'user' | 'assistant'; content: string; height: number; lateGrowth: number }

const params = new URLSearchParams(location.search)
const olderDelay = Number(params.get('olderDelay') ?? 120)
const historyDelay = Number(params.get('historyDelay') ?? 150)
const mode = params.get('mode') ?? 'tall'

function makeMessage(index: number): Msg {
  const role = index % 2 === 0 ? 'user' : 'assistant'
  if (mode === 'short') {
    return {
      id: `m-${index}`,
      role,
      content: role === 'user' ? `Prompt ${index}` : `Short reply ${index}`,
      height: role === 'user' ? 48 : 64 + (index % 3) * 12,
      lateGrowth: role === 'assistant' ? 24 : 0,
    }
  }
  if (mode === 'near-top') {
    return {
      id: `m-${index}`,
      role,
      content: role === 'user' ? `Prompt ${index}` : `Medium reply ${index} `.repeat(2),
      height: role === 'user' ? 60 : 150 + (index % 2) * 30,
      lateGrowth: role === 'assistant' ? 30 : 0,
    }
  }
  return {
    id: `m-${index}`,
    role,
    content: role === 'user' ? `Prompt ${index}` : `Reply ${index} `.repeat(4),
    // Real assistant turns (markdown, tool cards) are far taller than their text.
    height: role === 'user' ? 64 : 260 + (index % 3) * 90,
    lateGrowth: role === 'assistant' ? 40 : 0,
  }
}

const TOTAL = 40
const all = Array.from({ length: TOTAL }, (_, index) => makeMessage(index))

function Row({ message }: { message: Msg }) {
  // Content that finishes rendering after mount (highlighting, images).
  const [grown, setGrown] = useState(false)
  useEffect(() => {
    const timer = setTimeout(() => setGrown(true), 60)
    return () => clearTimeout(timer)
  }, [])
  return (
    <div data-row={message.id} style={{ height: message.height + (grown ? message.lateGrowth : 0), border: '1px solid #888', margin: '8px 0' }}>
      {message.content}
    </div>
  )
}

function Chat({ chat }: { chat: string }) {
  const [messages, setMessages] = useState<Msg[]>([])
  const [loading, setLoading] = useState(true)
  useEffect(() => {
    const timer = setTimeout(() => {
      setMessages(all.slice(TOTAL - 5))
      setLoading(false)
    }, historyDelay)
    return () => clearTimeout(timer)
  }, [])
  const chatMessages = chat === 'initial' ? messages : messages.map(message => ({ ...message, id: `${chat}-${message.id}` }))
  const hasMore = messages.length > 0 && messages.length < TOTAL
  const loadMore = () => {
    setTimeout(() => {
      setMessages((prev) => {
        const start = Math.max(0, TOTAL - prev.length - 20)
        return [...all.slice(start, TOTAL - prev.length), ...prev]
      })
    }, olderDelay)
  }
  return (
    <div data-open-chat={chat} data-total-messages={messages.length} style={{ height: 600, display: 'flex' }}>
      <Conversation
        className="h-full w-full"
        loading={loading}
        hasMore={hasMore}
        onLoadMore={loadMore}
        messageContents={messages.map((message) => message.content)}
        messageEstimateInputs={messages}
      >
        {chatMessages.map((message) => <Row key={message.id} message={message} />)}
      </Conversation>
    </div>
  )
}

function Harness() {
  const [chat, setChat] = useState('initial')
  return (
    <>
      <button onClick={() => setChat('another')}>Open another chat</button>
      <Chat key={chat} chat={chat} />
    </>
  )
}

createRoot(document.getElementById('root')!).render(<Harness />)
