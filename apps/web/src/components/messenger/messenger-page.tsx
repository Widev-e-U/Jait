import type { MessengerMentionMember } from '@jait/shared'
import { mentionChoices } from '@/lib/messenger/mentions'
import { toast } from 'sonner'
import { useUrlSearchState } from '@/hooks/useUrlSearchState'
import { automaticReadAllowed } from '@/lib/messenger/notification-actions'
import { forwardRef, useCallback, useContext, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type ComponentProps, type CSSProperties, type FormEvent, type ReactNode } from 'react'
import { ChevronDown, Loader2, LockKeyhole, MessageCircle, MoreHorizontal, Reply, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Conversation } from '@/components/chat/conversation'
import { AlbumViewer, MessengerBubble } from './messenger-message'
import { MessengerStatusView } from './messenger-status-view'
import { MessengerOptions } from './messenger-options'
import { dayDividerLabel, needsDayDivider } from '@/lib/messenger/dates'
import { messageGroupPositions } from '@/lib/messenger/grouping'
import { channelThreads } from '@/lib/messenger/channel-threads'
import type { UserMessageSegment } from '@/lib/user-message-segments'
import { collectAttachments } from '@/components/chat/attachment-list'
import type { ChatAttachment } from '@/hooks/useChat'
import { ALBUM_PREVIEW_SIZE, imageMessageGroups } from '@/lib/messenger/image-groups'
import { DropdownMenu, DropdownMenuTrigger, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator } from '@/components/ui/dropdown-menu'
import { useConfirmDialog } from '@/components/ui/confirm-dialog'
import { PromptInput, type PromptInputHandle } from '@/components/chat/prompt-input'
import { ConversationComposer } from '@/components/chat/chat-composer-surface'
import { ConversationHeader } from '@/components/chat/conversation-header'
import { ConversationMessageTime } from '@/components/chat/conversation-bubble'
import { useVoiceRecording } from '@/hooks/useVoiceRecording'
import type { SttProvider } from '@/hooks/useAuth'
import { appendTranscript } from '@/lib/transcript-merge'
import { useIsMobile } from '@/hooks/useIsMobile'
import { MessengerContext, useMessenger, useMessengerBadge } from './messenger-provider'
import { MAX_ATTACHMENT_BYTES, isStatusRoom, messengerError, presenceLabel, type MessengerMessage, type MessengerRoom } from '@/lib/messenger/model'
import { chatListAvatarProps, messageAvatarProps } from '@/lib/messenger/room-avatar'
import { MessengerPeerAvatar } from './messenger-peer'
import { CenteredBadgeText } from '@/components/ui/centered-badge-text'
import { TooltipHint } from '@/components/ui/tooltip'
import { DeliveryIndicator } from '@/components/chat/delivery-indicator'
import { useMessengerListHidden } from '@/lib/messenger/list-visibility'
import { MessengerFilterBar, MessengerHeaderBar, type ChatFilter } from './messenger-services-bar'
import { hasServiceLogo, ServiceLogo } from './service-logo'

function useMessageArrival(roomId: string | null, messages: MessengerMessage[]) {
  const previous = useRef<{ roomId: string | null; messages: MessengerMessage[]; openedAt: number } | null>(null)
  const arrivals = useRef(new Map<string, number>())

  useLayoutEffect(() => {
    const now = Date.now()
    const last = previous.current
    const sameRoom = last?.roomId === roomId
    const openedAt = sameRoom ? last.openedAt : now
    previous.current = { roomId, messages, openedAt }
    if (!sameRoom) {
      arrivals.current.clear()
      return
    }
    for (const [id, expires] of arrivals.current) {
      if (expires <= now) arrivals.current.delete(id)
    }
    const latest = last.messages.at(-1)
    const cutoff = latest?.timestamp ?? openedAt
    const knownIds = new Set(last.messages.map(message => message.id))
    const pendingBodies = new Set(last.messages.filter(message => message.own && message.pending).map(message => message.body))
    for (let index = messages.length - 1; index >= 0; index--) {
      const message = messages[index]!
      if (message.id === latest?.id || message.timestamp < cutoff) break
      if (knownIds.has(message.id)) continue
      // Acknowledgement replaces an optimistic message ID in the gateway store.
      if (message.own && !message.pending && pendingBodies.has(message.body)) continue
      arrivals.current.set(message.id, now + 250)
    }
  }, [roomId, messages])

  return useCallback((id: string) => {
    const expires = arrivals.current.get(id)
    arrivals.current.delete(id)
    return expires !== undefined && expires > Date.now()
  }, [])
}

function MessengerTypingIndicator({ label, className }: { label: string; className: string }) {
  return (
    <span role="status" className={`flex min-w-0 items-center gap-1.5 text-xs leading-4 ${className}`}>
      <span className="truncate">{label}</span>
      <span aria-hidden="true" className="inline-flex shrink-0 items-center gap-0.5">
        {[0, 120, 240].map(delay => (
          <span key={delay} className="size-1 rounded-full bg-current motion-safe:animate-bounce" style={{ animationDelay: `${delay}ms` }} />
        ))}
      </span>
    </span>
  )
}

function StagedFile({ file, onRemove }: { file: File; onRemove: () => void }) {
  const [url, setUrl] = useState<string>()
  useEffect(() => {
    if (!file.type.startsWith('image/')) return
    const objectUrl = URL.createObjectURL(file)
    setUrl(objectUrl)
    return () => URL.revokeObjectURL(objectUrl)
  }, [file])
  return <div className="relative">
    {url
      ? <img src={url} alt={file.name} className="h-20 w-20 rounded-md object-cover" />
      : <div className="flex h-20 max-w-40 items-center rounded-md border bg-background px-2 text-xs"><span className="truncate">{file.name}</span></div>}
    <Button type="button" variant="secondary" size="icon" className="absolute -right-1.5 -top-1.5 h-5 w-5 rounded-full" aria-label={`Remove ${file.name}`} onClick={onRemove}><X className="h-3 w-3" /></Button>
  </div>
}

type MessengerComposerHandle = { reset: () => void; setDraft: (value: string) => void; focus: () => void }

/** Let the editor own local edits while the page retains drafts for room switches. */
type MessengerComposerProps = Omit<ComponentProps<typeof PromptInput>, 'value' | 'onChange'> & {
  initialDraft: string
  initialSegments?: UserMessageSegment[]
  onDraftChange: (value: string, segments: UserMessageSegment[]) => void
  mentionMembers?: MessengerMentionMember[]
}

const MessengerComposer = forwardRef<MessengerComposerHandle, MessengerComposerProps>(function MessengerComposer({ initialDraft, initialSegments, onDraftChange, mentionMembers, ...props }, ref) {
  const [draft] = useState(() => ({ value: initialDraft, segments: initialSegments }))
  const input = useRef<PromptInputHandle>(null)
  const [query, setQuery] = useState<{ prefix: string; text: string }>()
  const [active, setActive] = useState(0)
  const choices = useMemo(() => mentionChoices(mentionMembers ?? []), [mentionMembers])
  const matches = !props.disabled && query ? choices.filter(({ name, userId }) => {
    const text = query.text.toLowerCase()
    return name.toLowerCase().includes(text) || userId.slice(1).toLowerCase().startsWith(text)
  }).slice(0, 6) : []
  const selected = Math.min(active, matches.length - 1)
  const select = (member: (typeof choices)[number]) => {
    if (!query) return
    input.current?.replaceDraftText(`${query.prefix}@${member.label} `)
    setQuery(undefined)
    input.current?.focus()
  }
  useImperativeHandle(ref, () => ({
    reset: () => { setQuery(undefined); input.current?.reset() },
    setDraft: next => input.current?.replaceDraftText(next),
    focus: () => input.current?.focus(),
  }), [])
  const editor = <PromptInput {...props} {...draft} ref={input} onChange={value => {
    onDraftChange(value, input.current?.getSegments() ?? [])
    const match = mentionMembers?.length ? /(^|[\s([{,])@([^@\r\n]*)$/.exec(value) : null
    setQuery(match && match[2]!.length <= 512 ? { prefix: value.slice(0, match.index + match[1]!.length), text: match[2]! } : undefined)
    setActive(0)
  }} />
  if (props.messengerService?.toLowerCase() !== 'teams') return editor
  return <div className="relative" onBlur={event => {
    if (!event.currentTarget.contains(event.relatedTarget)) setQuery(undefined)
  }} onKeyDownCapture={event => {
    if (!matches.length || event.nativeEvent.isComposing || !(event.target as HTMLElement).isContentEditable) return
    if (!['Escape', 'ArrowDown', 'ArrowUp', 'Enter', 'Tab'].includes(event.key)
      || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return
    event.preventDefault()
    event.stopPropagation()
    if (event.key === 'Escape') setQuery(undefined)
    else if (event.key === 'ArrowDown') setActive((selected + 1) % matches.length)
    else if (event.key === 'ArrowUp') setActive((selected + matches.length - 1) % matches.length)
    else select(matches[selected]!)
  }}>
    <span role="status" className="sr-only">{matches[selected]?.name}</span>
    {!!matches.length && <ul aria-label="Mention a Teams participant" className="absolute bottom-full z-20 mb-1 w-full max-w-80 rounded-lg border bg-popover p-1 text-popover-foreground shadow-md">
      {matches.map((member, index) => <li key={member.userId}>
        <button type="button" className={'flex min-h-9 w-full flex-col justify-center rounded px-2 py-1 text-left text-sm hover:bg-accent ' + (index === selected ? 'bg-accent' : '')}
          onPointerDown={event => event.preventDefault()} onClick={() => select(member)}>
          <span className="max-w-full truncate font-medium text-blue-700 dark:text-blue-300">{member.name.startsWith('@') ? member.name : '@' + member.name}</span>
          {member.label !== member.name && !member.name.startsWith('@') && <span className="max-w-full truncate text-xs text-muted-foreground">{member.userId}</span>}
        </button>
      </li>)}
    </ul>}
    {editor}
  </div>
})

/** Provider name for a chat row; a tenant-based provider names its tenant, e.g. "Teams (EVN Tenant)". */
function providerTooltip(room: MessengerRoom) {
  return room.service.toLowerCase() === 'teams' && room.network ? `${room.service} (${room.network})` : room.service
}

const LIST_DELIVERY_LABELS = {
  sending: 'Sending',
  sent: 'Sent',
  received: 'Delivered',
  read: 'Read',
  failed: 'Not sent',
} as const
const LIST_MIN = 240
const LIST_MAX = 520

function saveListWidth(width: number) {
  localStorage.setItem('jait.messenger.list-width', String(width))
}

// Keep resize updates on the sidebar wrapper so its rows and the timeline can reuse their render.
function MessengerConversationList({ children, className, onHide }: { children: ReactNode; className: string; onHide: () => void }) {
  const [width, setWidth] = useState(() => {
    const stored = Number.parseInt(localStorage.getItem('jait.messenger.list-width') ?? '', 10)
    return Number.isFinite(stored) ? Math.min(LIST_MAX, Math.max(LIST_MIN, stored)) : 320
  })
  const drag = useRef<{ x: number; width: number; latestWidth: number } | null>(null)
  const finishDrag = useCallback(() => {
    const current = drag.current
    if (!current) return
    drag.current = null
    document.documentElement.classList.remove('is-dragging-col-resize')
    if (current.latestWidth !== current.width) saveListWidth(current.latestWidth)
  }, [])
  useEffect(() => finishDrag, [finishDrag])

  return <aside data-desktop-side-panel aria-label="Conversations" style={{ '--list-w': width + 'px' } as CSSProperties} className={className + 'relative w-full shrink-0 flex-col border-r md:w-[var(--list-w)]'}>
    <div role="separator" aria-label="Resize conversations list" aria-orientation="vertical" aria-valuemin={LIST_MIN} aria-valuemax={LIST_MAX} aria-valuenow={width} tabIndex={0}
      className="sash-handle absolute inset-y-0 right-0 z-20 hidden w-3 translate-x-1/2 cursor-col-resize touch-none outline-none md:block"
      onKeyDown={event => {
        if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return
        event.preventDefault()
        const next = Math.min(LIST_MAX, Math.max(LIST_MIN, width + (event.key === 'ArrowRight' ? 12 : -12)))
        if (next === width) return
        setWidth(next)
        saveListWidth(next)
      }}
      onPointerDown={event => {
        event.preventDefault()
        drag.current = { x: event.clientX, width, latestWidth: width }
        event.currentTarget.setPointerCapture(event.pointerId)
        document.documentElement.classList.add('is-dragging-col-resize')
      }}
      onPointerMove={event => {
        const start = drag.current
        if (!start) return
        const raw = start.width + event.clientX - start.x
        if (raw < LIST_MIN - 40) {
          finishDrag()
          onHide()
          return
        }
        const next = Math.min(LIST_MAX, Math.max(LIST_MIN, Math.round(raw)))
        if (next === start.latestWidth) return
        start.latestWidth = next
        setWidth(next)
      }}
      onLostPointerCapture={finishDrag} />
    {children}
  </aside>
}

function ConnectionForm() {
  const { store, snapshot } = useMessenger()
  const [homeserver, setHomeserver] = useUrlSearchState('messenger', 'homeserver')
  const [username, setUsername] = useUrlSearchState('messenger', 'username')
  const [password, setPassword] = useState('')
  const [token, setToken] = useState('')
  const [useToken, setUseToken] = useState(false)
  const busy = snapshot.status === 'connecting' || snapshot.status === 'syncing'
  const submit = async (event: FormEvent) => {
    event.preventDefault()
    const input = { homeserver, username, password, accessToken: useToken ? token : undefined }
    setPassword('')
    setToken('')
    await store.connect(input)
  }
  return <div className="m-auto w-full max-w-lg space-y-6 p-5 sm:p-8">
    <div className="space-y-2">
      <div className="flex h-12 w-12 items-center justify-center rounded-2xl bg-primary/10 text-primary"><MessageCircle className="h-6 w-6" /></div>
      <h2 className="workspace-title">All your conversations, together</h2>
      <p className="text-sm text-muted-foreground">Connect a Matrix account to read and reply to your conversations here. Your server’s bridges bring in your other messaging accounts.</p>
    </div>
    <form className="space-y-4" onSubmit={event => void submit(event)}>
      <label className="block space-y-1.5 text-sm">Homeserver URL<Input type="url" placeholder="https://matrix.example.com" value={homeserver} onChange={event => setHomeserver(event.target.value)} required autoComplete="url" disabled={busy} /></label>
      {useToken ? <label className="block space-y-1.5 text-sm">Device access token<Input type="password" value={token} onChange={event => setToken(event.target.value)} required autoComplete="off" disabled={busy} /></label> : <>
        <label className="block space-y-1.5 text-sm">Matrix username<Input value={username} onChange={event => setUsername(event.target.value)} placeholder="@you:example.com" required autoComplete="username" disabled={busy} /></label>
        <label className="block space-y-1.5 text-sm">Matrix password<Input type="password" value={password} onChange={event => setPassword(event.target.value)} required autoComplete="current-password" disabled={busy} /></label>
      </>}
      {snapshot.error && <p role="alert" className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-sm text-destructive">{snapshot.error}</p>}
      <Button type="submit" className="w-full gap-2" disabled={busy}>{busy && <Loader2 className="h-4 w-4 animate-spin" />}{busy ? 'Connecting…' : 'Connect Matrix'}</Button>
      <button type="button" className="text-xs text-muted-foreground underline" disabled={busy} onClick={() => { setUseToken(!useToken); setPassword(''); setToken('') }}>{useToken ? 'Use a password instead' : 'Use a device access token (SSO accounts)'}</button>
    </form>
    {(busy || snapshot.error) && <Button variant="outline" size="sm" onClick={() => void store.disconnect().catch(() => {})}>{busy ? 'Cancel connection' : 'Clear saved connection'}</Button>}
    <p className="text-xs text-muted-foreground">Your password is never saved. Your gateway keeps one Matrix connection and its encryption keys for all your signed-in Jait devices. Messages are not sent to AI unless you enable assistant access in Connections.</p>
    <details className="rounded-lg border p-4 text-sm">
      <summary className="cursor-pointer font-medium">Need a Matrix server?</summary>
      <p className="mt-3 text-muted-foreground">Use an existing homeserver, or run Jait’s optional Synapse deployment. It runs separately and keeps working when Jait is closed.</p>
      <a className="mt-2 inline-block underline" href="https://github.com/Widev-e-U/Jait/blob/main/docs/messenger.md" target="_blank" rel="noreferrer">Self-hosting and bridge setup</a>
    </details>
  </div>
}

/** The auth user is briefly null during token refresh; render nothing instead of crashing the route. */
export default function MessengerPage(props: { token?: string | null; sttProvider?: SttProvider }) {
  return useContext(MessengerContext) ? <MessengerPageContent {...props} /> : null
}

function MessengerPageContent({ token = null, sttProvider = 'whisper' }: { token?: string | null; sttProvider?: SttProvider }) {
  const { store, snapshot } = useMessenger()
  const { count: unreadCount, excluded, setExcluded } = useMessengerBadge()
  const confirm = useConfirmDialog()
  const historyBusy = useRef(false)
  const initialHistoryPrepared = useRef(false)
  const historyErrorToast = useRef<string | number | undefined>(undefined)
  const [loadingHistory, setLoadingHistory] = useState(false)
  const [albumView, setAlbumView] = useState<{ roomId: string; attachments: NonNullable<MessengerMessage['attachment']>[]; index: number } | null>(null)
  const [historyFailedRoom, setHistoryFailedRoom] = useState<string | null>(null)
  // Messenger options are their own page (`/messenger/settings`), not a drawer over the conversation list.
  // The older `?pane=options` links still open it.
  const readOptionsOpen = () => window.location.pathname.replace(/\/+$/, '') === '/messenger/settings' || new URLSearchParams(window.location.search).get('pane') === 'options'
  const [optionsOpen, setOptionsOpen] = useState(readOptionsOpen)
  useEffect(() => {
    const sync = () => setOptionsOpen(readOptionsOpen())
    sync()
    window.addEventListener('popstate', sync)
    return () => window.removeEventListener('popstate', sync)
  }, [])
  const setPane = (pane: '' | 'options') => {
    const url = new URL(window.location.href)
    url.searchParams.delete('pane')
    if (pane) url.searchParams.delete('roomId')
    url.pathname = pane ? '/messenger/settings' : '/messenger'
    window.history.pushState(window.history.state, '', url.pathname + url.search + url.hash)
    setOptionsOpen(!!pane)
  }
  const [listHidden, updateListHidden] = useMessengerListHidden()
  // One search field drives conversations, loaded-message results, and the open conversation.
  // Older links that used `messageQ` still restore their query.
  const [search, setSearch] = useUrlSearchState('messenger', 'q', () => new URLSearchParams(window.location.search).get('messageQ') ?? '')
  const [serviceValue, setService] = useUrlSearchState('messenger', 'service')
  const service = serviceValue || 'All'
  const [filterValue, setFilterValue] = useUrlSearchState('messenger', 'filter')
  const chatFilter: ChatFilter = (['unread', 'direct', 'groups', 'hidden'] as const).find(item => item === filterValue) ?? 'all'
  const setChatFilter = (filter: ChatFilter) => {
    if (filter === 'unread') {
      setSearch('')
      setService('')
    }
    setFilterValue(filter === 'all' ? '' : filter)
  }
  const hiddenOpen = chatFilter === 'hidden'
  const drafts = useRef<Record<string, string>>({})
  const [replies, setReplies] = useState<Record<string, NonNullable<MessengerMessage['replyTo']>>>({})
  const [busy, setBusy] = useState(false)
  /** Pasted or picked files wait here so a caption can be added and "view once" chosen before sending. */
  const [staged, setStaged] = useState<Record<string, File[]>>({})
  const [viewOnce, setViewOnce] = useState(false)
  useEffect(() => {
    if (snapshot.error) toast.error(snapshot.error, { id: 'messenger-connection-error' })
    else toast.dismiss('messenger-connection-error')
  }, [snapshot.error])
  const draftSegments = useRef<Record<string, UserMessageSegment[]>>({})
  const composerRef = useRef<MessengerComposerHandle>(null)
  const mobile = useIsMobile()
  const roomId = snapshot.selectedRoomId
  const room = snapshot.rooms.find(room => room.id === roomId)
  const statusRoom = !!room && (room.status || room.kind === 'status' || isStatusRoom(room))
  const mounted = useRef(true)
  useEffect(() => { mounted.current = true; return () => { mounted.current = false } }, [])
  const { voiceRecording, voiceTranscribing, voiceLevels, handleVoiceInput, stopRecordingAndTranscribe } = useVoiceRecording({
    token,
    activeSessionId: 'messenger-dictation',
    sttProvider,
    // Every recording supplies its own room-bound target below.
    setInputValue: () => {},
    onAuthRequired: () => toast.error('Sign in to Jait to use dictation.'),
  })
  const dictate = () => {
    if (!roomId || !ready || busy || voiceRecording || voiceTranscribing) return
    const target = roomId
    const session = snapshot.session
    void handleVoiceInput({ onTranscript: text => {
      if (!mounted.current || store.getSnapshot().session !== session) return
      drafts.current[target] = appendTranscript(drafts.current[target] ?? '', text)
      if (store.getSnapshot().selectedRoomId === target) composerRef.current?.setDraft(drafts.current[target]!)
    } })
  }
  const ready = snapshot.status === 'ready'
  const connected = !!snapshot.session
  const matchesSearch = (message: MessengerMessage) => !search || (!message.unableToDecrypt && message.body.toLowerCase().includes(search.toLowerCase()))
  const takeArrival = useMessageArrival(optionsOpen || statusRoom || !room ? null : roomId, snapshot.messages)
  const messages = snapshot.messages.filter(matchesSearch)
  const threads = room?.kind === 'channel' && !search
    ? channelThreads(messages, room.service.toLowerCase() === 'teams') : null
  const timeline = threads?.roots ?? messages
  // Consecutive messages from the same sender render as one run: one avatar, tighter spacing.
  const groupPositions = messageGroupPositions(timeline)
  const imageGroups = threads ? imageMessageGroups(timeline) : imageMessageGroups(snapshot.messages, matchesSearch)
  // Message hits are independent of the conversation-name filter: only the service filter narrows them.
  const searchResults = store.searchLoadedMessages(search).filter(item => excluded.includes(item.roomId) === hiddenOpen && (service === 'All' || snapshot.rooms.some(room => room.id === item.roomId && room.service === service)))
  // Teams (Matrix spaces or bridge workspaces) group their channels instead of listing them flat.
  const [collapsedTeams, setCollapsedTeams] = useState<Set<string>>(() => new Set())
  const toggleTeam = (name: string) => setCollapsedTeams(current => {
    const next = new Set(current)
    if (next.has(name)) next.delete(name)
    else next.add(name)
    return next
  })
  const { rooms, teams, chatRooms } = useMemo(() => {
    const isUnread = (room: MessengerRoom) => room.kind !== 'team' && (room.unread > 0 || !!room.markedUnread)
    const matchesChatFilter = (room: MessengerRoom) => chatFilter === 'all' || chatFilter === 'hidden' || (chatFilter === 'unread' ? isUnread(room) : chatFilter === 'direct' ? !!room.peer : (room.kind ?? 'chat') === 'chat' && !room.peer)
    const hiddenRooms = new Set(excluded)
    const query = search.toLowerCase()
    const visibleRooms = snapshot.rooms.filter(room => hiddenRooms.has(room.id) === hiddenOpen && (service === 'All' || room.service === service) && (room.name + ' ' + room.network + ' ' + (room.team ?? '')).toLowerCase().includes(query))
    const rooms = visibleRooms.filter(matchesChatFilter)
    const teams = new Map<string, { hub: MessengerRoom | null; channels: MessengerRoom[] }>()
    for (const room of chatFilter === 'unread' ? visibleRooms : rooms) if (room.kind === 'team') teams.set(room.name, { hub: room, channels: [] })
    for (const room of rooms) {
      if (room.kind !== 'channel') continue
      const name = room.team ?? room.network ?? 'Channels'
      const entry = teams.get(name) ?? { hub: null, channels: [] }
      entry.channels.push(room)
      teams.set(name, entry)
    }
    if (chatFilter === 'unread') {
      for (const [name, entry] of teams) {
        if (entry.channels.length === 0) teams.delete(name)
      }
    }
    const chatRooms = rooms.filter(room => room.kind !== 'channel' && room.kind !== 'team')
    return { rooms, teams, chatRooms }
  }, [snapshot.rooms, excluded, hiddenOpen, service, search, chatFilter])
  const roomRow = (item: MessengerRoom, channel = false) => (
    <div key={item.id} role="group" aria-label={'Conversation ' + item.name} data-room-kind={item.kind ?? 'chat'} className={'group/room flex min-w-0 items-center border-b border-border/50 ' + (item.id === roomId ? 'bg-secondary' : 'hover:bg-muted/60 [&:has([data-state=open])]:bg-muted/60')}>
      <button onClick={() => { selectRoom(item.id); if (item.membership === 'invite' && item.service.toLowerCase() === 'teams') void act(() => store.join(item.id)) }} aria-pressed={item.id === roomId} className="flex min-w-0 flex-1 items-center gap-2.5 px-3 py-2.5 text-left">
        <MessengerPeerAvatar size="list" {...chatListAvatarProps(item, channel)} />
        <span className="min-w-0 flex-1">
          <span className="flex min-w-0 items-center gap-2">
            <span className="truncate text-sm font-medium leading-4">{channel ? '#' + item.name : item.name}</span>
            <TooltipHint content={[providerTooltip(item), item.membership === 'invite' ? 'Invitation' : ''].filter(Boolean).join(' · ')}>
              <span className="inline-flex shrink-0 items-center text-2xs leading-4 text-muted-foreground">
                {hasServiceLogo(item.service)
                  ? <ServiceLogo service={item.service} className="size-4 shrink-0" />
                  : <span className="truncate">{item.service}</span>}
              </span>
            </TooltipHint>
          </span>
          {item.typing?.length
            ? <MessengerTypingIndicator
                className="mt-0.5 font-medium text-primary"
                label={item.peer || (item.typing.length === 1 && item.typing[0] === item.name) ? 'typing' : item.typing.length === 1 ? `${item.typing[0]} is typing` : `${item.typing.length} people are typing`}
              />
            : <span className="mt-0.5 flex min-w-0 items-center gap-1 text-xs leading-4 text-muted-foreground">
              {item.latestDelivery && <DeliveryIndicator state={item.latestDelivery} label={LIST_DELIVERY_LABELS[item.latestDelivery]} tooltip={false} />}
              <span className="block min-w-0 truncate">{item.preview}</span>
            </span>}
        </span>
        {(item.unread > 0 || item.markedUnread) && <span aria-label={item.unread > 0 ? `${item.unread} unread messages` : 'Unread'} className="flex h-5 min-w-5 shrink-0 items-center justify-center rounded-full bg-primary px-1 text-center text-[10px] font-semibold leading-none text-primary-foreground">{item.unread > 99 ? '99+' : item.unread || '•'}</span>}
      </button>
      {roomMenu(item, 'Options for ' + item.name, true)}
    </div>
  )

  useEffect(() => {
    store.setPageActive?.(true)
    const selectFromUrl = () => {
      const params = new URLSearchParams(window.location.search)
      if (params.get('action') === 'mark-read') return
      const id = params.get('roomId')
      store.selectRoom(id)
    }
    const initialUrl = new URL(window.location.href)
    if (!initialHistoryPrepared.current && initialUrl.searchParams.has('roomId') && initialUrl.searchParams.get('action') !== 'mark-read') {
      const roomUrl = initialUrl.pathname + initialUrl.search + initialUrl.hash
      initialUrl.searchParams.delete('roomId')
      window.history.replaceState(window.history.state, '', initialUrl.pathname + initialUrl.search + initialUrl.hash)
      window.history.pushState(window.history.state, '', roomUrl)
    }
    initialHistoryPrepared.current = true
    selectFromUrl()
    window.addEventListener('popstate', selectFromUrl)
    return () => {
      store.setPageActive?.(false)
      window.removeEventListener('popstate', selectFromUrl)
    }
  }, [store])

  useEffect(() => {
    store.setVisibleRoom(roomId)
    let cancelled = false
    const markRead = () => {
      void automaticReadAllowed().then(allowed => {
        if (!cancelled && ready && room && !statusRoom && allowed && document.visibilityState === 'visible' && document.hasFocus()) return store.markRead(roomId, undefined, true)
      }).catch(() => {})
    }
    markRead()
    window.addEventListener('focus', markRead)
    document.addEventListener('visibilitychange', markRead)
    return () => {
      cancelled = true
      store.setVisibleRoom(null)
      window.removeEventListener('focus', markRead)
      document.removeEventListener('visibilitychange', markRead)
    }
  }, [store, roomId, room?.id, snapshot.messages.at(-1)?.id, ready, statusRoom])

  useEffect(() => {
    if (!snapshot.session) { drafts.current = {}; draftSegments.current = {}; setReplies({}) }
  }, [snapshot.session])
  const act = async (action: () => Promise<unknown>, errorText?: string) => {
    setBusy(true)
    try { await action() }
    catch (error) { toast.error(errorText ?? messengerError(error)) }
    finally { setBusy(false) }
  }
  const selectRoom = (id: string | null) => {
    store.selectRoom(id)
    setHistoryFailedRoom(null)
    if (historyErrorToast.current !== undefined) toast.dismiss(historyErrorToast.current)
    const url = new URL(window.location.href)
    const hadRoom = url.searchParams.has('roomId')
    if (id) url.searchParams.set('roomId', id)
    else url.searchParams.delete('roomId')
    const target = url.pathname + url.search + url.hash
    if (id && !hadRoom) window.history.pushState(window.history.state, '', target)
    else window.history.replaceState(window.history.state, '', target)
  }
  const replyToMessage = (target: MessengerMessage) => {
    if (!roomId) return
    setReplies(current => ({ ...current, [roomId]: { id: target.id, sender: target.sender, body: target.body.slice(0, 300) } }))
    composerRef.current?.focus()
    requestAnimationFrame(() => composerRef.current?.focus())
  }
  const stageFiles = (target: string, files: File[]) => setStaged(current => ({ ...current, [target]: [...(current[target] ?? []), ...files] }))
  const unstageFile = (target: string, file: File) => setStaged(current => {
    const rest = (current[target] ?? []).filter(item => item !== file)
    if (rest.length) return { ...current, [target]: rest }
    const { [target]: _empty, ...others } = current
    return others
  })
  const sendStaged = (target: string, inline = collectAttachments(undefined, draftSegments.current[target])) => {
    const pasted = inline.map(({ data, name, mimeType }) => {
      const bytes = Uint8Array.from(atob(data.replace(/^data:[^,]*,/, '')), byte => byte.charCodeAt(0))
      return new File([bytes], name, { type: mimeType })
    })
    const files = [...pasted, ...(staged[target] ?? [])]
    if (!files.length) return
    const text = (drafts.current[target] ?? '').trim()
    const once = viewOnce
    setStaged(current => { const { [target]: _sent, ...rest } = current; return rest })
    setViewOnce(false)
    composerRef.current?.reset()
    drafts.current[target] = ''
    setReplies(current => { const { [target]: _sent, ...rest } = current; return rest })
    // Upload without the global busy lock: the store renders each file as a pending message.
    void (async () => {
      try {
        // The caption rides on the first file only.
        for (const [index, file] of files.entries()) await store.sendAttachment(target, file, { ...(index === 0 && text ? { caption: text } : {}), ...(once ? { viewOnce: true } : {}) })
      } catch (error) { toast.error(messengerError(error)) }
    })()
  }
  const send = (_chips?: unknown, inline: ChatAttachment[] = []) => {
    if (!roomId || busy || !ready) return
    if (inline.length || staged[roomId]?.length) { sendStaged(roomId, inline); return }
    const target = roomId
    const text = drafts.current[target] ?? ''
    if (!text.trim()) return
    const composer = composerRef.current
    // Clear the composer right away: the pending message is rendered from the
    // store's local echo, so waiting for the gateway would only look laggy.
    const replyTo = replies[target]
    const sending = replyTo ? store.send(target, text, replyTo) : store.send(target, text)
    composer?.reset()
    if (drafts.current[target] === text) drafts.current[target] = ''
    setReplies(current => { const { [target]: _sent, ...rest } = current; return rest })
    void sending.catch(error => {
      toast.error(messengerError(error))
      if (!drafts.current[target]) {
        drafts.current[target] = text
        if (store.getSnapshot().selectedRoomId === target) composerRef.current?.setDraft(text)
      }
      if (replyTo) setReplies(current => ({ ...current, [target]: current[target] ?? replyTo }))
    })
  }

  const loadEarlier = async (target = roomId) => {
    if (historyBusy.current || !ready || !target || store.getSnapshot().selectedRoomId !== target) return
    historyBusy.current = true
    setLoadingHistory(true)
    try {
      await store.loadEarlier()
      setHistoryFailedRoom(null)
      if (historyErrorToast.current !== undefined) toast.dismiss(historyErrorToast.current)
    } catch {
      // Pause automatic pagination until an explicit retry; repeated failures
      // must not keep fetching or flood the user with notifications.
      setHistoryFailedRoom(target)
      historyErrorToast.current = toast.error('Could not load earlier messages. Please try again.', {
        duration: Infinity,
        action: { label: 'Retry', onClick: () => void loadEarlier(target) },
      })
    }
    finally { historyBusy.current = false; setLoadingHistory(false) }
  }
  const roomMenu = (item: MessengerRoom, label: string, inList = false) => <DropdownMenu>
    <DropdownMenuTrigger asChild><Button variant="ghost" size="icon" className={'mr-1 h-8 w-8 shrink-0 hover:text-foreground data-[state=open]:text-foreground ' + (inList ? 'bg-transparent hover:bg-transparent data-[state=open]:bg-transparent' : 'hover:bg-muted focus-visible:bg-muted data-[state=open]:bg-muted')} aria-label={label} disabled={!ready || busy}><MoreHorizontal className="h-4 w-4" /></Button></DropdownMenuTrigger>
    <DropdownMenuContent align="end">
      {item.membership === 'join' && <DropdownMenuItem onSelect={() => void act(async () => {
        if (item.unread > 0 || item.markedUnread) await store.markRead(item.id)
        else { await store.markUnread(item.id); if (roomId === item.id) selectRoom(null) }
      })}>Mark as {item.unread > 0 || item.markedUnread ? 'read' : 'unread'}</DropdownMenuItem>}
      <DropdownMenuItem onSelect={() => { const hiding = !excluded.includes(item.id); setExcluded(item.id, hiding); if (roomId === item.id) selectRoom(null) }}>{excluded.includes(item.id) ? 'Unhide chat' : 'Hide chat'}</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => { selectRoom(mobile ? null : item.id); requestAnimationFrame(() => document.querySelector<HTMLInputElement>('[aria-label="Search conversations and messages"]')?.focus()) }}>Search messages</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => void act(() => navigator.clipboard.writeText(item.id))}>Copy conversation ID</DropdownMenuItem>
      <DropdownMenuSeparator />
      <DropdownMenuItem disabled={!store.remove} className="text-destructive" onSelect={() => { void (async () => {
        if (!await confirm({ title: 'Remove conversation?', description: 'This will leave this Matrix conversation and remove it from your inbox. Other participants keep their messages. You may need a new invitation to rejoin.', confirmLabel: 'Remove', variant: 'destructive' })) return
        await act(async () => { await store.remove!(item.id); if (roomId === item.id) selectRoom(null) })
      })() }}>Remove conversation</DropdownMenuItem>
    </DropdownMenuContent>
  </DropdownMenu>

  return <section aria-label="Messenger" className="flex h-full min-h-0 w-full flex-col bg-background">
    {/* No page title chrome: the conversation list toolbar is the only header the page needs.
        Status stays in the tree so screen readers still get the connection state. */}
    <span role="status" className="sr-only">{snapshot.status === 'ready' ? 'Connected' : snapshot.status === 'disconnected' ? 'Matrix' : snapshot.status}</span>
    {!connected && snapshot.loaded === false ? <div className="flex min-h-0 flex-1 items-center justify-center"><Loader2 className="h-5 w-5 animate-spin text-muted-foreground" aria-label="Loading Matrix" /></div>
      : !connected ? <div className="flex min-h-0 flex-1 overflow-y-auto"><ConnectionForm /></div>
      : optionsOpen ? <MessengerOptions onBack={() => setPane('')} onOpenConversation={id => { selectRoom(id); setPane('') }} />
      : <>
      <div className="flex min-h-0 flex-1">
        <MessengerConversationList
          className={listHidden ? (roomId ? 'hidden ' : 'flex md:hidden ') : roomId ? 'hidden md:flex ' : 'flex '}
          onHide={() => updateListHidden(true)}
        >
          <MessengerHeaderBar
          onOptions={() => setPane('options')}
          search={search}
          onSearch={setSearch}
          />
          <MessengerFilterBar filter={chatFilter} onFilter={filter => { setChatFilter(filter); if ((filter === 'hidden') !== hiddenOpen) selectRoom(null) }} hiddenCount={excluded.length} unreadCount={unreadCount} service={service} onService={item => setService(item === 'All' ? '' : item)} />
          <div className="min-h-0 flex-1 overflow-y-auto">
            {search && <div aria-label="Message search results" className="border-b">
              {searchResults.map(item => <button key={item.roomId + item.message.id} onClick={() => selectRoom(item.roomId)} className="block w-full space-y-1 border-b p-3 text-left text-sm hover:bg-muted/60"><span className="block truncate font-medium">{item.roomName}</span><span className="line-clamp-2 break-words text-xs text-muted-foreground">{item.message.body.slice(0, 300)}</span></button>)}
              {searchResults.length === 0 && <p className="p-3 text-sm text-muted-foreground">No matching loaded messages.</p>}
              <p className="px-3 py-1.5 text-2xs text-muted-foreground">Loaded, decrypted history only. Up to 50 rooms and 50 results.</p>
            </div>}
            {[...teams.entries()].map(([name, entry]) => {
              const unread = entry.channels.reduce((sum, item) => sum + (item.unread || 0) + (item.markedUnread ? 1 : 0), 0)
              const collapsed = chatFilter !== 'unread' && collapsedTeams.has(name)
              return <div key={'team:' + name} data-team-section={name} className="border-b border-border/50">
                <button type="button" onClick={() => toggleTeam(name)} disabled={chatFilter === 'unread'} aria-expanded={!collapsed} aria-label={'Team ' + name} className="flex w-full min-w-0 items-center gap-2.5 px-3 py-1.5 text-left hover:bg-muted/50">
                  <MessengerPeerAvatar
                    name={name}
                    size="md"
                    rounded="lg"
                    showPresence={false}
                    {...(entry.hub?.avatarUrl ? { mxcUrl: entry.hub.avatarUrl } : {})}
                  />
                  <span className="min-w-0 flex-1"><span className="flex items-center justify-between gap-2"><span className="truncate text-sm font-semibold">{name}</span><span className="flex items-center gap-2">{unread > 0 && <span aria-label={`${unread} unread messages`} className="grid size-5 shrink-0 place-items-center rounded-full bg-primary text-center text-[10px] font-semibold text-primary-foreground tabular-nums"><CenteredBadgeText text={unread > 99 ? '99+' : unread} /></span>}<ChevronDown className={'h-4 w-4 text-muted-foreground transition-transform ' + (collapsed ? '-rotate-90' : '')} /></span></span><span className="block truncate text-2xs text-muted-foreground">{entry.hub?.service ?? entry.channels[0]?.service ?? 'Team'} · {entry.channels.length} {entry.channels.length === 1 ? 'channel' : 'channels'}</span></span>
                </button>
                {!collapsed && entry.channels.map(channel => roomRow(channel, true))}
              </div>
            })}
            {chatRooms.map(item => roomRow(item))}
            {rooms.length === 0 && <div className="space-y-2 p-5 text-sm text-muted-foreground"><p>{hiddenOpen ? 'No hidden chats.' : snapshot.rooms.length ? 'No matching conversations.' : 'Your conversations will appear here as Matrix syncs.'}</p>{!snapshot.rooms.length && <Button variant="outline" size="sm" onClick={() => setPane('options')}>Connect a bridge</Button>}</div>}
          </div>
        </MessengerConversationList>
        <main onPointerDown={() => { if (roomId && room && !statusRoom && document.hasFocus()) void store.markRead(roomId).catch(() => {}) }} onKeyDown={() => { if (roomId && room && !statusRoom && document.hasFocus()) void store.markRead(roomId).catch(() => {}) }} className={(roomId ? 'flex ' : 'hidden md:flex ') + 'relative min-h-0 min-w-0 flex-1 flex-col'}>
          {!room ? <div className="m-auto max-w-sm space-y-2 p-6 text-center text-muted-foreground"><MessageCircle className="mx-auto size-6 text-primary" /><h2 className="section-title text-foreground">Your personal inbox</h2><p className="text-sm">{roomId ? 'Waiting for this conversation to sync. Use Back to choose another.' : 'Choose a conversation to read and reply as yourself.'}</p>{roomId && <Button variant="outline" size="sm" onClick={() => selectRoom(null)}>Back to conversations</Button>}</div> : <>
            <ConversationHeader
              back={{ label: 'Back to conversations', onClick: () => selectRoom(null), className: 'md:hidden' }}
              title={room.kind === 'channel' ? '#' + room.name : room.name}
              avatar={<MessengerPeerAvatar name={room.peer?.name || room.name} mxcUrl={room.peer?.avatarUrl ?? room.avatarUrl} presence={room.peer?.presence} />}
              subtitle={<>
                {hasServiceLogo(room.service) && <ServiceLogo service={room.service} className="size-3 shrink-0" />}
                <span className="truncate">{room.kind === 'channel' ? [room.team, room.service].filter(Boolean).join(' · ') : [presenceLabel(room.peer?.presence, room.peer?.lastActiveAgo), room.service, room.network].filter(Boolean).join(' · ')}</span>
              </>}
            >
              {roomMenu(room, 'Conversation options')}
              {room.encrypted && <TooltipHint content="Encrypted Matrix room"><span><LockKeyhole className="h-4 w-4 text-muted-foreground" aria-label="Encrypted room" /></span></TooltipHint>}
            </ConversationHeader>
            {room.kind === 'channel' && room.topic && <p data-channel-topic className="truncate border-b bg-muted/30 px-3 py-1 text-xs text-muted-foreground">{room.topic}</p>}
            {search && <div role="status" className="flex shrink-0 items-center gap-2 border-b bg-muted/40 px-3 py-1 text-xs text-muted-foreground"><span className="truncate">Showing {messages.length} matching {messages.length === 1 ? 'message' : 'messages'}</span><button type="button" className="ml-auto shrink-0 underline" onClick={() => setSearch('')}>Clear search</button></div>}
            {room.membership === 'invite' ? <div className="m-auto space-y-4 p-6 text-center"><p>You have been invited to this conversation.</p><div className="flex justify-center gap-2"><Button disabled={!ready || busy} onClick={() => void act(() => store.join(room.id))}>Accept invitation</Button><Button variant="outline" disabled={!ready || busy} onClick={() => void act(() => store.leave(room.id))}>Decline</Button></div></div> : statusRoom ? <MessengerStatusView key={room.id} messages={messages} hasEarlier={!!snapshot.hasEarlier && ready} loadingEarlier={loadingHistory} onLoadEarlier={() => void loadEarlier()} /> : <>
              <div className="relative flex min-h-0 flex-1 flex-col">
              <Conversation
                key={room.id}
                variant="messenger"
                animateAppends={!search}
                mobile={mobile}
                messageContents={imageGroups.map(group => group.messages.flatMap(message => [message.body, ...(threads?.replies.get(message.id) ?? []).map(reply => reply.body)]).join(' '))}
                messageEstimateInputs={imageGroups.map(group => ({ content: group.messages.flatMap(message => [message.body, ...(threads?.replies.get(message.id) ?? []).map(reply => reply.body)]).join(' '), role: group.messages[0]!.own ? 'user' : 'assistant' }))}
                hasMore={ready && historyFailedRoom !== room.id && !!snapshot.hasEarlier}
                onLoadMore={() => void loadEarlier()}
              >
                {imageGroups.map(({ messages: group, startIndex: index }) => {
                  const message = group[0]!
                  const album = group.length > 1
                  const groupStart = groupPositions[index]?.start ?? true
                  const preview = group.slice(0, ALBUM_PREVIEW_SIZE)
                  const remaining = group.length - preview.length
                  const hasReplies = group.some(item => threads?.replies.has(item.id))
                  return <div key={message.id} className={groupPositions[index + group.length - 1]?.end === false ? 'pb-1.5' : 'pb-3'}>
                    {needsDayDivider(timeline[index - 1]?.timestamp, message.timestamp) && <p data-day-divider className="mx-auto my-2 w-fit rounded-full bg-muted px-2.5 py-0.5 text-[11px] font-medium text-muted-foreground">{dayDividerLabel(message.timestamp)}</p>}
                    <div className={hasReplies ? 'rounded-lg border bg-card p-2' : undefined}>
                      <div className={album ? 'flex gap-1.5 ' + (message.own && room.kind !== 'channel' ? 'justify-end' : 'justify-start') : ''}>
                        {album && !message.own && room.kind !== 'channel' && <div className="w-9 shrink-0 pt-0.5">{groupStart && <MessengerPeerAvatar {...messageAvatarProps(room, message)} />}</div>}
                        <div data-image-group={album ? 'true' : undefined} className={album ? 'w-[min(92%,420px)] min-w-0' : ''}>
                          {album && groupStart && <div className="mb-0.5 flex min-w-0 items-baseline justify-end gap-1.5 text-[11px] leading-4 text-muted-foreground">
                            {(!message.own || room.kind === 'channel') && <p className="mr-auto min-w-0 truncate font-semibold text-primary">{message.sender}</p>}
                            <ConversationMessageTime timestamp={message.timestamp} />
                          </div>}
                          <div className={album ? 'relative grid grid-cols-2 gap-1' : ''}>
                            {preview.map((item, offset) => <MessengerBubble
                              key={item.id} messageId={item.id} message={item} roomId={room.id} disabled={!ready || busy}
                              albumTile={album} takeArrival={takeArrival}
                              moreAttachments={offset === preview.length - 1 ? remaining : 0}
                              {...(album ? { onOpenAttachment: () => setAlbumView({ roomId: room.id, attachments: group.flatMap(media => media.attachment ? [media.attachment] : []), index: offset }) } : {})}
                              variant={room.kind === 'channel' ? 'channel' : 'chat'}
                              groupStart={groupPositions[index + offset]?.start ?? true}
                              groupEnd={groupPositions[index + offset]?.end ?? true}
                              onReply={replyToMessage}
                              avatar={messageAvatarProps(room, item)}
                            />)}
                            {remaining > 0 && group.slice(ALBUM_PREVIEW_SIZE).map(item => (
                              <span key={item.id} data-message-id={item.id} aria-hidden="true" className="pointer-events-none absolute bottom-0 right-0 size-px" />
                            ))}
                          </div>
                        </div>
                      </div>
                      {group.map(item => {
                        const replies = threads?.replies.get(item.id)
                        if (!replies?.length) return null
                        const replyPositions = messageGroupPositions(replies)
                        return <section key={item.id} aria-label="Thread replies" className="mt-2 space-y-2 border-t pt-2 pl-3 sm:pl-8">
                          {replies.map((reply, replyIndex) => <MessengerBubble key={reply.id} messageId={reply.id}
                            message={reply.replyTo?.id === item.id ? { ...reply, replyTo: undefined } : reply}
                            roomId={room.id} disabled={!ready || busy} variant="channel" takeArrival={takeArrival}
                            groupStart={replyPositions[replyIndex]?.start} groupEnd={replyPositions[replyIndex]?.end}
                            onReply={replyToMessage} avatar={messageAvatarProps(room, reply)} />)}
                        </section>
                      })}
                    </div>
                  </div>
                })}
              </Conversation>
              {albumView && albumView.roomId === room.id && <AlbumViewer attachments={albumView.attachments} index={albumView.index}
                onIndexChange={index => setAlbumView({ ...albumView, index })} onClose={() => setAlbumView(null)} />}
              {loadingHistory && <p role="status" className="pointer-events-none absolute inset-x-0 top-2 z-10 mx-auto w-fit rounded-full border bg-background/95 px-3 py-1 text-xs text-muted-foreground shadow-sm">Loading earlier messages…</p>}
              </div>
              {snapshot.historyLimited && <p role="status" className="px-3 py-1 text-xs text-muted-foreground">10,000 events loaded. Open WhatsApp for older history.</p>}
              <ConversationComposer>
                {!!snapshot.typing?.length && <MessengerTypingIndicator
                  className="pointer-events-none absolute inset-x-0 bottom-full mb-1 text-muted-foreground"
                  label={`${snapshot.typing.join(', ')} ${snapshot.typing.length === 1 ? 'is' : 'are'} typing`}
                />}
                {replies[room.id] && <div data-reply-preview className="mb-1.5 flex items-center gap-2 rounded-lg border-l-2 border-primary bg-muted px-3 py-1.5">
                  <Reply className="h-4 w-4 shrink-0 text-muted-foreground" />
                  <div className="min-w-0 flex-1">
                    <p className="truncate text-xs font-semibold text-primary">Replying to {replies[room.id]!.sender}</p>
                    <p className="truncate text-xs text-muted-foreground">{replies[room.id]!.body || 'Attachment'}</p>
                  </div>
                  <Button type="button" variant="ghost" size="icon" className="h-6 w-6 shrink-0" aria-label="Cancel reply" onClick={() => setReplies(current => { const { [room.id]: _cancelled, ...rest } = current; return rest })}><X className="h-3.5 w-3.5" /></Button>
                </div>}
                {!!staged[room.id]?.length && <div data-staged-files className="mb-1.5 rounded-lg border bg-muted/40 p-2">
                  <div className="flex flex-wrap gap-2">
                    {staged[room.id]!.map((file, index) => <StagedFile key={index} file={file} onRemove={() => unstageFile(room.id, file)} />)}
                  </div>
                  <div className="mt-2 flex items-center justify-between gap-2">
                    <label className="flex cursor-pointer items-center gap-2 text-xs text-muted-foreground">
                      <input type="checkbox" checked={viewOnce} onChange={event => setViewOnce(event.target.checked)} />
                      View once
                    </label>
                    <Button type="button" size="sm" disabled={!ready} onClick={() => sendStaged(room.id)}>Send{staged[room.id]!.length > 1 ? ` ${staged[room.id]!.length} files` : ''}</Button>
                  </div>
                  <p className="mt-1 text-xs text-muted-foreground">Text typed below is sent as the caption.</p>
                </div>}
                <MessengerComposer
                  key={room.id}
                  ref={composerRef}
                  variant="messenger"
                  messengerService={room.service}
                  mentionMembers={snapshot.mentionMembers}
                  initialDraft={drafts.current[room.id] ?? ''}
                  initialSegments={draftSegments.current[room.id]}
                  onDraftChange={(value, segments) => {
                    drafts.current[room.id] = value
                    draftSegments.current[room.id] = segments
                  }}
                  maxPastedImageBytes={MAX_ATTACHMENT_BYTES}
                  onSubmit={send}
                  clearOnSubmit={false}
                  disabled={!ready || busy}
                  submitLoading={busy}
                  placeholder="Write a message…"
                  onVoiceInput={dictate}
                  onVoiceStop={() => void stopRecordingAndTranscribe()}
                  voiceRecording={voiceRecording}
                  voiceTranscribing={voiceTranscribing}
                  voiceLevels={voiceLevels}
                  onFilesSelected={files => {
                    if (!ready || busy) return
                    if (files.some(file => file.size > MAX_ATTACHMENT_BYTES)) {
                      toast.error('Attachment exceeds 20 MB.')
                      return
                    }
                    stageFiles(room.id, files)
                  }}
                />
              </ConversationComposer>
            </>}
          </>}
        </main>
      </div>
    </>}
  </section>
}
