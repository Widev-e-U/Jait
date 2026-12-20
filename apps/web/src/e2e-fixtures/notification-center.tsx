import { createRoot } from 'react-dom/client'
import { NotificationBell, NotificationCornerControls } from '@/components/ui/notification-center'
import { recordNotification } from '@/lib/notification-center'
import { NotificationToaster } from '@/components/ui/notification-toaster'
import { setNativeNotificationsEnabled, triggerSystemNotification } from '@/lib/system-notifications'
import sampleAvatar from '../../../../packages/ui-shared/assets/agent-avatars/pixel.png?inline'
import '@/index.css'

setNativeNotificationsEnabled(false)

createRoot(document.getElementById('root')!).render(<>
  <button onClick={() => {
    recordNotification({ id: 'first', title: 'First notification', body: 'Needs a look', level: 'info' })
    recordNotification({ id: 'second', title: 'Second notification', body: '', level: 'success' })
  }}>Add notifications</button>
  <NotificationCornerControls top={16} />
  <NotificationBell />
  <button onClick={() => {
    void triggerSystemNotification({
      id: 'sample-reply', kind: 'completion', title: 'Response ready', level: 'success',
      body: 'All 13 checks passed on both gateways. I also verified that the chat reopened correctly on mobile.',
      link: '/chat?sessionId=sample',
    })
  }}>Add chat reply</button>
  <button onClick={() => {
    void triggerSystemNotification({ id: 'alice', title: 'Alice', body: 'See you at 4!', roomId: 'alice', iconUrl: sampleAvatar })
    void triggerSystemNotification({ id: 'project', title: 'Project group', body: 'Meeting notes are ready.', roomId: 'project' })
  }}>Add Messenger notifications</button>
  <button onClick={() => {
    const update = { source: 'agent', body: '', level: 'info' } as const
    recordNotification({ ...update, id: 'build', title: 'Build started on devbox and is still running', createdAt: Date.now() - 120_000 })
    recordNotification({ ...update, id: 'track', title: 'Track 6 is waiting for the build to finish' })
    recordNotification({ ...update, id: 'queue', title: 'Queue still frozen: no runs settled after the retry' })
  }}>Add agent updates</button>
  <NotificationToaster />
</>)
