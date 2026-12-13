import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from 'react'
import type { JaitIntegration } from '@jait/shared'
import { useAuth } from '@/hooks/useAuth'
import { useMessengerConnection } from '@/components/messenger/messenger-provider'
import { calendarApi } from '@/lib/calendar-api'
import { isDeviceCalendarAvailable } from '@/lib/device-calendar'
import { emailApi } from '@/lib/email-api'
import { INTEGRATION_ACCOUNTS_CHANGED } from '@/lib/integration-events'

type Connections = Partial<Record<JaitIntegration, boolean>>

const EMPTY_CONNECTIONS: Connections = {}
const IntegrationConnections = createContext<Connections>(EMPTY_CONNECTIONS)

export function useIntegrationConnections() {
  return useContext(IntegrationConnections)
}

export function IntegrationConnectionsProvider({ children }: { children: ReactNode }) {
  const { user } = useAuth()
  const owner = user?.id
  const messenger = useMessengerConnection()
  const [accounts, setAccounts] = useState<{ owner: string; connections: Connections }>()

  useEffect(() => {
    if (!owner) {
      setAccounts(undefined)
      return
    }
    let generation = 0
    const refresh = () => {
      const current = ++generation
      void Promise.allSettled([emailApi.accounts(), calendarApi.accounts()]).then(([email, calendar]) => {
        if (current !== generation) return
        setAccounts(previous => ({ owner, connections: {
          ...(previous?.owner === owner ? previous.connections : {}),
          ...(email.status === 'fulfilled' ? {
            email: (email.value ?? []).length > 0, outlook: (email.value ?? []).some(account => account.provider === 'outlook'),
          } : {}),
          ...(calendar.status === 'fulfilled' ? { calendar: (calendar.value ?? []).length > 0 } : {}),
        } }))
      })
    }
    refresh()
    window.addEventListener('focus', refresh)
    window.addEventListener(INTEGRATION_ACCOUNTS_CHANGED, refresh)
    return () => {
      generation++
      window.removeEventListener('focus', refresh)
      window.removeEventListener(INTEGRATION_ACCOUNTS_CHANGED, refresh)
    }
  }, [owner])

  const connections = accounts && accounts.owner === owner ? accounts.connections : EMPTY_CONNECTIONS
  const calendar = isDeviceCalendarAvailable() || connections.calendar
  const value = useMemo(() => ({ ...connections, messenger, calendar }), [connections, messenger, calendar])
  return <IntegrationConnections.Provider value={value}>{children}</IntegrationConnections.Provider>
}
