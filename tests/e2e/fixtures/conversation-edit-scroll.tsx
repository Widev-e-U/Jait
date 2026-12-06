import React, { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { Conversation } from '../../../apps/web/src/components/chat/conversation'
import '../../../apps/web/src/index.css'

const original = Array.from({ length: 30 }, (_, index) => ({
  id: `message-${index}`,
  role: index % 2 === 0 ? 'user' as const : 'assistant' as const,
  content: `Message ${index}`,
}))

const idle = new URLSearchParams(location.search).has('idle')

function Harness() {
  const [messages, setMessages] = useState(() => idle ? original.slice(-4) : original)
  const [replyGrowth, setReplyGrowth] = useState(0)
  const latestUserId = [...messages].reverse().find(message => message.role === 'user')?.id
  return <>
    <button onClick={() => setReplyGrowth(value => value + 160)}>Grow latest reply</button>
    <button onClick={() => setMessages([...original.slice(0, 10), {
      id: 'edited-message', role: 'user', content: 'Edited message',
    }])}>Edit and send</button>
    <div data-test-transcript-host style={{ height: 400, display: 'flex' }}>
      <Conversation isStreaming={idle ? false : undefined} className="h-full w-full" messageContents={messages.map(message => message.content)}
        messageEstimateInputs={messages} scrollToMessageId={latestUserId}>
        {messages.map((message, index) => <div key={message.id} style={{ height: 160 + (index === messages.length - 1 ? replyGrowth : 0) }}>{message.content}</div>)}
      </Conversation>
    </div>
  </>
}

createRoot(document.getElementById('root')!).render(<Harness />)
