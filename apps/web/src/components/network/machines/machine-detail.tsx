import { useEffect, useState } from 'react'
import { Activity, ArrowLeft, CheckCircle2, CircleAlert, CirclePause, Clock3, Copy, Cpu, Eye, HardDrive,
  KeyRound, MemoryStick, Monitor, Pause, Pencil, Play, RotateCw, Server, Terminal, Trash2 } from 'lucide-react'
import type { MachineApi } from '@jait/api-client'
import type { MachineJob, MachineOverview, MachineProfile, ManagedMachine } from '@jait/shared'
import { guideTarget } from '@/components/app-shell/guide-targets'
import { Button } from '@/components/ui/button'
import { useConfirmDialog } from '@/components/ui/confirm-dialog'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { SelectField } from '@/components/ui/select'
import { TooltipHint } from '@/components/ui/tooltip'
import { cn } from '@/lib/utils'

export const transport = { gateway: 'Gateway', ssh: 'SSH', node: 'Paired node' }
export const icons = { gateway: Server, ssh: Terminal, node: Monitor }

const packages = {
  basics: { name: 'Build tools', list: 'python3, git, ca-certificates, build-essential' },
  rust: { name: 'Rust', list: 'cargo, rustc, build-essential, pkg-config, libssl-dev' },
  desktop: { name: 'Virtual display', list: 'xvfb, xauth, x11-utils, fonts-dejavu-core' },
}

function space(mib: number) {
  return mib >= 1024 ? `${(mib / 1024).toLocaleString(undefined, { maximumFractionDigits: 1 })} GiB` : `${mib} MiB`
}

const platforms = { linux: 'Linux', windows: 'Windows', macos: 'macOS' }

function duration(seconds: number) {
  const hours = Math.floor(seconds / 3600)
  const minutes = Math.floor(seconds % 3600 / 60)
  return [hours && `${hours} hr`, minutes && `${minutes} min`, seconds % 60 && `${seconds % 60} sec`]
    .filter(Boolean).join(' ') || '0 sec'
}

function when(value: number) {
  return new Date(value).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' })
}

export function projectName(data: MachineOverview, machine: ManagedMachine) {
  const project = data.projects.find(p => p.id === machine.config.projectId)
  return project?.title || project?.root || 'Project unavailable'
}

export function machineStatus(machine: ManagedMachine) {
  if (!machine.enabled) return 'Paused'
  if (machine.reason === 'All slots in use') return 'Busy'
  if (!machine.doctor.checkedAt && machine.reason === 'Health check required') return 'Pending'
  if (machine.reason) return 'Check needed'
  if (machine.tasks.length && machine.tasks.every(task => Object.hasOwn(machine.taskIssues, task))) return 'Check tasks'
  return 'Ready'
}

function JobDisplay({ api, job, onClose }: { api: MachineApi; job: MachineJob; onClose: () => void }) {
  const [frame, setFrame] = useState('')
  const [trigger] = useState(() => document.activeElement)
  const [error, setError] = useState(false)
  const [retry, setRetry] = useState(0)
  useEffect(() => {
    const controller = new AbortController()
    let timer: ReturnType<typeof setTimeout>
    const update = async () => {
      if (controller.signal.aborted) return
      if (document.hidden) setFrame('')
      else {
        try {
          const { png } = await api.frame(job.machineId, job.id, controller.signal)
          if (controller.signal.aborted) return
          if (!png.startsWith('iVBORw0KGgo') || png.length > 256 * 1024) throw new Error()
          setFrame('data:image/png;base64,' + png)
        } catch {
          if (!controller.signal.aborted) { setFrame(''); setError(true) }
          return
        }
      }
      timer = setTimeout(update, 2500)
    }
    void update()
    return () => { controller.abort(); clearTimeout(timer) }
  }, [api, job.id, job.machineId, retry])
  return <Dialog open onOpenChange={show => { if (!show) onClose() }}>
    <DialogContent className="max-h-[90dvh] w-[calc(100vw-1rem)] max-w-4xl overflow-auto p-4"
      onCloseAutoFocus={e => { if (trigger instanceof HTMLElement && trigger.isConnected) { e.preventDefault(); trigger.focus() } }}>
      <DialogHeader>
        <DialogTitle>Private display · {job.task}</DialogTitle>
        <DialogDescription>Only this job’s virtual screen is shown. Close the view to stop watching.</DialogDescription>
      </DialogHeader>
      {frame ? <img alt={`Virtual display for ${job.task}`} src={frame} className="w-full rounded-md" /> :
        error ? <div role="alert" className="flex flex-wrap items-center justify-between gap-2 text-sm">Display unavailable. Check that the job is running.
          <Button size="panel" variant="outline" onClick={() => { setError(false); setRetry(r => r + 1) }}>Retry</Button>
        </div> : <p role="status">Connecting to the virtual display…</p>}
    </DialogContent>
  </Dialog>
}

const outcomes: Record<MachineJob['state'], string> = {
  succeeded: 'Completed', failed: 'Failed', running: 'Running', interrupted: 'Interrupted',
  timedOut: 'Timed out', cancelled: 'Cancelled', diskLimit: 'Disk limit reached', blocked: 'Blocked',
}

interface Props {
  data: MachineOverview
  machine: ManagedMachine
  api: MachineApi
  busy: boolean
  run: (label: string, operation: () => Promise<unknown>) => Promise<void>
  edit: () => void
  reuse: () => void
  back: () => void
}

export function MachineDetail({ data, machine, api, busy, run, edit, reuse, back }: Props) {
  const confirm = useConfirmDialog()
  const [display, setDisplay] = useState('')
  const [profile, setProfile] = useState<MachineProfile>('basics')
  const { config, doctor, reserved, reason, enabled } = machine
  const { policy, target } = config
  const health = doctor.health
  const jobs = data.jobs.filter(j => j.machineId === machine.id)
  const watching = jobs.find(j => j.id === display && j.state === 'running' && !j.cancelRequested && j.desktop)
  const node = target.kind === 'node' ? data.nodes.find(n => n.nodeId === target.nodeId) : undefined
  const endpoint = target.kind === 'ssh' ? `${target.username}@${target.host}:${target.port}` :
    target.kind === 'node' ? node?.name || target.nodeId : 'This gateway'
  const admin = target.kind === 'node' ? node?.online && node.terminalGranted && node.privateAdmin :
    data.gatewayOwner && (target.kind === 'gateway' ? data.gatewayPlatform === 'linux' :
      data.sshSupported && !target.windows && health?.platform !== 'macos')
  const status = machineStatus(machine)
  const StatusIcon = !enabled ? CirclePause : status === 'Busy' || status === 'Pending' ? Clock3 : status !== 'Ready' ? CircleAlert : CheckCircle2
  const canMaintain = enabled && admin && !busy && !reserved.jobs
  const diskFloor = Math.max(policy.reserveDiskMib, Math.ceil((health?.diskTotalMib || 0) * 0.15))
  const metrics = [
    { label: 'Job slots in use', Icon: Activity, value: `${reserved.jobs} / ${policy.slots}`, hint: `${duration(policy.timeoutSeconds)} limit` },
    { label: 'CPU cores', Icon: Cpu, value: health?.cpu ?? '—', hint: `${policy.reserveCpu} kept free` },
    { label: 'Available memory', Icon: MemoryStick, value: health ? space(health.memoryMib) : '—', hint: space(policy.reserveMemoryMib) + ' kept free' },
    { label: 'Free disk', Icon: HardDrive, value: health ? space(health.diskMib) : '—', hint: space(diskFloor) + ' kept free' },
  ]

  async function ask(title: string, description: string, label: string, operation: () => Promise<unknown>, destructive = false) {
    if (await confirm({ title, description, confirmLabel: label, variant: destructive ? 'destructive' : 'default' })) {
      await run(label, operation)
    }
  }

  return <article aria-label="Machine details" className="machine-detail min-w-0 flex-1 overflow-y-auto text-sm [overflow-wrap:anywhere]">
    <div className="mx-auto max-w-5xl space-y-5 p-4">
      <Button className="machine-back" size="panel" variant="ghost" onClick={back}><ArrowLeft aria-hidden="true" />All machines</Button>
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <h2 className="text-xl font-semibold tracking-tight">{machine.name}</h2>
            <span className={cn('inline-flex items-center gap-1 text-xs font-medium',
              status === 'Ready' ? 'text-emerald-700 dark:text-emerald-400' : 'text-muted-foreground')}>
              <StatusIcon aria-hidden="true" className="size-icon-sm" />{status}
            </span>
          </div>
          <div className="mt-1 text-xs text-muted-foreground">
            {transport[machine.kind]} · {endpoint} · {projectName(data, machine)}
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-1">
          <Button size="panel" variant="outline" disabled={!enabled || busy} {...guideTarget('network', 'machine-health')}
            onClick={() => void run('Check health', () => api.action('check', machine))}>
            <RotateCw aria-hidden="true" />Check health
          </Button>
          <Button size="panel" variant="ghost" disabled={busy} onClick={edit} {...guideTarget('network', 'machine-policy')}>
            <Pencil aria-hidden="true" />{enabled ? 'Edit' : 'Edit and enable'}
          </Button>
          {enabled && <Button size="panel" variant="ghost" disabled={busy} onClick={() => void ask(
            'Pause ' + machine.name + '?', 'Stop checks, recovery and new work. Jait will request cancellation of running jobs.',
            'Pause machine', () => api.action('pause', machine))}><Pause aria-hidden="true" />Pause</Button>}
        </div>
      </header>
      {reason && <div role="status" className="rounded-lg border bg-muted/40 px-3 py-2">{!enabled ?
        'This machine is paused. Edit it to enable checks and approved work.' : reason}</div>}
      <section aria-label="Machine capacity">
        <dl className="machine-metrics grid gap-4 rounded-lg border bg-muted/20 p-4">
          {metrics.map(({ label, Icon, value, hint }) => <div key={label}>
            <dt className="flex items-center gap-1.5 text-xs text-muted-foreground"><Icon className="size-icon-sm shrink-0" aria-hidden="true" />{label}</dt>
            <dd className="mt-1 text-lg font-semibold tabular-nums">{value}</dd>
            <dd className="text-xs text-muted-foreground">{hint}</dd>
          </div>)}
        </dl>
        <div className="mt-2 flex flex-wrap justify-between gap-1 text-xs text-muted-foreground">
          <span>{health ? [platforms[health.platform], `Load ${(health.loadMilli / 1000).toFixed(2)}`, `${health.freePercent}% disk free`,
            health.reclaimed > 0 && `Cleared ${health.reclaimed} old job folder${health.reclaimed === 1 ? '' : 's'}`,
            health.strictLimits && policy.strictLimits && 'System limits available'].filter(Boolean).join(' · ') : 'No current resource sample'}</span>
          <span>{doctor.checkedAt ? `Checked ${when(doctor.checkedAt)}` : 'No checks yet'}</span>
        </div>
      </section>
      <section className="space-y-2">
        <div className="flex flex-wrap items-center justify-between gap-1">
          <h3 className="text-base font-semibold">Approved tasks</h3>
          <span className="text-xs text-muted-foreground">{policy.cpu} CPUs · {space(policy.memoryMib)} memory · {space(policy.diskMib)} disk per job</span>
        </div>
        <div className="rounded-lg border">
          {policy.tasks.length ? policy.tasks.map(t => <div key={t.name} className="flex flex-wrap items-center justify-between gap-2 border-b px-3 py-2.5 last:border-0">
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2"><Terminal aria-hidden="true" className="size-icon-sm text-muted-foreground" />
                <span className="font-medium">{t.name}</span>
                {t.desktop && <span className="text-xs text-muted-foreground">Private display</span>}
              </div>
              <code className="mt-0.5 block whitespace-pre-wrap text-xs text-muted-foreground">{t.command}</code>
            </div>
            <span className="text-xs text-muted-foreground">{Object.hasOwn(machine.taskIssues, t.name) ? machine.taskIssues[t.name] :
              t.requires.length ? t.requires.join(' · ') : 'Ready'}</span>
          </div>) : <p className="p-3 text-xs text-muted-foreground">Edit this machine to approve its first task.</p>}
        </div>
        <p className="text-xs text-muted-foreground">{policy.isolated ? 'Disposable Git checkout' : 'Shared checkout'} · <code>{config.directory}</code>
          {health?.revision && <> · <TooltipHint content={health.revision} contentClassName="break-all font-mono">
            <code tabIndex={0} aria-label={`Checkout revision ${health.revision}`}>{health.revision.slice(0, 10)}</code>
          </TooltipHint></>}</p>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <p className="text-xs text-muted-foreground">{policy.allowCommands ? 'One-off commands need your approval each time.' : 'One-off commands are disabled.'}</p>
          {data.projects.some(p => p.id === config.projectId) &&
            <Button type="button" size="panel" variant="outline" disabled={busy} onClick={reuse}>
              <Copy aria-hidden="true" />Reuse tasks and limits
            </Button>}
        </div>
      </section>
      <section>
        <h3 className="mb-1 text-base font-semibold">Recent jobs</h3>
        {!jobs.length && <p className="py-2 text-sm text-muted-foreground">No jobs yet. Ask an agent in this project to run an approved task.</p>}
        {jobs.map(job => <div key={job.id} className="flex flex-wrap items-center justify-between gap-2 border-b py-2.5 last:border-0">
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              {job.state === 'running' ? <Play aria-hidden="true" className="size-icon-sm" /> :
                job.state === 'succeeded' ? <CheckCircle2 aria-hidden="true" className="size-icon-sm text-emerald-700 dark:text-emerald-400" /> :
                <CircleAlert aria-hidden="true" className="size-icon-sm text-muted-foreground" />}
              <span className="font-medium">{job.task}</span>
              <span className="text-xs">{job.cancelRequested && job.state === 'running' ? 'Stopping' : outcomes[job.state]}</span>
            </div>
            {job.state === 'interrupted' && <p className="mt-1 text-xs text-muted-foreground">
              Check the machine before retrying. The final result is unknown. Capacity was reserved until {when(job.deadline)}.
            </p>}
            {job.state === 'blocked' && <p className="mt-1 text-xs text-muted-foreground">The task did not start. Check access, disk space and the checkout revision.</p>}
            {job.hasArtifacts && <p className="mt-1 text-xs text-muted-foreground">
              Saved on this machine in <code>.jait/artifacts/machine-results/{job.id}/</code>
            </p>}
            {job.state === 'running' && <div className="mt-1 flex flex-wrap gap-1">
              {job.desktop && !job.cancelRequested && <Button size="panel" variant="outline" onClick={() => setDisplay(job.id)}>
                <Eye aria-hidden="true" />Watch display</Button>}
              <Button size="panel" variant="ghost" disabled={busy || job.cancelRequested}
                onClick={() => void ask('Stop ' + job.task + '?', 'Work already performed on this machine may remain.', 'Stop job', () => api.cancel(job.id), true)}>
                Stop
              </Button>
            </div>}
          </div>
          <div className="flex flex-wrap items-center gap-2 text-xs tabular-nums text-muted-foreground">
            {!!job.revision && <code>{job.revision.slice(0, 9)}</code>}
            {job.finished && <span>{duration(Math.max(0, Math.round((job.finished - job.started) / 1000)))}</span>}
            <span>{when(job.started)}</span>
          </div>
        </div>)}
      </section>
      <section className="space-y-2 border-t pt-4">
        <h3 className="text-base font-semibold">Access and maintenance</h3>
        <p className="flex items-start gap-1.5 text-xs text-muted-foreground">
          <KeyRound aria-hidden="true" className="size-icon-sm shrink-0" />
          <span>
            {target.kind === 'ssh' ? !target.passwordLogin ? 'Gateway SSH key' :
              machine.hasLoginPassword ? 'SSH login saved' : 'Missing SSH password' : transport[machine.kind]}
            {' · '}{machine.hasAdminPassword ? 'Administrator password saved' :
              machine.usesAdminPassword ? 'Administrator password missing' : 'No administrator password saved'}
          </span>
        </p>
        {policy.service && <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="min-w-0">
            <p><code className="text-xs">{policy.service}</code> · {health?.serviceState || 'Unknown'}</p>
            <p className="text-xs text-muted-foreground">{!admin ? 'Monitoring only' : policy.autoRecover ? 'Automatic recovery enabled' : 'Manual recovery only'}
              {doctor.recovery && ' · ' + doctor.recovery}</p>
          </div>
          {admin && <Button size="panel" variant="outline" disabled={!canMaintain} onClick={() => void ask(
            'Restart service?', `Restart ${policy.service} on ${machine.name} with administrator access. This may interrupt other users.`,
            'Restart service', () => api.maintain(machine, { operation: 'restart', unit: policy.service! }))}>Restart</Button>}
        </div>}
        {admin && <details className="py-1">
          <summary className="cursor-pointer rounded py-2 text-sm font-medium [@media(pointer:coarse)]:min-h-11">Install software</summary>
          <p className="max-w-prose text-xs text-muted-foreground">For Debian or Ubuntu with apt and sudo. Each install needs your confirmation. Dependencies may also be installed.</p>
          <div className="mt-2 flex flex-wrap items-center gap-2">
            <SelectField aria-label="Software to install" className="w-48" value={profile} onValueChange={v => setProfile(v as MachineProfile)}
              options={Object.entries(packages).map(([value, p]) => ({ value, label: p.name }))} />
            <Button size="panel" variant="outline" disabled={!canMaintain} onClick={() => void ask(
              'Install software?', `Use administrator access on ${machine.name} to install ${packages[profile].list} and their dependencies from the configured apt sources.`,
              'Install packages', () => api.maintain(machine, { operation: 'prepare', profile }))}>Review install</Button>
          </div>
          <p className="mt-2 text-xs text-muted-foreground">{packages[profile].list}</p>
        </details>}
        {admin && !!reserved.jobs && <p className="text-xs text-muted-foreground">Maintenance is available after all job reservations end.</p>}
        {!admin && <p className="text-xs text-muted-foreground">Maintenance is unavailable on this connection.</p>}
        <Button size="panel" variant="ghost" className="text-destructive" disabled={busy}
          onClick={() => void ask('Forget ' + machine.name + '?',
            'Cancel active work and delete this enrollment and its saved passwords. Other projects, original SSH credentials, node pairing and project files stay in place.',
            'Forget machine', () => api.action('forget', machine), true)}>
          <Trash2 aria-hidden="true" />Forget machine
        </Button>
      </section>
      {watching && <JobDisplay api={api} job={watching} onClose={() => setDisplay('')} />}
    </div>
  </article>
}
