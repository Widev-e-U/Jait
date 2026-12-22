import { useEffect, useState } from 'react'
import type { MessengerSnapshot } from '@jait/shared'
import { apiFetch } from '@/lib/api-fetch'
import { calendarApi } from '@/lib/calendar-api'
import { emailApi } from '@/lib/email-api'
import { getApiUrl } from '@/lib/gateway-url'
import { teamChatApi } from '@/lib/team-chat-api'

interface Choice { id: string, name: string }
const selectClass = 'mt-1 block w-full min-w-0 rounded-md border bg-background p-2'

export function TeamRoomPicker() {
  const [rooms, setRooms] = useState<Choice[]>([])
  useEffect(() => {
    let closed = false
    void teamChatApi.list().then(data => { if (!closed) setRooms(data.rooms) }).catch(() => {})
    return () => { closed = true }
  }, [])
  return <label className="block">Team room<select className={selectClass} name="roomId" defaultValue="">
    <option value="">Choose a team room</option>
    {rooms.map(room => <option key={room.id} value={room.id}>{room.name}</option>)}
  </select></label>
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
    <label className="block">Account<select name="accountId" className={selectClass} required value={account} onChange={event => {
      setAccount(event.target.value)
      if (source === 'calendar') { setResources([]); setError('') }
    }}>
      {source !== 'messenger' && <option value="">Choose an account</option>}
      {accounts.map(a => <option key={a.id} value={a.id}>{a.name}</option>)}
    </select></label>
    {source !== 'email' && <label className="block">{source === 'calendar' ? 'Calendar' : 'Conversation'}
      <select key={account} name="resource" className={selectClass} required defaultValue="">
        <option value="">{source === 'calendar' ? 'Choose a calendar' : 'Choose a conversation'}</option>
        {resources.map(r => <option key={r.id} value={r.id}>{r.name}</option>)}
      </select>
    </label>}
    {error && <p role="alert" className="text-destructive">{error}</p>}
  </>
}
