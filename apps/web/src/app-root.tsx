import { NotificationToaster } from '@/components/ui/notification-toaster'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { HotkeysProvider } from '@/components/hotkeys'
import { MessengerProvider } from '@/components/messenger/messenger-provider'
import { IntegrationConnectionsProvider } from '@/hooks/useIntegrationConnections'
import App from './App'

export default function AppRoot({ startInChat }: { startInChat?: boolean }) {
  return (
    <MessengerProvider>
      <IntegrationConnectionsProvider>
        <ConfirmDialogProvider>
          <HotkeysProvider>
            <App startInChat={startInChat} />
            <NotificationToaster />
          </HotkeysProvider>
        </ConfirmDialogProvider>
      </IntegrationConnectionsProvider>
    </MessengerProvider>
  )
}
