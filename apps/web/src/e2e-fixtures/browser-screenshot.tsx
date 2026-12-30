import { useState } from 'react'
import { AssistantMarkdown } from '@/components/chat/assistant-markdown'
import { createRoot } from 'react-dom/client'
import { SubAgentAuthProvider, ToolCallCard } from '@/components/chat/tool-call-card'
import { TooltipProvider } from '@/components/ui/tooltip'
import { setAuthToken } from '@/lib/auth-token'
import '@/index.css'

// Simulate the token-only desktop client: no gateway auth cookie.
if (!new URLSearchParams(window.location.search).has('web')) {
  Object.assign(window, { jaitDesktop: { gatewayUrl: window.location.origin } })
  setAuthToken('screenshot-test-token')
}

const mount = document.createElement('div')
document.body.replaceChildren(mount)
function Harness() {
  const gif = new URLSearchParams(window.location.search).has('gif')
  const [path, setPath] = useState(gif ? '/project/.jait/artifacts/browser-test.gif' : '/project/.jait/shots/browser-test.png')
  const [visible, setVisible] = useState(true)
  return <TooltipProvider>
    {!gif && <>
      <button onClick={() => setVisible(false)}>Unmount screenshot</button>
      <button onClick={() => setPath('/project/.jait/shots/next.png')}>Change screenshot</button>
      <button onClick={() => setPath('https://external.test/image.png')}>External screenshot</button>
    </>}
    <div className={gif ? 'mx-auto max-w-2xl p-4' : undefined}>
      {visible && <SubAgentAuthProvider sessionId="screenshot-chat"><ToolCallCard call={{
        callId: 'screenshot-test', tool: gif ? 'browser.record' : 'browser.screenshot', args: gif ? { action: 'capture' } : {},
        status: 'success', startedAt: 1, completedAt: gif ? 3001 : 2,
        result: { ok: true, message: gif ? 'Browser GIF ready to play in chat.' : 'browser.screenshot executed', data: gif ? { path, format: 'gif', frames: 2 } : { result: { path } } },
      }} /></SubAgentAuthProvider>}
    </div>
    {new URLSearchParams(window.location.search).has('markdown') && <AssistantMarkdown sessionId="screenshot-chat" content={[
      '![Markdown screenshot](/project/.jait/shots/markdown.png)',
      '![Interaction](.jait/artifacts/interaction.gif)',
      '[![Linked preview](.jait/shots/linked.png)](/api/project/download?path=%2Fproject%2Flinked.png)',
      '![Legacy screenshot](/api/browser/screenshot?path=.jait%2Fshots%2Flegacy.png)',
    ].join('\n\n')} />}
  </TooltipProvider>
}
function RemoteMarkdownHarness() {
  const [filename, setFilename] = useState('sample.png')
  const [streaming, setStreaming] = useState(true)
  return <TooltipProvider>
    <main className="mx-auto max-w-2xl p-8">
      <AssistantMarkdown isStreaming={streaming} content={`Here’s the diagram from the documentation.

![Architecture diagram](https://external.test/${filename})

[![Reference diagram](//reference.test/sample.png)](https://reference.test/docs)${streaming ? '' : '\n\nReply complete.'}`} />
      <button type="button" className="sr-only" onClick={() => setStreaming(false)}>Finish reply</button>
      <button type="button" className="sr-only" onClick={() => setFilename('updated.png')}>Update image URL</button>
    </main>
  </TooltipProvider>
}

const remoteMarkdown = new URLSearchParams(window.location.search).has('remoteMarkdown')
createRoot(mount).render(remoteMarkdown ? <RemoteMarkdownHarness /> : <Harness />)
