import { guideTab, guideTarget, useGuidedPage } from '@/components/app-shell/guide-targets'
import { LoadingState } from '@/components/ui/loading-state'
import { useEffect, useMemo, useState } from 'react'
import { AlertCircle, Brain, ChevronLeft, ChevronRight, Copy, KeyRound, Loader2, Plus, RefreshCw, Trash2 } from 'lucide-react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { ScrollArea } from '@/components/ui/scroll-area'
import { Separator } from '@/components/ui/separator'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { Textarea } from '@/components/ui/textarea'
import { agentsApi, type ReminderRecord, type ReminderSnapshot, type UserSecretRecord } from '@/lib/agents-api'
import { cn } from '@/lib/utils'
import { TooltipHint } from '@/components/ui/tooltip'

import { useAuth } from '@/hooks/useAuth'
import { BiometricData } from './BiometricData'
import { MeetingNotes } from './MeetingNotes'

type ReminderStatusFilter = 'active' | 'archived' | 'all'

const MEMORY_PAGE_SIZE = 20
const sectionTabClassName = 'min-h-11 shrink-0 text-compact-label [@media(pointer:fine)]:min-h-8'

function parseTags(value: string | string[] | null | undefined): string[] {
  if (Array.isArray(value)) return value
  if (!value) return []
  try {
    const parsed = JSON.parse(value) as unknown
    return Array.isArray(parsed) ? parsed.filter((tag): tag is string => typeof tag === 'string') : []
  } catch {
    return value.split(',').map((tag) => tag.trim()).filter(Boolean)
  }
}

function normalizeTags(value: string): string[] {
  return [...new Set(value.split(',').map((tag) => tag.trim().toLowerCase()).filter(Boolean))]
}

function formatDate(value: string | null | undefined): string {
  if (!value) return 'No activity'
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return value
  return new Intl.DateTimeFormat(undefined, {
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  }).format(date)
}

function getMeetingLocation() {
  const params = new URLSearchParams(window.location.search)
  const meeting = params.get('meeting')
  return { meeting, open: Boolean(meeting) || params.get('section') === 'meetings' }
}

export function MemoryPage() {
  const { user } = useAuth()
  const guided = useGuidedPage()
  const [meetingLocation, setMeetingLocation] = useState(() => guided ? { meeting: null, open: false } : getMeetingLocation())
  const [tab, setTab] = useState(() => meetingLocation.open ? 'meetings' : 'memories')
  const [meetingRefresh, setMeetingRefresh] = useState(0)
  useEffect(() => {
    if (guided) return
    function syncMeetingLocation() {
      const location = getMeetingLocation()
      setMeetingLocation(location)
      setTab(current => location.open ? 'meetings' : current === 'meetings' ? 'memories' : current)
    }
    window.addEventListener('popstate', syncMeetingLocation)
    return () => window.removeEventListener('popstate', syncMeetingLocation)
  }, [guided])
  const [snapshot, setSnapshot] = useState<ReminderSnapshot | null>(null)
  const [statusFilter, setStatusFilter] = useState<ReminderStatusFilter>('active')
  const [projectFilter, setProjectFilter] = useState('all')
  const [search, setSearch] = useState('')
  const [memoryPage, setMemoryPage] = useState(0)
  const [showAdd, setShowAdd] = useState(false)
  const [newContent, setNewContent] = useState('')
  const [newTags, setNewTags] = useState('')
  const [newProjectId, setNewProjectId] = useState('none')
  const [secrets, setSecrets] = useState<UserSecretRecord[]>([])
  const [secretType, setSecretType] = useState('ssh-password')
  const [secretLabel, setSecretLabel] = useState('')
  const [secretKey, setSecretKey] = useState('')
  const [secretValue, setSecretValue] = useState('')
  const [snapshotLoading, setSnapshotLoading] = useState(true)
  const [secretsLoading, setSecretsLoading] = useState(true)
  const [snapshotRefresh, setSnapshotRefresh] = useState(0)
  const [secretsRefresh, setSecretsRefresh] = useState(0)
  const [snapshotFailed, setSnapshotFailed] = useState(false)
  const [secretsFailed, setSecretsFailed] = useState(false)
  const [isSaving, setIsSaving] = useState(false)
  const [exportCopied, setExportCopied] = useState(false)
  const [memoryError, setMemoryError] = useState<string | null>(null)
  const [secretError, setSecretError] = useState<string | null>(null)
  const usesSnapshot = tab === 'memories' || tab === 'projects' || tab === 'threads'
  const showsSecrets = tab === 'secrets'

  useEffect(() => {
    if (!usesSnapshot) return
    const controller = new AbortController()
    const { signal } = controller
    setSnapshotLoading(true)
    void agentsApi.getRemindersSnapshot({ status: statusFilter, limit: 200 }, signal)
      .then(data => { if (!signal.aborted) { setSnapshot(data); setSnapshotFailed(false) } })
      .catch(() => { if (!signal.aborted) setSnapshotFailed(true) })
      .finally(() => { if (!signal.aborted) setSnapshotLoading(false) })
    return () => controller.abort()
  }, [usesSnapshot, statusFilter, snapshotRefresh])

  useEffect(() => {
    if (!showsSecrets) return
    const controller = new AbortController()
    const { signal } = controller
    setSecretsLoading(true)
    void agentsApi.listUserSecrets({}, signal)
      .then(data => { if (!signal.aborted) { setSecrets(data); setSecretsFailed(false) } })
      .catch(() => { if (!signal.aborted) setSecretsFailed(true) })
      .finally(() => { if (!signal.aborted) setSecretsLoading(false) })
    return () => controller.abort()
  }, [showsSecrets, secretsRefresh])

  const projects = snapshot?.projects ?? []
  const reminders = useMemo(() => {
    const all = snapshot?.reminders ?? []
    return all.filter((reminder) => (statusFilter === 'all' || reminder.status === statusFilter)
      && (projectFilter === 'all' || reminder.projectId === projectFilter)
      && reminder.content.toLowerCase().includes(search.trim().toLowerCase()))
  }, [snapshot?.reminders, projectFilter, search, statusFilter])
  const memoryPageCount = Math.max(1, Math.ceil(reminders.length / MEMORY_PAGE_SIZE))
  const currentMemoryPage = Math.min(memoryPage, memoryPageCount - 1)
  const pagedReminders = reminders.slice(currentMemoryPage * MEMORY_PAGE_SIZE, (currentMemoryPage + 1) * MEMORY_PAGE_SIZE)
  useEffect(() => { setMemoryPage(0) }, [search, projectFilter, statusFilter])
  useEffect(() => { setMemoryPage((page) => Math.min(page, memoryPageCount - 1)) }, [memoryPageCount])
  const threads = snapshot?.threads ?? []

  const projectById = useMemo(() => new Map(projects.map((project) => [project.id, project])), [projects])
  const sessionsById = useMemo(() => {
    const map = new Map<string, { name: string | null; projectId: string | null }>()
    for (const project of projects) {
      for (const session of project.sessions) {
        map.set(session.id, { name: session.name, projectId: session.projectId })
      }
    }
    return map
  }, [projects])

  const handleAdd = async () => {
    const content = newContent.trim()
    if (!content) return
    setIsSaving(true)
    setMemoryError(null)
    try {
      const created = await agentsApi.createReminder({
        content,
        projectId: newProjectId === 'none' ? null : newProjectId,
        tags: normalizeTags(newTags),
        sourceType: 'user',
        sourceSurface: 'web',
      })
      setSnapshot((current) => current ? { ...current, reminders: [created, ...current.reminders] } : current)
      setNewContent('')
      setNewTags('')
      setShowAdd(false)
    } catch (err) {
      setMemoryError(err instanceof Error ? err.message : 'Failed to add memory')
    } finally {
      setIsSaving(false)
    }
  }

  const updateReminder = async (reminder: ReminderRecord, patch: Parameters<typeof agentsApi.updateReminder>[1]) => {
    setSnapshot((current) => current ? {
      ...current,
      reminders: current.reminders.map((item) => item.id === reminder.id ? { ...item, ...patch, tags: patch.tags ? JSON.stringify(patch.tags) : item.tags } : item),
    } : current)
    try {
      const updated = await agentsApi.updateReminder(reminder.id, patch)
      setSnapshot((current) => current ? {
        ...current,
        reminders: current.reminders.map((item) => item.id === reminder.id ? updated : item),
      } : current)
    } catch (err) {
      setMemoryError(err instanceof Error ? err.message : 'Failed to update memory')
      setSnapshotRefresh(value => value + 1)
    }
  }

  const removeReminder = async (id: string) => {
    const previous = snapshot
    setSnapshot((current) => current ? { ...current, reminders: current.reminders.filter((reminder) => reminder.id !== id) } : current)
    try {
      await agentsApi.deleteReminder(id)
    } catch (err) {
      setSnapshot(previous)
      setMemoryError(err instanceof Error ? err.message : 'Failed to delete memory')
    }
  }

  const handleAddSecret = async () => {
    const label = secretLabel.trim()
    const key = secretKey.trim()
    if (secretsLoading || isSaving || !label || !key || !secretValue) return
    setIsSaving(true)
    setSecretError(null)
    try {
      const created = await agentsApi.createUserSecret({
        type: secretType,
        key,
        label,
        value: secretValue,
      })
      setSecrets((current) => [created, ...current.filter((secret) => secret.id !== created.id)])
      setSecretLabel('')
      setSecretKey('')
      setSecretValue('')
    } catch (err) {
      setSecretError(err instanceof Error ? err.message : 'Failed to save secret')
    } finally {
      setIsSaving(false)
    }
  }

  const removeSecret = async (id: string) => {
    const previous = secrets
    setSecrets((current) => current.filter((secret) => secret.id !== id))
    try {
      await agentsApi.deleteUserSecret(id)
    } catch (err) {
      setSecrets(previous)
      setSecretError(err instanceof Error ? err.message : 'Failed to delete secret')
    }
  }

  const copyMarkdownExport = async () => {
    setMemoryError(null)
    try {
      const markdown = await agentsApi.exportMemoryMarkdown({
        status: statusFilter,
        projectId: projectFilter,
        limit: 500,
      })
      await navigator.clipboard.writeText(markdown)
      setExportCopied(true)
      window.setTimeout(() => setExportCopied(false), 1400)
    } catch (err) {
      setMemoryError(err instanceof Error ? err.message : 'Failed to copy memory export')
    }
  }

  const refreshing = usesSnapshot ? snapshotLoading : showsSecrets && secretsLoading
  const loadFailed = usesSnapshot ? snapshotFailed : showsSecrets && secretsFailed
  const actionError = showsSecrets ? secretError : usesSnapshot ? memoryError : null

  function refreshSection() {
    if (showsSecrets) setSecretsRefresh(value => value + 1)
    if (usesSnapshot) setSnapshotRefresh(value => value + 1)
    if (tab === 'meetings') setMeetingRefresh(value => value + 1)
  }

  return (
    <Tabs value={tab} onValueChange={setTab} className="min-w-0">
      <header className="ui-workspace-header sticky top-0 z-20">
        <div className="mx-auto w-full max-w-5xl space-y-2 px-4 py-2 sm:px-6">
          <div className="flex min-h-11 items-center justify-between gap-4 sm:[@media(pointer:fine)]:min-h-9">
            <div className="flex min-w-0 items-center gap-2">
              <Brain aria-hidden="true" className="size-icon-md shrink-0 text-muted-foreground" />
              <h1 className="ui-workspace-heading">Memory</h1>
            </div>
            {tab !== 'biometric' && (
              <TooltipHint content="Refresh section">
                <Button variant="ghost" size="panel-icon" onClick={refreshSection} disabled={refreshing} aria-label="Refresh section">
                  <RefreshCw aria-hidden="true" className={cn(refreshing && 'animate-spin')} />
                </Button>
              </TooltipHint>
            )}
          </div>
          <TabsList aria-label="Memory sections" className="settings-tab-strip flex h-auto w-full flex-wrap justify-start [@media(pointer:fine)]:flex-nowrap [@media(pointer:fine)]:overflow-x-auto">
            <TabsTrigger className={sectionTabClassName} {...guideTab('memory', 'memories', setTab)}>Memories</TabsTrigger>
            {user && <TabsTrigger className={sectionTabClassName} {...guideTab('memory', 'meetings', setTab)}>Meetings</TabsTrigger>}
            <TabsTrigger className={sectionTabClassName} {...guideTab('memory', 'projects', setTab)}>Projects & chats</TabsTrigger>
            <TabsTrigger className={sectionTabClassName} {...guideTab('memory', 'threads', setTab)}>Threads</TabsTrigger>
            <TabsTrigger className={sectionTabClassName} value="secrets">Secrets</TabsTrigger>
            {user && <TabsTrigger className={sectionTabClassName} value="biometric">Biometric data</TabsTrigger>}
          </TabsList>
        </div>
      </header>
      <div className="mx-auto w-full max-w-5xl px-4 pb-6 sm:px-6 sm:pb-8">
        {loadFailed && (
          <LoadingState
            label={showsSecrets ? 'Loading saved secrets…' : 'Loading memory data…'}
            variant="inline"
            className="mt-3 rounded-lg border p-3"
            error={showsSecrets ? 'Could not load saved secrets.' : 'Could not load memory data.'}
            retrying={refreshing}
            onRetry={refreshSection}
          />
        )}
        {actionError && (
          <div role="alert" className="mt-3 flex flex-wrap items-center gap-2 rounded-lg border border-destructive/30 bg-destructive/10 p-3 text-sm text-destructive">
            <AlertCircle aria-hidden="true" className="size-icon-md shrink-0" />
            <span className="min-w-0 flex-1 break-words">{actionError}</span>
            <Button variant="ghost" onClick={() => showsSecrets ? setSecretError(null) : setMemoryError(null)}>Dismiss</Button>
          </div>
        )}
        {user && <TabsContent value="meetings" className="mt-4"><MeetingNotes key={user.id} linkedId={meetingLocation.meeting} refresh={meetingRefresh} /></TabsContent>}
        {user && <TabsContent value="biometric" className="mt-6"><BiometricData key={user.id} userId={user.id} /></TabsContent>}
        <TabsContent value="memories" className="mt-6 space-y-5">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div><h2 className="text-lg font-semibold">Saved memories</h2><p className="mt-1 text-sm text-muted-foreground">{snapshot && `${reminders.length} matching${snapshot.reminders.length >= 200 ? ' · showing up to 200' : ''} · `}Chat history is separate.</p></div>
            <Button {...guideTarget('memory', 'add')} onClick={() => setShowAdd(!showAdd)}><Plus className="mr-2 h-4 w-4" />{showAdd ? 'Close' : 'Add memory'}</Button>
          </div>
          {showAdd && <Card><CardContent className="space-y-4 p-4 sm:p-5">
            <div className="space-y-2"><Label htmlFor="new-reminder-content">What should Jait remember?</Label><Textarea id="new-reminder-content" value={newContent} onChange={(event) => setNewContent(event.target.value)} placeholder="For example, prefer concise explanations" /></div>
            <div className="grid gap-4 sm:grid-cols-2"><div className="space-y-2"><Label>Scope</Label><Select value={newProjectId} onValueChange={setNewProjectId}><SelectTrigger><SelectValue /></SelectTrigger><SelectContent><SelectItem value="none">All projects</SelectItem>{projects.map((project) => <SelectItem key={project.id} value={project.id}>{project.title || project.rootPath || 'Untitled project'}</SelectItem>)}</SelectContent></Select></div><div className="space-y-2"><Label htmlFor="new-reminder-tags">Tags (optional)</Label><Input id="new-reminder-tags" value={newTags} onChange={(event) => setNewTags(event.target.value)} placeholder="Separate with commas" /></div></div>
            <Button onClick={() => void handleAdd()} disabled={isSaving || !newContent.trim()}>{isSaving && <Loader2 className="mr-2 h-4 w-4 animate-spin" />}Save memory</Button>
          </CardContent></Card>}
          <div className="flex flex-col gap-2 sm:flex-row"><Input {...guideTarget('memory', 'search')} aria-label="Search memories" placeholder="Search memories…" value={search} onChange={(event) => setSearch(event.target.value)} className="sm:flex-1" /><Select value={projectFilter} onValueChange={setProjectFilter}><SelectTrigger aria-label="Filter by project" className="sm:w-48"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="all">All projects</SelectItem>{projects.map((project) => <SelectItem key={project.id} value={project.id}>{project.title || project.rootPath || 'Untitled project'}</SelectItem>)}</SelectContent></Select><Select value={statusFilter} onValueChange={(next) => setStatusFilter(next as ReminderStatusFilter)}><SelectTrigger aria-label="Filter by status" className="sm:w-36"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="active">Active</SelectItem><SelectItem value="archived">Archived</SelectItem><SelectItem value="all">All statuses</SelectItem></SelectContent></Select></div>
          {snapshotLoading && !snapshotFailed && reminders.length === 0 ? <LoadingState label="Loading memories…" /> : !snapshot || (snapshotFailed && reminders.length === 0) ? null : reminders.length === 0 ? <div className="rounded-xl border border-dashed px-4 py-16 text-center"><Brain className="mx-auto mb-3 h-8 w-8 text-muted-foreground" /><h3 className="font-medium">No memories found</h3><p className="mt-1 text-sm text-muted-foreground">Try another filter or add a memory.</p></div> : <div><div className="divide-y rounded-xl border">{pagedReminders.map((reminder) => {
            const isEngineMemory = reminder.kind === 'engine'
            const project = reminder.projectId ? projectById.get(reminder.projectId) : null
            const session = reminder.sessionId ? sessionsById.get(reminder.sessionId) : null
            const tags = parseTags(reminder.tags)
            return <div key={reminder.id} className="space-y-3 p-4 sm:p-5"><div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground"><Badge variant="secondary">{isEngineMemory ? 'Engine memory' : project ? (project.title || project.rootPath || 'Project') : 'Global'}</Badge>{reminder.status === 'archived' && <Badge variant="outline">Archived</Badge>}<span>Updated {formatDate(reminder.updatedAt)}</span></div>
              <Textarea aria-label="Memory content" className="min-h-16 resize-y border-transparent bg-transparent px-0 shadow-none focus-visible:border-input focus-visible:px-3" defaultValue={reminder.content} readOnly={isEngineMemory} onBlur={(event) => { const content = event.target.value.trim(); if (!isEngineMemory && content && content !== reminder.content) void updateReminder(reminder, { content }); else if (!content) event.target.value = reminder.content }} />
              {tags.length > 0 && <div className="flex flex-wrap gap-1">{tags.map((tag) => <Badge key={tag} variant="outline">{tag}</Badge>)}</div>}
              <details className="text-sm"><summary className="cursor-pointer text-muted-foreground">Details and actions</summary><div className="mt-3 space-y-3"><div className="space-y-1 text-xs text-muted-foreground"><p>Source: {reminder.sourceType} · {reminder.sourceSurface}{reminder.sourceId ? ` · ${reminder.sourceId}` : ''}</p>{session && <p>Chat: {session.name || 'Chat'}</p>}<p>Used {reminder.usageCount ?? 0} times · Last retrieved: {formatDate(reminder.lastRetrievedAt)}</p>{isEngineMemory && <p>Engine memories cannot be edited or archived here.</p>}</div><div className="flex flex-wrap gap-2">{!isEngineMemory && <Button variant="outline" size="sm" onClick={() => void updateReminder(reminder, { status: reminder.status === 'active' ? 'archived' : 'active' })}>{reminder.status === 'active' ? 'Archive' : 'Restore'}</Button>}<Button variant="outline" size="sm" onClick={() => void removeReminder(reminder.id)}><Trash2 className="mr-2 h-4 w-4" />Delete</Button></div></div></details>
            </div>
          })}</div>
            <nav aria-label="Memory pages" className="sticky bottom-0 z-10 flex flex-wrap items-center justify-between gap-3 border-t bg-background px-1 py-3 text-sm text-muted-foreground">
              <span>Page {currentMemoryPage + 1} of {memoryPageCount} · {currentMemoryPage * MEMORY_PAGE_SIZE + 1}–{Math.min((currentMemoryPage + 1) * MEMORY_PAGE_SIZE, reminders.length)} of {reminders.length}</span>
              <div className="flex gap-2">
                <Button variant="outline" size="sm" onClick={() => setMemoryPage((page) => Math.max(0, page - 1))} disabled={currentMemoryPage === 0}><ChevronLeft className="mr-1 h-4 w-4" /> Previous</Button>
                <Button variant="outline" size="sm" onClick={() => setMemoryPage((page) => Math.min(memoryPageCount - 1, page + 1))} disabled={currentMemoryPage >= memoryPageCount - 1}>Next <ChevronRight className="ml-1 h-4 w-4" /></Button>
              </div>
            </nav>
          </div>}
          <div className="flex justify-end"><Button variant="ghost" size="sm" onClick={() => void copyMarkdownExport()}><Copy className="mr-2 h-4 w-4" />{exportCopied ? 'Copied' : 'Copy by project and status as Markdown'}</Button></div>
        </TabsContent>
            <TabsContent value="projects" className="mt-6">
              <p className="mb-4 text-sm text-muted-foreground">Projects and their recent chats provide context alongside saved memories.</p>
              <ScrollArea className="max-h-[42rem] pr-1">
                <div className="space-y-2">
                  {projects.map((project) => (
                    <Card key={project.id}>
                      <CardContent className="p-3">
                        <div className="flex items-start justify-between gap-3">
                          <div className="min-w-0">
                            <div className="truncate text-sm font-medium">{project.title || project.rootPath || 'Untitled project'}</div>
                            <div className="truncate text-xs text-muted-foreground">{project.rootPath || project.nodeId || 'No path'}</div>
                          </div>
                          <Badge variant="outline" className="shrink-0">{project.reminderCount}</Badge>
                        </div>
                        <Separator className="my-3" />
                        <div className="space-y-1.5">
                          {project.sessions.slice(0, 6).map((session) => (
                            <div key={session.id} className="flex items-center justify-between gap-2 text-xs">
                              <span className="min-w-0 truncate">{session.name || 'Chat'}</span>
                              <span className="shrink-0 text-muted-foreground">{formatDate(session.lastActiveAt)}</span>
                            </div>
                          ))}
                          {project.sessions.length === 0 && <div className="text-xs text-muted-foreground">No chats yet</div>}
                        </div>
                      </CardContent>
                    </Card>
                  ))}
                  {projects.length === 0 && snapshotLoading && !snapshotFailed && <LoadingState label="Loading projects and chats…" />}
                  {projects.length === 0 && !snapshotLoading && !snapshotFailed && (
                    <Card className="border-2 border-dashed shadow-none">
                      <CardContent className="p-6 text-center text-sm text-muted-foreground">No projects yet</CardContent>
                    </Card>
                  )}
                </div>
              </ScrollArea>
            </TabsContent>
            <TabsContent value="threads" className="mt-6">
              <p className="mb-4 text-sm text-muted-foreground">Recent threads are listed here as context; they are separate from saved memories.</p>
              <ScrollArea className="max-h-[42rem] pr-1">
                <div className="space-y-2">
                  {threads.slice(0, 12).map((thread) => (
                    <Card key={thread.id}>
                      <CardContent className="p-3">
                        <div className="flex items-start justify-between gap-3">
                          <div className="min-w-0">
                            <div className="truncate text-sm font-medium">{thread.title}</div>
                            <div className="truncate text-xs text-muted-foreground">{thread.providerId} · {formatDate(thread.updatedAt)}</div>
                          </div>
                          <Badge variant={thread.status === 'completed' ? 'secondary' : 'outline'} className="shrink-0">{thread.status}</Badge>
                        </div>
                      </CardContent>
                    </Card>
                  ))}
                  {threads.length === 0 && snapshotLoading && !snapshotFailed && <LoadingState label="Loading threads…" />}
                  {threads.length === 0 && !snapshotLoading && !snapshotFailed && (
                    <Card className="border-2 border-dashed shadow-none">
                      <CardContent className="p-6 text-center text-sm text-muted-foreground">No past threads yet</CardContent>
                    </Card>
                  )}
                </div>
              </ScrollArea>
            </TabsContent>
            <TabsContent value="secrets" className="mt-6">
              <p className="mb-4 text-sm text-muted-foreground">Save API keys and SSH passwords here. To use an API key in chat, give Jait its key name and the destination file.</p>
              <Card>
                <CardContent className="space-y-3 p-3">
                  <form className="grid gap-3" onSubmit={event => { event.preventDefault(); void handleAddSecret() }}>
                    <div className="space-y-1.5">
                      <Label htmlFor="secret-type">Secret type</Label>
                      <Select value={secretType} onValueChange={(type) => { setSecretType(type); setSecretValue('') }}>
                        <SelectTrigger id="secret-type"><SelectValue /></SelectTrigger>
                        <SelectContent>
                          <SelectItem value="ssh-password">SSH password</SelectItem>
                          <SelectItem value="api-key">API key</SelectItem>
                        </SelectContent>
                      </Select>
                    </div>
                    <div className="space-y-1.5">
                      <Label htmlFor="secret-label">Label</Label>
                      <Input id="secret-label" value={secretLabel} onChange={(event) => setSecretLabel(event.target.value)} />
                    </div>
                    <div className="space-y-1.5">
                      <Label htmlFor="secret-key">{secretType === 'api-key' ? 'Key name' : 'SSH connection'}</Label>
                      <Input id="secret-key" value={secretKey} onChange={(event) => setSecretKey(event.target.value)} placeholder={secretType === 'api-key' ? 'reporting-api' : 'alice@192.0.2.10:22'} />
                    </div>
                    <div className="space-y-1.5">
                      <Label htmlFor="secret-value">{secretType === 'api-key' ? 'API key' : 'Password'}</Label>
                      <Input id="secret-value" type="password" value={secretValue} onChange={(event) => setSecretValue(event.target.value)} autoComplete="off" />
                    </div>
                    <Button type="submit" className="justify-self-start" disabled={secretsLoading || isSaving || !secretLabel.trim() || !secretKey.trim() || !secretValue}>
                      {isSaving ? <Loader2 aria-hidden="true" className="animate-spin" /> : <KeyRound aria-hidden="true" />}
                      Save secret
                    </Button>
                  </form>
                  <Separator />
                  <ScrollArea className="max-h-[30rem] pr-1">
                    <div className="space-y-2">
                      {secrets.map((secret) => (
                        <Card key={secret.id}>
                          <CardContent className="p-3">
                            <div className="flex items-start justify-between gap-3">
                              <div className="min-w-0">
                                <div className="truncate text-sm font-medium">{secret.label}</div>
                                <div className="truncate text-xs text-muted-foreground">{secret.type} · {secret.key}</div>
                                <div className="mt-1 text-xs text-muted-foreground">{secret.lastUsedAt ? `Last used ${formatDate(secret.lastUsedAt)}` : 'Never used'}</div>
                              </div>
                              <TooltipHint content="Delete secret">
                                <Button variant="ghost" size="icon" className="shrink-0" aria-label={`Delete ${secret.label}`} disabled={secretsLoading} onClick={() => void removeSecret(secret.id)}>
                                  <Trash2 aria-hidden="true" />
                                </Button>
                              </TooltipHint>
                            </div>
                          </CardContent>
                        </Card>
                      ))}
                      {secrets.length === 0 && secretsLoading && !secretsFailed && <LoadingState label="Loading saved secrets…" />}
                      {secrets.length === 0 && !secretsLoading && !secretsFailed && (
                        <Card className="border-2 border-dashed shadow-none">
                          <CardContent className="p-6 text-center text-sm text-muted-foreground">No saved secrets</CardContent>
                        </Card>
                      )}
                    </div>
                  </ScrollArea>
                </CardContent>
              </Card>
            </TabsContent>
      </div>
    </Tabs>
  )
}
