import { NotificationToaster } from '@/components/ui/notification-toaster'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { HotkeysProvider } from '@/components/hotkeys'
import { MessengerProvider } from '@/components/messenger/messenger-provider'
import App from './App'

export default function AppRoot({ startInChat }: { startInChat?: boolean }) {
  return (
    <MessengerProvider>
      <ConfirmDialogProvider>
        <HotkeysProvider>
          <App startInChat={startInChat} />
          <NotificationToaster />
        </HotkeysProvider>
      </ConfirmDialogProvider>
    </MessengerProvider>
  )
}
