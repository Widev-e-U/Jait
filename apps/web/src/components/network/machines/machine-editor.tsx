import { useId, useRef, useState, type FormEvent } from 'react'
import { Plus, X } from 'lucide-react'
import type {
  MachineConfig, MachineEndpoint, MachineEnrollment, MachineOverview, MachinePolicy,
  MachineSshAccount, MachineTask, ManagedMachine,
} from '@jait/shared'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { SelectField } from '@/components/ui/select'
import type { TopologyResponse } from '@/lib/network-topology'
import { MachineChoice, MachineSwitch, type Choice } from './machine-fields'

type Ssh = Extract<MachineEndpoint, { kind: 'ssh' }>
const blankSsh: Ssh = { kind: 'ssh', host: '', port: 22, username: '', hostKey: '', windows: false, passwordLogin: false }
const policyDefaults: MachinePolicy = {
  enabled: false, slots: 1, cpu: 2, memoryMib: 2048, diskMib: 4096,
  reserveCpu: 1, reserveMemoryMib: 1024, reserveDiskMib: 4096, timeoutSeconds: 1800,
  isolated: true, strictLimits: false, allowCommands: false, tasks: [], service: null, autoRecover: false,
}

// A new worker starts paused with a disposable checkout. A task list is
// portable within a project. Its connection and administration grants are not.
function startingPolicy(source?: MachinePolicy): MachinePolicy {
  if (!source) return policyDefaults
  const { slots, cpu, memoryMib, diskMib, reserveCpu, reserveMemoryMib, reserveDiskMib,
    timeoutSeconds, strictLimits, tasks } = source
  return {
    ...policyDefaults, slots, cpu, memoryMib, diskMib, reserveCpu, reserveMemoryMib,
    reserveDiskMib, timeoutSeconds, strictLimits,
    tasks: tasks.map(({ name, command, requires, desktop }) => ({ name, command, requires: [...requires], desktop })),
  }
}

function accountName(account: MachineSshAccount) {
  return `${account.username}@${account.host}:${account.port}`
}

function choices(data: MachineOverview, hosts: TopologyResponse['hosts']) {
  const available: Choice[] = data.nodes.map(node => ({
    value: 'node/' + node.nodeId, label: node.name || node.nodeId,
    hint: [node.platform, node.nodeId, !node.terminalGranted ? 'Allow terminal access first' :
      node.online ? 'Connected node' : 'Connect this node first'].filter(Boolean).join(' · '),
    disabled: !node.terminalGranted || !node.online || !node.connectionId,
  }))
  if (data.gatewayOwner && data.sshSupported) {
    available.push({ value: 'ssh', label: 'New SSH connection', hint: 'Use a verified host public key' })
    data.sshAccounts.forEach((a, i) => {
      if (a.username.toLowerCase() !== 'root') {
        available.push({ value: 'account/' + i, label: accountName(a), hint: 'Saved SSH account' })
      }
    })
    hosts?.forEach((host, i) => {
      if (host.sshVerifiedAt || host.sshReachable || host.openPorts?.includes(22)) {
        available.push({ value: 'host/' + i, label: host.name || host.ip,
          hint: `${host.ip}:${host.sshPort || 22} · Network observation only` })
      }
    })
  }
  if (data.gatewayOwner) available.push({ value: 'gateway', label: 'This gateway', hint: data.gatewayPlatform })
  return available
}

function NumberInput({ label, value, min, max, onChange }: {
  label: string; value: number; min: number; max: number; onChange: (value: number) => void
}) {
  return <label className="grid min-w-0 content-end gap-1 text-sm">
    {label}
    <Input type="number" step={1} required min={min} max={max} inputMode="numeric"
      value={Number.isFinite(value) ? value : ''} onChange={event => onChange(event.target.valueAsNumber)} />
  </label>
}

function Budgets({ policy, update }: { policy: MachinePolicy; update: (next: Partial<MachinePolicy>) => void }) {
  return <section className="space-y-3">
    <h3 className="font-semibold">Capacity</h3>
    <div className="machine-form-grid">
      <NumberInput label="Concurrent jobs" min={1} max={32} value={policy.slots} onChange={slots => update({ slots })} />
      <NumberInput label="Time limit (seconds)" min={5} max={86400} value={policy.timeoutSeconds}
        onChange={timeoutSeconds => update({ timeoutSeconds })} />
    </div>
    <p className="text-xs text-muted-foreground">Jait checks available resources before each job. Keep enough free for other services. Memory and disk use mebibytes (MiB).</p>
    <div className="machine-form-grid">
      <NumberInput label="CPUs per job" min={1} max={1024} value={policy.cpu} onChange={cpu => update({ cpu })} />
      <NumberInput label="Keep CPUs free" min={0} max={1024} value={policy.reserveCpu} onChange={reserveCpu => update({ reserveCpu })} />
      <NumberInput label="Memory per job (MiB)" min={64} max={16777216} value={policy.memoryMib} onChange={memoryMib => update({ memoryMib })} />
      <NumberInput label="Keep memory free (MiB)" min={0} max={16777216} value={policy.reserveMemoryMib}
        onChange={reserveMemoryMib => update({ reserveMemoryMib })} />
      <NumberInput label="Disk per job (MiB)" min={1} max={1073741824} value={policy.diskMib} onChange={diskMib => update({ diskMib })} />
      <NumberInput label="Keep disk free (MiB)" min={0} max={1073741824} value={policy.reserveDiskMib}
        onChange={reserveDiskMib => update({ reserveDiskMib })} />
    </div>
  </section>
}

function Tasks({ policy, update, linux, tools }: {
  policy: MachinePolicy; update: (next: Partial<MachinePolicy>) => void; linux: boolean; tools: string[]
}) {
  const id = useId()
  const { tasks } = policy
  const edit = (index: number, patch: Partial<MachineTask>) =>
    update({ tasks: tasks.map((task, i) => i === index ? { ...task, ...patch } : task) })
  return <section className="space-y-3">
    <div className="flex flex-wrap items-center justify-between gap-2">
      <h3 className="font-semibold">Approved tasks</h3>
      <Button type="button" size="panel" variant="outline" disabled={tasks.length >= 24}
        onClick={() => update({ tasks: [...tasks, { name: '', command: '', requires: [], desktop: false }] })}>
        <Plus aria-hidden="true" />Add task
      </Button>
    </div>
    <p className="text-xs text-muted-foreground">Agents can request these exact commands by name. Use trusted code and keep passwords out of commands. Matching names let Jait choose a machine.</p>
    {tasks.map((task, i) => <fieldset key={i} className="min-w-0 space-y-2 rounded-lg border bg-background p-3">
      <legend className="sr-only">Task {i + 1}</legend>
      <div className="flex items-center gap-2">
        <Input aria-label={`Task name ${i + 1}`} required value={task.name} placeholder="Task name, e.g. test"
          maxLength={48} pattern="[a-zA-Z0-9][a-zA-Z0-9._\-]*" onChange={e => edit(i, { name: e.target.value })} />
        <Button type="button" size="panel-icon" variant="ghost" aria-label={`Remove task ${i + 1}`}
          onClick={() => update({ tasks: tasks.filter((_, n) => n !== i) })}><X aria-hidden="true" /></Button>
      </div>
      <Input aria-label={`Command ${i + 1}`} required maxLength={4096} autoComplete="off" spellCheck={false}
        className="font-mono text-xs" placeholder="cargo test --locked" value={task.command}
        onChange={e => edit(i, { command: e.target.value })} />
      <details>
        <summary className="min-h-8 cursor-pointer content-center text-xs">Required tools · {task.requires.join(', ') || 'None selected'}</summary>
        <div className="grid grid-cols-[repeat(auto-fit,minmax(min(8rem,100%),1fr))] gap-x-2">
          {tools.map(tool => <label key={tool} className="flex min-h-9 items-center gap-2 text-xs [@media(pointer:coarse)]:min-h-11">
            <input id={`${id}-${i}-${tool}`} type="checkbox" className="size-4 accent-primary" checked={task.requires.includes(tool)}
              onChange={e => edit(i, { requires: e.target.checked ? [...task.requires, tool] : task.requires.filter(t => t !== tool) })} />
            {tool}
          </label>)}
        </div>
      </details>
      {(linux || task.desktop) && <MachineSwitch title="Private display" checked={task.desktop} onChange={desktop => edit(i, { desktop })}>
        Run with Xvfb on Linux. Only this job’s virtual screen is available to watch.
      </MachineSwitch>}
    </fieldset>)}
    <MachineSwitch title="Use a disposable Git checkout" checked={policy.isolated} onChange={isolated => update({ isolated })}>
      {policy.isolated ? 'Each job starts at the machine’s current commit. Uncommitted files stay behind.' :
        'Jobs share this machine’s checkout. Their changes can affect other work and will remain afterward.'}
    </MachineSwitch>
    <MachineSwitch title="Allow one-off requests" checked={policy.allowCommands} onChange={allowCommands => update({ allowCommands })}>
      You must approve each command separately.
    </MachineSwitch>
  </section>
}

interface Props {
  data: MachineOverview
  machine?: ManagedMachine
  template?: ManagedMachine
  hosts: TopologyResponse['hosts']
  onSave: (value: MachineEnrollment) => Promise<void>
  onClose: () => void
}

export function MachineEditor({ data, machine, template, hosts, onSave, onClose }: Props) {
  // A refresh behind the form must not silently change a selection or the version being edited.
  const [inventory] = useState({ data, hosts })
  const info = inventory.data
  const [config, setConfig] = useState<MachineConfig>(() => machine?.config ?? {
    name: '', directory: '', projectId: template?.config.projectId ?? (info.projects.length === 1 ? info.projects[0].id : ''),
    target: blankSsh, policy: startingPolicy(template?.config.policy),
  })
  const [selection, setSelection] = useState('')
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const [copyLogin, setCopyLogin] = useState(false)
  const [clearAdmin, setClearAdmin] = useState(false)
  const login = useRef<HTMLInputElement>(null)
  const admin = useRef<HTMLInputElement>(null)
  const [trigger] = useState(() => document.activeElement)
  const formId = useId()
  const { target, policy } = config
  const update = (patch: Partial<MachinePolicy>) => setConfig(c => ({ ...c, policy: { ...c.policy, ...patch } }))
  const options = choices(info, inventory.hosts)
  const project = info.projects.find(p => p.id === config.projectId)
  const node = target.kind === 'node' ? info.nodes.find(n => n.nodeId === target.nodeId) : undefined
  const chosen = Boolean(machine || selection)
  const currentNode = target.kind === 'node' ? data.nodes.find(n => n.nodeId === target.nodeId) : undefined
  const source = machine ?? template
  const stale = source && data.machines.find(m => m.id === source.id)?.version !== source.version
    ? 'This enrollment changed. Close the editor and review the current settings.'
    : target.kind === 'node' && (!node?.connectionId || !currentNode?.online || !currentNode.terminalGranted
       || node.connectionId !== currentNode.connectionId || node.privateAdmin !== currentNode.privateAdmin)
      ? 'The paired connection changed. Close the editor and select the node again.'
      : project && !data.projects.some(p => p.id === project.id && p.root === project.root)
        ? 'The project changed. Close the editor and choose a project again.' : ''
  const isLinux = chosen && (target.kind === 'ssh' ? !target.windows && machine?.doctor.health?.platform !== 'macos' :
    target.kind === 'gateway' ? info.gatewayPlatform === 'linux' : node?.platform === 'linux')
  const incompatible = chosen && !isLinux && (policy.strictLimits || policy.tasks.some(task => task.desktop))
    ? 'Private displays and hard limits need Linux. Turn them off or choose a Linux connection.' : ''
  const canAdmin = isLinux && (target.kind === 'node' ? node?.online && node.terminalGranted && node.privateAdmin : info.gatewayOwner)
  const savedLogin = target.kind === 'ssh' && target.passwordLogin && info.sshAccounts.some(a =>
    a.host === target.host && a.port === target.port && a.username === target.username)
  // Remount private inputs even when two options resolve to the same host.
  const binding = stale || JSON.stringify([config.projectId, selection, target])

  function selectProject(projectId: string) {
    if (source || projectId === config.projectId) return
    setCopyLogin(false)
    setError('')
    setConfig({
      ...config, projectId,
      directory: target.kind === 'gateway' ? info.projects.find(p => p.id === projectId)?.root || '' :
        config.projectId ? '' : config.directory,
      policy: startingPolicy(config.projectId ? undefined : policy),
    })
  }

  function selectTarget(value: string) {
    if (machine || value === selection) return
    const index = Number(value.slice(value.indexOf('/') + 1))
    let next: MachineEndpoint
    if (value === 'gateway') next = { kind: 'gateway' }
    else if (value.startsWith('node/')) next = { kind: 'node', nodeId: value.slice(5) }
    else if (value.startsWith('account/')) next = { ...blankSsh, ...info.sshAccounts[index], passwordLogin: true }
    else if (value.startsWith('host/')) {
      const host = inventory.hosts![index]
      next = { ...blankSsh, host: host.ip, port: host.sshPort || 22 }
    } else next = blankSsh
    setSelection(value)
    setCopyLogin(false)
    setError('')
    setConfig({ ...config, target: next, directory: next.kind === 'gateway' ? project?.root || '' : '',
      policy: startingPolicy(policy) })
  }

  function editSsh(next: Partial<Ssh>) {
    if (target.kind !== 'ssh') return
    if (Object.entries(next).every(([key, value]) => target[key as keyof Ssh] === value)) return
    setCopyLogin(false)
    setError('')
    setConfig({ ...config, target: { ...target, ...next }, policy: startingPolicy(policy) })
  }

  async function submit(event: FormEvent) {
    event.preventDefault()
    if (!chosen || !project || saving || stale || incompatible) return
    if (new Set(policy.tasks.map(t => t.name)).size !== policy.tasks.length) {
      setError('Use a different name for each task.')
      return
    }
    const input: MachineEnrollment = {
      ...(machine && { id: machine.id, version: machine.version }),
      config: {
        ...config, name: config.name.trim(), directory: config.directory.trim(),
        policy: isLinux ? { ...policy, service: policy.service?.trim() || null } :
          { ...policy, service: null, autoRecover: false, strictLimits: false,
            tasks: policy.tasks.map(t => ({ ...t, desktop: false })) },
      },
    }
    if (target.kind === 'node' && node?.connectionId) input.connectionId = node.connectionId
    if (target.kind === 'ssh' && target.passwordLogin) {
      if (savedLogin && copyLogin) input.useSavedLogin = true
      else if (login.current?.value) input.loginPassword = login.current.value
    }
    if (clearAdmin) input.clearAdmin = true
    else if (canAdmin && admin.current?.value) input.adminPassword = admin.current.value
    setSaving(true)
    setError('')
    try {
      await onSave(input)
    } catch (reason) {
      const message = reason instanceof Error ? reason.message : 'Could not save this machine. Check the connection and refresh.'
      setError(input.loginPassword || input.adminPassword ? message + ' Re-enter passwords before saving again.' : message)
      setSaving(false)
    } finally {
      if (login.current) login.current.value = ''
      if (admin.current) admin.current.value = ''
    }
  }

  return <Dialog open onOpenChange={open => { if (!open && !saving) onClose() }}>
    <DialogContent className="flex max-h-[92dvh] w-[calc(100vw-1rem)] max-w-2xl flex-col gap-0 overflow-hidden rounded-xl p-0"
      onCloseAutoFocus={e => { if (trigger instanceof HTMLElement && trigger.isConnected) { e.preventDefault(); trigger.focus() } }}
      onInteractOutside={event => event.preventDefault()} showCloseButton={!saving}>
      <DialogHeader className="shrink-0 border-b p-4 text-left">
        <DialogTitle>{machine ? 'Edit machine' : 'Add machine'}</DialogTitle>
        <DialogDescription className="[overflow-wrap:anywhere]">{template
          ? <>Review the tasks and limits from {template.name}. The new machine starts paused with a disposable checkout. Choose its connection and permissions separately.</>
          : 'Choose what agents may run for one project.'}</DialogDescription>
      </DialogHeader>
      <form id={formId} autoComplete="off" onSubmit={submit} className="min-h-0 overflow-y-auto p-4 text-sm">
        <fieldset disabled={saving || !!stale} className="min-w-0 space-y-5 divide-y [&>section+section]:pt-5">
          <section className="space-y-3">
            <label className="grid gap-1 font-medium">Machine name
              <Input required maxLength={96} value={config.name} placeholder="Build server"
                onChange={e => setConfig({ ...config, name: e.target.value })} />
            </label>
            <MachineChoice label="Project" value={config.projectId} disabled={Boolean(source)}
              placeholder={info.projects.length ? 'Choose a project' : 'Create a local workspace first'}
              options={info.projects.map(p => ({ value: p.id, label: p.title || p.root, hint: p.root }))}
              onChange={selectProject} />
            {!source && project && info.projects.length > 1 && <p className="text-xs text-muted-foreground">
              Choosing another project clears this draft’s checkout, tasks, limits and access settings.
            </p>}
            {machine ? <p className="text-xs text-muted-foreground [overflow-wrap:anywhere]">
              {target.kind === 'ssh' ? accountName(target) : target.kind === 'node' ? 'Paired node · ' + target.nodeId : 'This gateway'}.
              {' '}Use a new enrollment to change the connection, project or checkout.
            </p> : <MachineChoice label="Connection" value={selection} options={options} onChange={selectTarget}
              placeholder={options.length ? 'Choose a node or SSH host' : 'Pair a node and allow terminal access first'} />}
            {!machine && chosen && <p className="text-xs text-muted-foreground">
              Changing the connection clears passwords and permissions. Review the tasks and limits before enabling work.
            </p>}
            {chosen && target.kind === 'ssh' && <div className="space-y-3 rounded-lg border p-3">
              <div className="machine-form-grid">
                <label className="grid gap-1">Host
                  <Input required readOnly={!!machine} value={target.host} autoCapitalize="none" maxLength={253}
                    placeholder="Host name or IP" onChange={e => editSsh({ host: e.target.value.trim() })} />
                </label>
                {machine ? <label className="grid gap-1">SSH port<Input readOnly value={target.port} /></label> :
                  <NumberInput label="SSH port" value={target.port} min={1} max={65535} onChange={port => editSsh({ port })} />}
                <label className="grid gap-1">SSH user
                  <Input required readOnly={!!machine} value={target.username} autoCapitalize="none" maxLength={64}
                    placeholder="Non-root user" onChange={e => editSsh({ username: e.target.value.trim() })} />
                </label>
                <label className="grid gap-1">Login method
                  <SelectField aria-label="Login method" disabled={!!machine} value={target.passwordLogin ? 'password' : 'key'}
                    options={[{ value: 'key', label: 'Gateway SSH key' }, { value: 'password', label: 'Password' }]}
                    onValueChange={v => editSsh({ passwordLogin: v === 'password' })} />
                </label>
              </div>
              <label className="grid gap-1">Verified host public key
                <Input required spellCheck={false} readOnly={!!machine} className="font-mono text-xs"
                  value={target.hostKey} placeholder="ssh-ed25519 AAAA…" maxLength={4128}
                  onChange={e => editSsh({ hostKey: e.target.value.trimStart() })} onBlur={() => editSsh({ hostKey: target.hostKey.trim().split(/\s+/).slice(0, 2).join(' ') })} />
              </label>
              <p className="text-xs text-muted-foreground">Verify the server’s public host key on a trusted console. Paste the type and base64 value only. Never enter a private key.</p>
              <MachineSwitch title="Windows SSH host" disabled={!!machine} checked={target.windows}
                onChange={windows => editSsh({ windows })} />
              {savedLogin && <MachineSwitch title="Copy saved SSH password" checked={copyLogin} onChange={setCopyLogin}>
                This enrollment keeps its own encrypted copy. Forget the machine to delete that copy.
              </MachineSwitch>}
              {target.passwordLogin && !copyLogin && <label key={binding} className="grid gap-1">SSH password
                <Input ref={login} type="password" autoComplete="new-password" maxLength={1024} required={!machine?.hasLoginPassword}
                  placeholder={machine?.hasLoginPassword ? 'Leave blank to keep saved password' : 'Saved for this connection'} />
              </label>}
            </div>}
            {chosen && <label className="grid gap-1 font-medium">Checkout folder on this machine
              <Input required readOnly={!!machine || target.kind === 'gateway'} autoCapitalize="none" maxLength={2048}
                value={config.directory} placeholder={target.kind === 'ssh' && target.windows ? 'C:\\work\\repo' : '/srv/project'}
                onChange={e => setConfig({ ...config, directory: e.target.value })} />
            </label>}
            <p className="text-xs text-muted-foreground">Use an existing project folder, Python 3 and a dedicated account without root access. Files are not synced between machines.</p>
          </section>
          <Tasks policy={policy} update={update} linux={isLinux} tools={info.tools} />
          <Budgets policy={policy} update={update} />
          {(isLinux || policy.strictLimits) && <section className="space-y-3">
            <h3 className="font-semibold">Linux controls</h3>
            <MachineSwitch title="Require hard CPU and memory limits" checked={policy.strictLimits}
              onChange={strictLimits => update({ strictLimits })}>
              Jobs need a systemd user session with resource controls. Without this option, budgets guide placement.
            </MachineSwitch>
            {isLinux && <><label className="grid gap-1">Protected service (optional)
              <Input value={policy.service || ''} maxLength={108} placeholder="worker.service" autoCapitalize="none"
                onChange={e => update({ service: e.target.value || null, autoRecover: false })} />
            </label>
            <p className="text-xs text-muted-foreground">Jait holds new jobs while this service is down.</p>
            {policy.service && <MachineSwitch title="Restart a failed service" checked={policy.autoRecover}
              disabled={!canAdmin && !policy.autoRecover} onChange={autoRecover => update({ autoRecover })}>
              Allow up to two automatic restarts, at least ten minutes apart, across projects using this service on this machine. Jait leaves intentionally stopped services alone.
            </MachineSwitch>}
            {machine?.usesAdminPassword && <MachineSwitch title="Remove administrator password" checked={clearAdmin}
              onChange={setClearAdmin}>Future maintenance will require a matching passwordless sudo rule.</MachineSwitch>}
            {canAdmin && !clearAdmin && <label key={binding} className="grid gap-1">Administrator password (optional)
              <Input ref={admin} type="password" autoComplete="new-password" maxLength={1024}
                placeholder={machine?.hasAdminPassword ? 'Leave blank to keep saved password' : 'Password for sudo on this machine'} />
            </label>}
            <p className="text-xs text-muted-foreground">{canAdmin ?
              'Jait encrypts this password for the selected machine. Only service recovery and package installs you confirm can use it. Tasks receive no password.' :
              'Maintenance requires a compatible Linux node with an encrypted connection.'}</p></>}
          </section>}
          <section>
            <MachineSwitch title="Enable this machine" checked={policy.enabled} onChange={enabled => update({ enabled })}>
              {policy.enabled ? 'Saving starts periodic health checks and allows approved work.' : 'While paused, Jait skips health checks, work and recovery.'}
            </MachineSwitch>
            {!!machine?.reserved.jobs && <p className="mt-2 text-xs">Saving changes stops current jobs. Check their outcomes before rerunning them.</p>}
          </section>
        </fieldset>
      </form>
      <div className="shrink-0 space-y-2 border-t p-3">
        {(stale || incompatible || error) && <p role="alert" className="text-sm text-destructive [overflow-wrap:anywhere]">{stale || incompatible || error}</p>}
        <div className="flex flex-wrap justify-end gap-2">
          <Button type="button" size="panel" variant="ghost" disabled={saving} onClick={onClose}>Cancel</Button>
          <Button type="submit" form={formId} size="panel" disabled={!chosen || !project || saving || !!stale || !!incompatible}>
            {saving ? 'Saving…' : policy.enabled ? 'Save and enable' : 'Save paused'}
          </Button>
        </div>
      </div>
    </DialogContent>
  </Dialog>
}
