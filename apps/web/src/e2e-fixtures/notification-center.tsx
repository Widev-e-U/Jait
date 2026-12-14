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
    void triggerSystemNotification({ id: 'alice', title: 'Alice', body: 'See you at 4!', roomId: 'alice', iconUrl: sampleAvatar })
    void triggerSystemNotification({ id: 'project', title: 'Project group', body: 'Meeting notes are ready.', roomId: 'project' })
  }}>Add Messenger notifications</button>
  <NotificationToaster />
</>)
