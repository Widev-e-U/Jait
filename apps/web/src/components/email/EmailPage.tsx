import { guideTarget } from '@/components/app-shell/guide-targets'
import { LoadingState } from '@/components/ui/loading-state'
import { jaitDestinationHref } from '@jait/shared'
import { useJaitDestination } from '@/hooks/useJaitDestination'
import { useUrlSearchState } from '@/hooks/useUrlSearchState'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  ArrowLeft, Inbox, Loader2, Mail, Paperclip, Pencil, RefreshCw, Reply, Search,
  Send, Star, Trash2, X, Settings2,
} from 'lucide-react'
import { toast } from 'sonner'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Textarea } from '@/components/ui/textarea'
import { Label } from '@/components/ui/label'
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import {
  emailApi, type EmailAccount, type EmailFolder, type EmailMessageFull,
  type EmailMessageSummary,
} from '@/lib/email-api'
import { cn } from '@/lib/utils'
import { MessageLink } from '@/components/ui/message-link'
import { ResizableSidePanel } from '@/components/ui/resizable-side-panel'
import { SidePanelRow } from '@/components/ui/side-panel'
import { DraftEditor } from './DraftEditor'
import { EmailContent } from './email-content'

interface EmailPageProps {
  isMobile?: boolean
}

const EMAIL_SETTINGS_HREF = jaitDestinationHref('email.settings', {}) ?? '/settings?tab=email'

function senderName(from: string): string {
  const m = from.match(/^\s*"?([^"<]+?)"?\s*<.*>$/)
  return (m ? m[1] : from).trim() || from
}

function formatDate(raw: string): string {
  const d = new Date(raw)
  if (Number.isNaN(d.getTime())) return raw
  const now = new Date()
  const sameDay = d.toDateString() === now.toDateString()
  return sameDay
    ? d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
    : d.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })
}

export function EmailPage({ isMobile = false }: EmailPageProps) {
  const messageDestination = useJaitDestination('email.message')
  const linkedAccountId = messageDestination?.accountId
  const linkedMessageId = messageDestination?.messageId
  const [, setLinkedMessageId] = useUrlSearchState('email', 'messageId')
  const [accounts, setAccounts] = useState<EmailAccount[] | null>(null)
  const [accountsLoading, setAccountsLoading] = useState(true)
  const [accountsError, setAccountsError] = useState<string | null>(null)
  const [activeAccountId, setActiveAccountId] = useUrlSearchState('email', 'accountId')
  const [folders, setFolders] = useState<EmailFolder[]>([])
  const [activeFolder, setActiveFolder] = useUrlSearchState('email', 'folder', 'inbox')
  const [messages, setMessages] = useState<EmailMessageSummary[]>([])
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [openMessage, setOpenMessage] = useState<EmailMessageFull | null>(null)
  const [appliedQuery, setAppliedQuery] = useUrlSearchState('email')
  const [query, setQuery] = useState(appliedQuery)
  useEffect(() => setQuery(appliedQuery), [appliedQuery])
  const listRequest = useRef(0)
  const listScope = useRef('')
  const [loadingList, setLoadingList] = useState(false)
  const [listError, setListError] = useState<string | null>(null)
  const [loadingMsg, setLoadingMsg] = useState(false)
  const [messageFailure, setMessageFailure] = useState<{ id: string; accountId: string; message: string } | null>(null)

  const [compose, setCompose] = useState<null | { to: string; subject: string; body: string; accountId?: string; includeSignature?: boolean; replyToMessageId?: string }>(null)
  const [sending, setSending] = useState(false)
  const messageRequest = useRef(0)
  const activeAccountRef = useRef<string | null>(null)

  const activeAccount = useMemo(
    () => accounts?.find((a) => a.id === activeAccountId) ?? accounts?.[0] ?? null,
    [accounts, activeAccountId],
  )

  activeAccountRef.current = activeAccount?.id ?? null
  const composeAccount = accounts?.find(account => account.id === (compose?.accountId ?? activeAccount?.id))
  const draftGuard = useRef<'busy' | 'dirty' | null>(null)
  const canLeave = () => !draftGuard.current || (draftGuard.current === 'dirty' && window.confirm('Discard unsaved draft changes?'))
  const closeMessage = () => {
    if (linkedMessageId) setLinkedMessageId('')
    messageRequest.current++
    setSelectedId(null)
    setOpenMessage(null)
    setLoadingMsg(false)
    setMessageFailure(null)
  }
  const changeFolder = (id: string) => {
    if (!canLeave()) return
    closeMessage()
    setActiveFolder(id)
  }
  const changeAccount = (id: string) => {
    if (!canLeave()) return
    closeMessage()
    activeAccountRef.current = id
    listRequest.current++
    setActiveAccountId(id)
    setActiveFolder('inbox')
    setMessages([])
    setFolders([])
  }

  const loadAccounts = useCallback(async () => {
    setAccountsLoading(true)
    try {
      const accs = await emailApi.accounts()
      setAccountsError(null)
      setAccounts(accs)
      setActiveAccountId(prev => prev || accs[0]?.id || '')
    } catch (err) {
      setAccountsError(err instanceof Error ? err.message : 'Couldn’t load email accounts.')
    } finally {
      setAccountsLoading(false)
    }
  }, [])

  useEffect(() => { void loadAccounts() }, [loadAccounts])

  const loadMessages = useCallback(async (accountId: string, folder: string, q: string) => {
    const request = ++listRequest.current
    setLoadingList(true)
    const scope = JSON.stringify([accountId, folder, q])
    if (listScope.current !== scope) {
      setListError(null)
      setMessages([])
      listScope.current = scope
    }
    let fresh = false
    if (folder === 'inbox' && !q) {
      void emailApi.cachedInbox(accountId).then(cached => {
        if (!fresh && request === listRequest.current && cached) setMessages(cached)
      }).catch(() => {})
    }
    try {
      const res = await emailApi.listMessages({ accountId, folder, q: q || undefined, limit: 30 })
      fresh = true
      if (request === listRequest.current) {
        setListError(null)
        setMessages(res.messages)
      }
    } catch (err) {
      if (request !== listRequest.current) return
      setListError(err instanceof Error ? err.message : 'Couldn’t load messages.')
    } finally {
      if (request === listRequest.current) setLoadingList(false)
    }
  }, [])

  // Load folders + messages whenever the active account or folder changes.
  useEffect(() => {
    if (!activeAccount) return
    let cancelled = false
    void emailApi.folders(activeAccount.id).then(result => { if (!cancelled) setFolders(result) }).catch(() => { if (!cancelled) setFolders([]) })
    return () => { cancelled = true }
  }, [activeAccount])

  useEffect(() => {
    if (!activeAccount) return
    void loadMessages(activeAccount.id, activeFolder, appliedQuery)
    return () => { listRequest.current++ }
  }, [activeAccount, activeFolder, appliedQuery, loadMessages])

  const submitSearch = () => {
    if (query !== appliedQuery) setAppliedQuery(query)
    else if (activeAccount) void loadMessages(activeAccount.id, activeFolder, appliedQuery)
  }

  const openMsg = useCallback(async (id: string, accountId?: string) => {
    const acct = accountId ?? activeAccount?.id
    if (!acct) return
    const request = ++messageRequest.current
    setSelectedId(id)
    setOpenMessage(null)
    setLoadingMsg(true)
    setMessageFailure((failure) => failure?.id === id && failure.accountId === acct ? failure : null)
    try {
      const msg = await emailApi.getMessage(id, acct)
      if (request !== messageRequest.current || activeAccountRef.current !== acct) return
      setMessageFailure(null)
      setOpenMessage(msg)
      setMessages((prev) => prev.map((m) => (m.id === id ? { ...m, unread: false } : m)))
    } catch (err) {
      if (request === messageRequest.current) {
        setMessageFailure({ id, accountId: acct, message: err instanceof Error ? err.message : 'Couldn’t open message.' })
      }
    } finally {
      if (request === messageRequest.current) setLoadingMsg(false)
    }
  }, [activeAccount])

  useEffect(() => {
    if (!linkedAccountId || !linkedMessageId || !accounts) return
    if (!accounts.some(account => account.id === linkedAccountId)) {
      toast.error('The mailbox for this message is unavailable.')
      return
    }
    void openMsg(linkedMessageId, linkedAccountId)
  }, [accounts, linkedAccountId, linkedMessageId, openMsg])

  const toggleStar = useCallback(async (msg: EmailMessageSummary | EmailMessageFull) => {
    if (!activeAccount) return
    const starred = msg.labels.some((l) => l.toLowerCase() === 'starred')
    try {
      await emailApi.tag(msg.id, { accountId: activeAccount.id, add: starred ? [] : ['STARRED'], remove: starred ? ['STARRED'] : [] })
      const flip = (m: EmailMessageSummary) => m.id === msg.id
        ? { ...m, labels: starred ? m.labels.filter((l) => l.toLowerCase() !== 'starred') : [...m.labels, 'STARRED'] }
        : m
      setMessages((prev) => prev.map(flip))
      if (openMessage?.id === msg.id) setOpenMessage({ ...openMessage, labels: flip(openMessage).labels })
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to update star')
    }
  }, [activeAccount, openMessage])

  const remove = useCallback(async (id: string) => {
    if (!activeAccount) return
    try {
      await emailApi.remove(id, activeAccount.id)
      setMessages((prev) => prev.filter((m) => m.id !== id))
      if (selectedId === id) { setSelectedId(null); setOpenMessage(null) }
      toast.success('Moved to trash')
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to delete')
    }
  }, [activeAccount, selectedId])

  const send = useCallback(async () => {
    if (!composeAccount || !compose) return
    setSending(true)
    try {
      await emailApi.send({
        accountId: composeAccount.id,
        includeSignature: compose.includeSignature ?? true,
        to: compose.to,
        subject: compose.subject,
        body: compose.body,
        replyToMessageId: compose.replyToMessageId,
      })
      toast.success('Email sent')
      setCompose(null)
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Failed to send')
    } finally {
      setSending(false)
    }
  }, [composeAccount, compose])

  // Agent-driven control of this page (email_view tool + refresh after mutations).
  useEffect(() => {
    const onControl = (ev: Event) => {
      const data = (ev as CustomEvent).detail as {
        action: 'navigate' | 'open' | 'compose' | 'refresh'
        accountId?: string; folder?: string; messageId?: string
        to?: string; subject?: string; body?: string; replyToMessageId?: string
      }
      if (!data || draftGuard.current) return
      const acct = data.accountId ?? activeAccount?.id
      if (data.action === 'refresh') {
        if (!acct || acct !== activeAccount?.id) return
        void loadMessages(acct, activeFolder, appliedQuery)
        if (selectedId) void openMsg(selectedId, acct)
        return
      }
      if (data.accountId && data.accountId !== activeAccountId) setActiveAccountId(data.accountId)
      switch (data.action) {
        case 'navigate':
          if (data.folder) { setActiveFolder(data.folder); setSelectedId(null); setOpenMessage(null) }
          break
        case 'open':
          if (data.messageId) void openMsg(data.messageId, acct)
          break
        case 'compose':
          setCompose({ accountId: acct, to: data.to ?? '', subject: data.subject ?? '', body: data.body ?? '', replyToMessageId: data.replyToMessageId })
          break
      }
    }
    window.addEventListener('jait:email-control', onControl)
    return () => window.removeEventListener('jait:email-control', onControl)
  }, [activeAccount, activeAccountId, activeFolder, appliedQuery, selectedId, openMsg, loadMessages])

  const startReply = useCallback((msg: EmailMessageFull) => {
    setCompose({
      accountId: activeAccount?.id,
      to: msg.from,
      subject: msg.subject.startsWith('Re:') ? msg.subject : `Re: ${msg.subject}`,
      body: '',
      replyToMessageId: msg.id,
    })
  }, [activeAccount])


  // ── Empty / connect state ─────────────────────────────────────────
  if (accounts === null) {
    return <LoadingState
      label="Loading email accounts…"
      variant="page"
      className="min-h-full"
      error={accountsError}
      retrying={accountsLoading && Boolean(accountsError)}
      onRetry={() => { void loadAccounts() }}
    />
  }

  if (accounts.length === 0) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-6 p-8 text-center">
        <div className="rounded-full bg-muted p-5"><Mail className="h-10 w-10 text-muted-foreground" /></div>
        <div>
          <h2 className="workspace-title">Connect your email</h2>
          <p className="mt-1 max-w-md text-sm text-muted-foreground">
            Connect your mailboxes to read, send and organize email here and in chat.
          </p>
        </div>
        <Button size="lg" asChild><MessageLink {...guideTarget('email', 'setup')} className="no-underline" href={EMAIL_SETTINGS_HREF}>Open email settings</MessageLink></Button>
      </div>
    )
  }

  const mailboxFolders = [{ id: 'inbox', name: 'Inbox' }, ...folders.filter((folder) => folder.name.toLowerCase() !== 'inbox')]
  const showDetailPane = !isMobile || selectedId !== null
  const editingDraft = activeAccount?.provider === 'outlook' && openMessage?.isDraft
  const isStarred = openMessage?.labels.some((label) => label.toLowerCase() === 'starred') ?? false

  return (
    <div className="flex h-full min-h-0 min-w-0 w-full">
      {/* Sidebar: account + folders */}
      {(!isMobile && (
        <ResizableSidePanel
          label="Folders"
          storageKey="jait.email.folders-width"
          defaultWidth={208}
          minWidth={176}
          maxWidth={360}
          className="flex flex-col"
        >
          <div className="px-2 py-2">
            <Button {...guideTarget('email', 'compose')} className="w-full justify-start gap-2" onClick={() => setCompose({ accountId: activeAccount?.id, to: '', subject: '', body: '' })}>
              <Pencil className="size-icon-md" /> Compose
            </Button>
          </div>
          <div className="px-2 pb-2">
            <Select value={activeAccount?.id} onValueChange={changeAccount}>
              <SelectTrigger {...guideTarget('email', 'account')} aria-label="Email account" className="h-8 text-xs"><SelectValue /></SelectTrigger>
              <SelectContent>
                {accounts.map((a) => (
                  <SelectItem key={a.id} value={a.id} className="text-xs">{a.email}</SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <nav {...guideTarget('email', 'folders')} aria-label="Email folders" className="min-h-0 flex-1 space-y-0.5 overflow-y-auto px-1.5 py-1.5">
            {mailboxFolders.map((f) => {
              const selected = activeFolder === f.id
              return (
                <SidePanelRow
                  key={f.id}
                  label={f.name}
                  icon={f.id === 'inbox' ? <Inbox className={`size-icon-sm ${selected ? 'text-primary' : 'text-muted-foreground'}`} /> : <Mail className={`size-icon-sm ${selected ? 'text-primary' : 'text-muted-foreground'}`} />}
                  selected={selected}
                  onSelect={() => changeFolder(f.id)}
                />
              )
            })}
          </nav>
          <div className="border-t p-2"><Button variant="ghost" size="sm" className="w-full justify-start gap-2" asChild><MessageLink {...guideTarget('email', 'settings')} className="no-underline" href={EMAIL_SETTINGS_HREF}><Settings2 className="size-icon-md" />Email settings</MessageLink></Button></div>
        </ResizableSidePanel>
      ))}

      {/* Message list */}
      <section data-desktop-side-panel aria-label="Messages" className={cn('min-h-0 min-w-0 flex-col border-r border-border/60 bg-background', isMobile ? 'flex-1' : 'w-80 shrink-0', isMobile && showDetailPane ? 'hidden' : 'flex')}>
        {isMobile && <div className="grid grid-cols-[repeat(auto-fit,minmax(min(9rem,100%),1fr))] items-center gap-[8px] border-b p-[8px]">
          <Select value={activeAccount?.id} onValueChange={changeAccount}>
            <SelectTrigger {...guideTarget('email', 'account')} aria-label="Email account" className="h-[max(44px,1.5rem)] min-w-0 px-[8px] py-0 [&>span]:truncate"><SelectValue /></SelectTrigger>
            <SelectContent collisionPadding={8} className="max-h-[min(24rem,var(--radix-select-content-available-height))] max-w-[var(--radix-select-content-available-width)]">
              {accounts.map(account => <SelectItem key={account.id} value={account.id} className="[overflow-wrap:anywhere]">{account.email}</SelectItem>)}
            </SelectContent>
          </Select>
          <div className="flex min-w-0 items-center gap-[8px]">
            <Select value={activeFolder} onValueChange={changeFolder}>
              <SelectTrigger {...guideTarget('email', 'folders')} aria-label="Email folder" className="h-[max(44px,1.5rem)] min-w-0 px-[8px] py-0 [&>span]:truncate"><SelectValue placeholder="Folder" /></SelectTrigger>
              <SelectContent collisionPadding={8} className="max-h-[min(24rem,var(--radix-select-content-available-height))] max-w-[var(--radix-select-content-available-width)]">
                {mailboxFolders.map(folder => <SelectItem key={folder.id} value={folder.id} className="[overflow-wrap:anywhere]">{folder.name}</SelectItem>)}
              </SelectContent>
            </Select>
            <Button size="icon" variant="ghost" className="size-[44px] shrink-0" asChild><MessageLink {...guideTarget('email', 'settings')} aria-label="Email settings" href={EMAIL_SETTINGS_HREF}><Settings2 aria-hidden="true" /></MessageLink></Button>
          </div>
        </div>}
        <form role="search" aria-label="Mail" onSubmit={(event) => { event.preventDefault(); if (!loadingList) submitSearch() }}
          className={cn('ui-panel-toolbar', isMobile && 'gap-[4px] px-[8px] [&>button]:size-[44px] [&>button]:min-w-[44px] [&>input]:h-[max(44px,1.5rem)] [&>input]:px-[8px] [&>input]:py-0')}>
          <Input {...guideTarget('email', 'search')} type="search" aria-label="Search mail" value={query} onChange={(event) => setQuery(event.target.value)} placeholder="Search mail" className="h-8 min-w-0 flex-1 text-compact-label [@media(pointer:coarse)]:h-11 [@media(pointer:coarse)]:text-base" />
          <Button type="submit" variant="ghost" size="panel-icon" disabled={loadingList} aria-label={query !== appliedQuery ? 'Search mail' : 'Refresh messages'}>
            {query !== appliedQuery ? <Search /> : <RefreshCw className={cn(loadingList && 'animate-spin')} />}
          </Button>
          {isMobile && (
            <Button type="button" variant="ghost" size="panel-icon" {...guideTarget('email', 'compose')} aria-label="Compose" onClick={() => setCompose({ accountId: activeAccount?.id, to: '', subject: '', body: '' })}>
              <Pencil />
            </Button>
          )}
        </form>
        <div className="min-h-0 flex-1 space-y-0.5 overflow-y-auto px-1.5 py-1.5">
          {(listError || (loadingList && messages.length === 0)) && (
            <LoadingState
              label="Loading messages…"
              error={listError}
              retrying={loadingList && Boolean(listError)}
              onRetry={activeAccount ? () => { void loadMessages(activeAccount.id, activeFolder, appliedQuery) } : undefined}
            />
          )}
          {messages.length === 0 && !loadingList && !listError && (
            <div className="px-1.5 py-4 text-center text-xs text-muted-foreground">No messages</div>
          )}
          {messages.map((m) => (
            <button
              key={m.id}
              type="button"
              aria-current={selectedId === m.id || undefined}
              onClick={() => { if (!canLeave()) return; if (linkedMessageId) setLinkedMessageId(''); void openMsg(m.id) }}
              className={cn(
                'flex w-full items-center gap-2 rounded-md px-1.5 py-1.5 text-left transition-colors hover:bg-muted/40',
                selectedId === m.id && 'bg-primary/15',
              )}
            >
              <span
                aria-hidden
                className={cn('grid size-8 shrink-0 place-items-center rounded-full', m.unread ? 'bg-primary/10 text-primary' : 'bg-muted text-muted-foreground')}
              >
                <Mail className="size-icon-sm" />
              </span>
              <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                <div className="flex items-center justify-between gap-2">
                  <span className={cn('min-w-0 flex-1 truncate text-compact-label', m.unread && 'font-bold')}>{senderName(m.from)}</span>
                  <span className="shrink-0 text-2xs tabular-nums text-muted-foreground">{formatDate(m.date)}</span>
                </div>
                <div className="flex items-center gap-1">
                  {m.labels.some((l) => l.toLowerCase() === 'starred') && <Star className="size-icon-xs shrink-0 fill-yellow-400 text-yellow-400" />}
                  <span className={cn('truncate text-2xs', m.unread ? 'font-medium text-foreground' : 'text-muted-foreground')}>{m.subject || '(no subject)'}</span>
                  {m.hasAttachments && <Paperclip className="ml-auto size-icon-xs shrink-0 text-muted-foreground" />}
                </div>
                <span className="truncate text-2xs text-muted-foreground">{m.snippet}</span>
              </div>
            </button>
          ))}
        </div>
      </section>

      {/* Reading pane */}
      {showDetailPane && (
        <section aria-label="Reading pane" className="flex min-h-0 min-w-0 flex-1 flex-col">
          {(isMobile || openMessage) && (
            <header className="ui-panel-toolbar">
              {isMobile && (
                <Button variant="ghost" size="panel-icon" aria-label="Back to messages" onClick={() => { if (canLeave()) closeMessage() }}>
                  <ArrowLeft />
                </Button>
              )}
              {editingDraft && <div className="flex min-w-0 items-center gap-2">
                <strong className="text-sm">Draft</strong>
                <span className="truncate text-sm text-muted-foreground">{activeAccount.email}</span>
              </div>}
              {openMessage && !editingDraft && <>
                <Button variant="ghost" size="panel" onClick={() => startReply(openMessage)}>
                  <Reply /> Reply
                </Button>
                <Button variant="ghost" size="panel-icon" aria-label="Star message" aria-pressed={isStarred} onClick={() => toggleStar(openMessage)}>
                  <Star className={cn(isStarred && 'fill-yellow-400 text-yellow-400')} />
                </Button>
                <Button variant="ghost" size="panel-icon" aria-label="Delete message" className="ml-auto text-destructive" onClick={() => remove(openMessage.id)}>
                  <Trash2 />
                </Button>
              </>}
            </header>
          )}
          {loadingMsg || messageFailure ? (
            <LoadingState
              label="Loading message…"
              className="flex-1"
              error={messageFailure?.message}
              retrying={loadingMsg && Boolean(messageFailure)}
              onRetry={messageFailure ? () => { void openMsg(messageFailure.id, messageFailure.accountId) } : undefined}
            />
          ) : editingDraft && openMessage && activeAccount ? (
            <DraftEditor key={JSON.stringify([activeAccount.id, openMessage.id])} account={activeAccount} id={openMessage.id}
              guard={draftGuard}
              onSaved={review => setMessages(rows => rows.map(row => row.id === review.id
                ? { ...row, subject: review.subject ?? '', hasAttachments: Boolean(review.attachments?.length) }
                : row))}
              onSent={() => {
                closeMessage()
                setMessages(rows => rows.filter(row => row.id !== openMessage.id))
              }} />
          ) : openMessage ? (
            <div className="min-h-0 min-w-0 flex-1 overflow-y-auto break-words [overflow-wrap:anywhere] p-4">
              <h1 className="workspace-title [overflow-wrap:anywhere]">{openMessage.subject || '(no subject)'}</h1>
              <div className="mt-2 text-sm">
                <div className="font-medium">{senderName(openMessage.from)}</div>
                <div className="text-xs text-muted-foreground">{openMessage.from}</div>
                <div className="text-xs text-muted-foreground">To: {openMessage.to}</div>
                {openMessage.cc && <div className="text-xs text-muted-foreground">Cc: {openMessage.cc}</div>}
                <div className="mt-0.5 text-xs text-muted-foreground">{new Date(openMessage.date).toLocaleString()}</div>
              </div>
              {openMessage.labels.filter((l) => l.toLowerCase() !== 'unread').length > 0 && (
                <div className="mt-2 flex flex-wrap gap-1">
                  {openMessage.labels.filter((l) => !['unread', 'inbox'].includes(l.toLowerCase())).map((l) => (
                    <span key={l} className="rounded bg-muted px-1.5 py-0.5 text-[10px] uppercase tracking-wide text-muted-foreground">{l}</span>
                  ))}
                </div>
              )}
              <hr className="my-3" />
              <EmailContent expanded key={activeAccount?.id + openMessage.id} accountId={activeAccount?.id} bodyHtml={openMessage.bodyHtml} bodyText={openMessage.bodyText} />
            </div>
          ) : (
            <div className="flex flex-1 flex-col items-center justify-center gap-2 text-muted-foreground">
              <Mail className="h-10 w-10" />
              <span className="text-sm">Select a message to read</span>
            </div>
          )}
        </section>
      )}

      {/* Compose / reply dialog */}
      <Dialog open={compose !== null} onOpenChange={(o) => { if (!o) setCompose(null) }}>
        <DialogContent className="max-w-xl">
          <DialogHeader>
            <DialogTitle>{compose?.replyToMessageId ? 'Reply' : 'New message'}</DialogTitle>
          </DialogHeader>
          {compose && (
            <div className="flex flex-col gap-2">
              <Label className="space-y-1"><span className="text-xs text-muted-foreground">From</span>
                <Select value={compose.accountId ?? activeAccount?.id} disabled={Boolean(compose.replyToMessageId)} onValueChange={accountId => setCompose({ ...compose, accountId })}>
                  <SelectTrigger aria-label="From account"><SelectValue /></SelectTrigger>
                  <SelectContent>{accounts.map(account => <SelectItem key={account.id} value={account.id}>{account.email}</SelectItem>)}</SelectContent>
                </Select>
              </Label>
              <Input aria-label="To" placeholder="To" value={compose.to} onChange={(e) => setCompose({ ...compose, to: e.target.value })} />
              <Input aria-label="Subject" placeholder="Subject" value={compose.subject} onChange={(e) => setCompose({ ...compose, subject: e.target.value })} />
              <Textarea aria-label="Message body" placeholder="Write your message…" rows={10} value={compose.body}
                onChange={(e) => setCompose({ ...compose, body: e.target.value })} />
              {composeAccount?.signature && composeAccount.signatureEnabled !== false && <div className="space-y-2 rounded-md bg-muted/50 p-3">
                <label className="flex items-center gap-2 text-xs"><input type="checkbox" checked={compose.includeSignature !== false} onChange={event => setCompose({ ...compose, includeSignature: event.target.checked })} />Include account signature</label>
                {compose.includeSignature !== false && <pre className="whitespace-pre-wrap break-words font-sans text-xs text-muted-foreground">{composeAccount.signature}</pre>}
              </div>}
            </div>
          )}
          <DialogFooter>
            <Button variant="ghost" onClick={() => setCompose(null)}><X className="mr-1.5 h-4 w-4" /> Discard</Button>
            <Button onClick={send} disabled={sending || !compose?.body}>
              {sending ? <Loader2 className="mr-1.5 h-4 w-4 animate-spin" /> : <Send className="mr-1.5 h-4 w-4" />} Send
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
