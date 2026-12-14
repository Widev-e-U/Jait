import { createRoot } from 'react-dom/client'
import { toast } from 'sonner'
import { NotificationToaster } from '@/components/ui/notification-toaster'
import { buildAgentIdentityToast } from '@/lib/agent-notification-toast'
import { NotificationBell } from '@/components/ui/notification-center'
import { recordNotification } from '@/lib/notification-center'
import '@/index.css'

const progressId = 'backup-progress'

createRoot(document.getElementById('root')!).render(<>
  <button onClick={() => {
    toast.info('First notification', {
      description: 'A very long message '.repeat(30),
      duration: Infinity,
      cancel: { label: 'Mark as read', onClick: () => {} },
      action: { label: 'Open', onClick: () => {} },
    })
    toast('Second notification', { duration: Infinity })
    toast('Third notification', { duration: Infinity })
  }}>Add notifications</button>
  <button onClick={() => {
    const message = {
      id: 'preview', title: 'Sir Push-a-Lot', agentName: 'Sir Push-a-Lot', agentAvatar: 'Nova',
      body: 'The notification preview is ready for review. Long messages now wrap below the avatar so you can read the entire update without opening a new chat. Keyboard focus also reveals the full message.',
      level: 'info' as const, link: '/chat?sessionId=preview',
    }
    recordNotification(message)
    toast(buildAgentIdentityToast({ ...message, actionLabel: 'View reply' }), { duration: Infinity, icon: null })
  }}>Add agent reply</button>
  <NotificationBell />
  <button onClick={() => toast.loading('Backing up workspace', { id: progressId })}>Start backup</button>
  <button onClick={() => toast.success('Backup finished', { id: progressId, duration: 500 })}>Finish backup</button>
  <NotificationToaster />
</>)
