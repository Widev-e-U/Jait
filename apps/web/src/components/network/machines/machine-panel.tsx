import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { ArrowLeft, Plus, RefreshCw, Search, Server } from 'lucide-react'
import { createMachineApi, MachineRequestError } from '@jait/api-client'
import type { MachineEnrollment, MachineOverview, ManagedMachine } from '@jait/shared'
import { guideTarget } from '@/components/app-shell/guide-targets'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { LoadingState } from '@/components/ui/loading-state'
import { SidePanel, SidePanelRow } from '@/components/ui/side-panel'
import { TooltipHint } from '@/components/ui/tooltip'
import { getApiUrl } from '@/lib/gateway-url'
import type { TopologyResponse } from '@/lib/network-topology'
import { cn } from '@/lib/utils'
import { icons, MachineDetail, machineStatus, projectName, transport } from './machine-detail'
import { MachineEditor } from './machine-editor'
import './machines.css'

interface Props {
  token?: string | null
  hosts: TopologyResponse['hosts']
  back: () => void
}

class GatewayChanged extends Error {
  constructor() {
    super('The gateway changed. Reopen Network before using these machines.')
  }
}

function acceptsPasswords(gateway: string) {
  try {
    const url = new URL(gateway, window.location.href)
    if (url.username || url.password) return false
    const local = url.hostname === 'localhost' || url.hostname === '[::1]' || /^127(?:\.\d{1,3}){3}$/.test(url.hostname)
    return url.protocol === 'https:' || (url.protocol === 'http:' && local)
  } catch {
    return false
  }
}

function describeFailure(error: unknown) {
  return error instanceof MachineRequestError || error instanceof GatewayChanged ? error.message :
    'The gateway did not confirm the result. Refresh and check the machine before retrying.'
}

export function MachinePanel({ token, hosts, back }: Props) {
  const [gateway] = useState(getApiUrl)
  const api = useMemo(() => createMachineApi((path, init) => {
    // Desktop settings and other tabs can change the gateway while a form is open.
    if (getApiUrl() !== gateway) throw new GatewayChanged()
    const headers = new Headers(init.headers)
    if (token) headers.set('Authorization', 'Bearer ' + token)
    return fetch(gateway + path, { ...init, headers })
  }), [gateway, token])
  const [data, setData] = useState<MachineOverview>()
  const [selected, setSelected] = useState('')
  const [query, setQuery] = useState('')
  const [editing, setEditing] = useState<{ machine?: ManagedMachine; template?: ManagedMachine }>()
  const [pending, setPending] = useState('')
  const [error, setError] = useState('')
  const [readError, setReadError] = useState('')
  const [refreshing, setRefreshing] = useState(false)
  const request = useRef<AbortController | null>(null)
  const alive = useRef(true)
  const locked = useRef(false)
  const refresh = useCallback(async (background = false) => {
    if (!alive.current || (background && (document.hidden || request.current))) return
    request.current?.abort()
    const controller = new AbortController()
    request.current = controller
    if (!background) setRefreshing(true)
    try {
      const inventory = await api.list(controller.signal)
      if (controller.signal.aborted) return
      setData(inventory)
      setReadError('')
    } catch (reason) {
      if (controller.signal.aborted) return
      if (reason instanceof GatewayChanged || (reason instanceof MachineRequestError && [401, 403].includes(reason.status))) {
        setData(undefined)
        setEditing(undefined)
      }
      setReadError(reason instanceof GatewayChanged ? reason.message : 'Could not refresh agent machines. Check the gateway connection.')
    } finally {
      if (request.current === controller) {
        request.current = null
        if (!controller.signal.aborted) setRefreshing(false)
      }
    }
  }, [api])
  useEffect(() => {
    alive.current = true
    void refresh()
    const update = () => { void refresh(true) }
    const timer = setInterval(update, 12_000)
    document.addEventListener('visibilitychange', update)
    return () => {
      alive.current = false
      clearInterval(timer)
      document.removeEventListener('visibilitychange', update)
      request.current?.abort()
    }
  }, [refresh])

  async function save(enrollment: MachineEnrollment) {
    if (!alive.current || locked.current) return
    if ((enrollment.loginPassword || enrollment.adminPassword) && !acceptsPasswords(gateway)) {
      throw new Error('Use HTTPS or a local gateway to save a password.')
    }
    locked.current = true
    setError('')
    try {
      const saved = await api.save(enrollment)
      if (!alive.current) return
      setEditing(undefined)
      setSelected(saved.id)
      setQuery('')
      await refresh()
    } catch (reason) {
      throw new Error(describeFailure(reason))
    } finally {
      locked.current = false
    }
  }

  async function run(label: string, operation: () => Promise<unknown>) {
    if (!alive.current || locked.current) return
    locked.current = true
    setPending(label)
    setError('')
    try {
      await operation()
    } catch (reason) {
      if (alive.current) setError(describeFailure(reason))
    } finally {
      await refresh()
      locked.current = false
      if (alive.current) setPending('')
    }
  }

  const search = query.trim().toLowerCase()
  const rows = data?.machines.filter(m =>
    [m.name, transport[m.kind], projectName(data, m), ...m.tasks].some(value => value.toLowerCase().includes(search))) || []
  const current = rows.find(m => m.id === selected) || rows[0]
  const hasDetail = current && selected === current.id
  const total = data?.machines.length || 0
  return <div className="machine-workspace flex h-full min-w-0 flex-col bg-background">
    <header className="ui-workspace-header flex max-h-[35%] shrink-0 flex-wrap items-center justify-between gap-1 overflow-y-auto px-3 py-1.5">
      <div className="flex items-center gap-2">
        <TooltipHint content="Back to network"><Button aria-label="Back to network" size="panel-icon" variant="ghost" onClick={back}>
          <ArrowLeft aria-hidden="true" />
        </Button></TooltipHint>
        <h1 className="ui-workspace-heading">Agent machines</h1>
      </div>
      <div className="ml-auto flex items-center gap-1">
        <TooltipHint content="Refresh machines">
          <Button size="panel-icon" variant="ghost" disabled={refreshing} aria-label="Refresh machines"
            onClick={() => { setError(''); void refresh() }}>
            <RefreshCw aria-hidden="true" className={cn(refreshing && 'motion-safe:animate-spin')} />
          </Button>
        </TooltipHint>
        <Button size="panel" disabled={!data || !!pending || !!readError} onClick={() => setEditing({})} {...guideTarget('network', 'enroll')}>
          <Plus aria-hidden="true" />Add machine
        </Button>
      </div>
    </header>
    {pending && <p role="status" className="border-b px-4 py-2 text-sm">{pending}…</p>}
    {data && (error || readError) && <p role="alert" className="border-b px-4 py-2 text-sm text-destructive">{error || readError}</p>}
    {!data ? <LoadingState label="Loading agent machines…" error={readError || undefined} retrying={refreshing} onRetry={() => void refresh()} /> :
      !total ? <section className="mx-auto my-auto flex max-w-md flex-col items-center gap-3 overflow-y-auto p-5 text-center">
        <Server aria-hidden="true" className="size-6 text-muted-foreground" />
        <h2 className="text-base font-semibold">Choose where agents can work</h2>
        <p className="text-sm text-muted-foreground">{data.projects.length ?
          'Use Add machine to connect a project checkout, approve routine tasks and keep resources free for other services.' :
          'Create a local workspace before you add a machine.'}</p>
        <p className="text-xs text-muted-foreground">
          {data.nodes.length} paired · {data.sshAccounts.length} saved SSH accounts. Nothing runs until you enable it.
        </p>
      </section> :
        <div className={cn('flex min-h-0 flex-1', hasDetail && 'machine-selected')}>
          <SidePanel className="machine-list min-w-0 border-r" label="Enrolled machines" title={`Machines · ${total}`}>
            <div className="relative mb-2">
              <Search aria-hidden="true" className="absolute left-2.5 top-1/2 size-icon-sm -translate-y-1/2 text-muted-foreground" />
              <Input type="search" autoComplete="off" placeholder="Find machine or task" aria-label="Find machine or task"
                className="h-9 pl-8 text-sm [@media(pointer:coarse)]:min-h-11"
                value={query} onChange={event => { setQuery(event.target.value); setSelected('') }} />
            </div>
            {rows.map(m => {
              const Icon = icons[m.kind]
              return <SidePanelRow key={m.id} selected={current?.id === m.id} label={m.name}
                ariaLabel={m.name + ' · ' + projectName(data, m)} icon={<Icon className="size-icon-sm" />}
                meta={machineStatus(m)} description={transport[m.kind] + ' · ' + projectName(data, m)}
                onSelect={() => setSelected(m.id)} className="[@media(pointer:coarse)]:[&>button]:min-h-11" />
            })}
            {!rows.length && <p className="p-3 text-xs text-muted-foreground">No matching machines.</p>}
          </SidePanel>
          {current && <MachineDetail key={current.id} data={data} machine={current} api={api} run={run}
            busy={!!pending || !!readError} edit={() => setEditing({ machine: current })}
            reuse={() => setEditing({ template: current })} back={() => setSelected('')} />}
        </div>}
    {editing && data && <MachineEditor data={data} hosts={hosts} {...editing}
      onSave={save} onClose={() => setEditing(undefined)} />}
  </div>
}
