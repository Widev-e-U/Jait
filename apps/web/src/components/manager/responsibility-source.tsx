import { SelectField } from '@/components/ui/select'
import { useEffect, useState } from 'react'
import type { MessengerSnapshot } from '@jait/shared'
import { apiFetch } from '@/lib/api-fetch'
import { calendarApi } from '@/lib/calendar-api'
import { emailApi } from '@/lib/email-api'
import { getApiUrl } from '@/lib/gateway-url'
import { teamChatApi } from '@/lib/team-chat-api'

interface Choice { id: string, name: string }
const choice = ({ id, name }: Choice) => ({ value: id, label: name })

export function TeamRoomPicker() {
  const [rooms, setRooms] = useState<Choice[]>([])
  useEffect(() => {
    let closed = false
    void teamChatApi.list().then(data => { if (!closed) setRooms(data.rooms) }).catch(() => {})
    return () => { closed = true }
  }, [])
  return <label className="block">Team room<SelectField aria-label="Team room" className="mt-1" name="roomId" defaultValue=""
    emptyLabel="Choose a team room" options={rooms.map(choice)} /></label>
}

export function ResponsibilitySource({ source }: { source: 'calendar' | 'email' | 'messenger' }) {
  const [accounts, setAccounts] = useState<Choice[]>([])
  const [account, setAccount] = useState('')
  const [resources, setResources] = useState<Choice[]>([])
  const [error, setError] = useState('')
  useEffect(() => {
    const controller = new AbortController()
    const { signal } = controller
    async function load() {
      if (source === 'messenger') {
        const response = await apiFetch(`${getApiUrl()}/api/messenger`, { signal })
        if (!response.ok) throw new Error()
        const { snapshot }: { snapshot: MessengerSnapshot } = await response.json()
        if (signal.aborted) return
        if (!snapshot.session || snapshot.status !== 'ready' || !snapshot.assistantAccess) {
          setError('Connect Messenger and enable assistant access to choose a room.')
          return
        }
        const id = snapshot.session.userId
        setAccounts([{ id, name: id }])
        setAccount(id)
        setResources(snapshot.rooms.filter(room => room.membership === 'join' && !room.hidden).map(room => ({ id: room.id, name: room.name })))
        return
      }
      const rows = source === 'calendar' ? await calendarApi.accounts(signal) : await emailApi.accounts()
      if (signal.aborted) return
      const choices = rows.filter(row => row.status === 'connected').map(row => ({ id: row.id, name: row.email || row.displayName }))
      setAccounts(choices)
      if (!choices.length) setError(`Connect a ${source === 'email' ? 'mailbox' : 'calendar'} to use this source.`)
    }
    void load().catch(() => { if (!signal.aborted) setError('Could not load connected accounts.') })
    return () => controller.abort()
  }, [source])
  useEffect(() => {
    if (source !== 'calendar' || !account) return
    let closed = false
    void calendarApi.calendars(account).then(rows => {
      if (!closed) setResources(rows)
    }).catch(() => { if (!closed) setError('Could not load calendars.') })
    return () => { closed = true }
  }, [source, account])
  return <>
    <label className="block">Account<SelectField aria-label="Account" name="accountId" className="mt-1" required
      value={account} onValueChange={value => {
        setAccount(value)
        if (source === 'calendar') { setResources([]); setError('') }
      }}
      emptyLabel={source === 'messenger' ? undefined : 'Choose an account'}
      options={accounts.map(choice)} /></label>
    {source !== 'email' && <label className="block">{source === 'calendar' ? 'Calendar' : 'Conversation'}
      <SelectField key={account} aria-label={source === 'calendar' ? 'Calendar' : 'Conversation'}
        name="resource" className="mt-1" required defaultValue=""
        emptyLabel={source === 'calendar' ? 'Choose a calendar' : 'Choose a conversation'}
        options={resources.map(choice)} />
    </label>}
    {error && <p role="alert" className="text-destructive">{error}</p>}
  </>
}
