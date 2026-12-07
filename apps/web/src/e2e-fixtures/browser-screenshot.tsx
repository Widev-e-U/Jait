import { useState } from 'react'
import { AssistantMarkdown } from '@/components/chat/assistant-markdown'
import { createRoot } from 'react-dom/client'
import { SubAgentAuthProvider, ToolCallCard } from '@/components/chat/tool-call-card'
import { TooltipProvider } from '@/components/ui/tooltip'
import { setAuthToken } from '@/lib/auth-token'

// Simulate the token-only desktop client: no gateway auth cookie.
if (!new URLSearchParams(window.location.search).has('web')) {
  Object.assign(window, { jaitDesktop: { gatewayUrl: window.location.origin } })
  setAuthToken('screenshot-test-token')
}

const mount = document.createElement('div')
document.body.replaceChildren(mount)
function Harness() {
  const [path, setPath] = useState('/project/.jait/shots/browser-test.png')
  const [visible, setVisible] = useState(true)
  return <TooltipProvider>
    <button onClick={() => setVisible(false)}>Unmount screenshot</button>
    <button onClick={() => setPath('/project/.jait/shots/next.png')}>Change screenshot</button>
    <button onClick={() => setPath('https://external.test/image.png')}>External screenshot</button>
    {visible && <SubAgentAuthProvider sessionId="screenshot-chat"><ToolCallCard call={{
      callId: 'screenshot-test', tool: 'browser.screenshot', args: {},
      status: 'success', startedAt: 1, completedAt: 2,
      result: { ok: true, message: 'browser.screenshot executed', data: { result: { path } } },
    }} /></SubAgentAuthProvider>}
    {new URLSearchParams(window.location.search).has('markdown') && <AssistantMarkdown sessionId="screenshot-chat" content={[
      '![Markdown screenshot](/project/.jait/shots/markdown.png)',
      '![Legacy screenshot](/api/browser/screenshot?path=.jait%2Fshots%2Flegacy.png)',
    ].join('\n\n')} />}
  </TooltipProvider>
}
function RemoteMarkdownHarness() {
  const [filename, setFilename] = useState('sample.png')
  return <TooltipProvider>
    <main className="mx-auto max-w-2xl p-8">
      <AssistantMarkdown content={`Here’s the diagram from the documentation.

![Architecture diagram](https://external.test/${filename})

![Reference diagram](//reference.test/sample.png)`} />
      <button type="button" className="sr-only" onClick={() => setFilename('updated.png')}>Update image URL</button>
    </main>
  </TooltipProvider>
}

const remoteMarkdown = new URLSearchParams(window.location.search).has('remoteMarkdown')
createRoot(mount).render(remoteMarkdown ? <RemoteMarkdownHarness /> : <Harness />)
