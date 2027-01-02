import path from 'node:path'
import { expect, test, type Page } from '@playwright/test'
import type { MachineEnrollment, MachineOverview, ManagedMachine } from '../../packages/shared/src/agent-machines'

test.setTimeout(100_000)
const shot = (name: string) => path.resolve(__dirname, '../../.jait/shots/', name + '.png')
const account = { username: 'builder', host: 'build.example', port: 2222 }
const sample = Date.parse('2026-12-30T14:46:00Z')
const revision = '9a56d328d112211ca28909aef4c20cd6712f1741'

function machine(): ManagedMachine {
  return {
    id: 'm1', name: 'Build studio', kind: 'node', version: 'v1', enabled: true, reason: null,
    config: {
      name: 'Build studio', projectId: 'project', directory: '/srv/work/atlas', target: { kind: 'node', nodeId: 'node1' },
      policy: {
        enabled: true, slots: 3, cpu: 3, memoryMib: 4096, diskMib: 8192, timeoutSeconds: 1800,
        reserveCpu: 2, reserveMemoryMib: 4096, reserveDiskMib: 20480, strictLimits: false, isolated: true,
        service: 'runner.service', autoRecover: true, allowCommands: false,
        tasks: [
          { name: 'build', command: 'cargo build --locked', requires: ['cargo', 'rustc'], desktop: false },
          { name: 'browser-tests', command: 'bun run test:ui', requires: ['bun', 'chromium'], desktop: true },
        ],
      },
    },
    slots: 3, reserved: { jobs: 1, cpu: 3, memoryMib: 4096, diskMib: 8192 },
    tasks: ['build', 'browser-tests'], taskIssues: {}, allowCommands: false,
    hasLoginPassword: false, hasAdminPassword: true, usesAdminPassword: true,
    doctor: {
      checkedAt: sample, issue: null, failures: 0, lastRestart: 0, restartAttempts: 0, recovery: null,
      health: { platform: 'linux', cpu: 16, loadMilli: 2350, memoryMib: 24576, diskMib: 195584, diskTotalMib: 270336, freePercent: 72,
        revision, tools: ['cargo', 'rustc', 'bun', 'chromium', 'git', 'xauth', 'xvfb-run'], serviceState: 'active', strictLimits: true, reclaimed: 0 },
    },
  }
}

function inventory(): MachineOverview {
  const build = machine()
  const backup = machine()
  backup.id = 'm2'
  backup.name = backup.config.name = 'Storage server'
  backup.kind = 'ssh'
  backup.config.target = { kind: 'ssh', ...account, hostKey: 'ssh-ed25519 sample', passwordLogin: true, windows: false }
  backup.reason = 'Disk reserve reached'
  backup.hasLoginPassword = true
  backup.reserved = { jobs: 0, cpu: 0, memoryMib: 0, diskMib: 0 }
  backup.doctor.health!.diskMib = 4096
  backup.doctor.health!.diskTotalMib = 57344
  backup.doctor.health!.freePercent = 7
  const idle = machine()
  idle.id = 'm3'
  idle.kind = 'gateway'
  idle.config.target = { kind: 'gateway' }
  idle.name = idle.config.name = 'Workspace'
  idle.enabled = idle.config.policy.enabled = false
  idle.reason = 'Paused'
  idle.doctor.health = null
  idle.doctor.checkedAt = 0
  idle.reserved = backup.reserved
  return {
    machines: [build, backup, idle], gatewayOwner: true, gatewayPlatform: 'linux', sshSupported: true,
    projects: [{ id: 'project', title: 'Atlas', root: '/srv/work/atlas' }],
    nodes: [
      { nodeId: 'node1', name: 'Studio', platform: 'linux', connectionId: 'first-connection', terminalGranted: true, online: true, privateAdmin: true },
      { nodeId: 'node2', name: 'Travel', platform: 'linux', connectionId: 'second-connection', terminalGranted: false, online: true, privateAdmin: false },
    ],
    tools: build.doctor.health!.tools, sshAccounts: [account],
    jobs: [
      { id: 'browser', machineId: 'm1', task: 'browser-tests', state: 'running', started: sample - 65_000,
        finished: null, exitCode: null, desktop: true, revision, cancelRequested: false, deadline: sample + 1_800_000 },
      { id: 'build', machineId: 'm1', task: 'build', state: 'succeeded', started: sample - 340_000,
        finished: sample - 233_000, hasArtifacts: true, exitCode: 0, desktop: false, revision, cancelRequested: false, deadline: sample + 500_000 },
    ],
  }
}

async function open(page: Page, data: MachineOverview, options: { offline?: boolean; rejectSave?: boolean } = {}) {
  const actions: Record<string, unknown>[] = []
  const saves: MachineEnrollment[] = []
  await page.route('**/api/network/topology', route => route.fulfill({ json: {
    gateway: { id: 'gateway', type: 'gateway', name: 'Workspace', ip: '192.0.2.3', online: true, platform: 'linux', version: 'fixture' },
    hosts: [{ id: 'h1', type: 'host', name: 'Spare PC', ip: '192.0.2.25', sshReachable: true, online: null }],
    devices: [], meshNodes: [],
  } }))
  await page.route('**/api/machines**', async route => {
    const req = route.request()
    expect(req.headers().authorization).toBe('Bearer fixture')
    if (options.offline) return route.fulfill({ status: 503, json: { error: 'Offline' } })
    if (req.method() === 'GET') return route.fulfill({ json: data })
    const body = req.postDataJSON()
    if (!req.url().endsWith('/actions')) {
      saves.push(body)
      if (options.rejectSave) return route.fulfill({ status: 409, json: { error: 'Machine changed. Refresh first.' } })
      const created = machine()
      created.enabled = body.config.policy.enabled
      created.reason = created.enabled ? 'Health check required' : 'Paused'
      created.tasks = body.config.policy.tasks.map((task: { name: string }) => task.name)
      created.doctor.health = null
      created.doctor.checkedAt = 0
      created.reserved = { jobs: 0, cpu: 0, memoryMib: 0, diskMib: 0 }
      const prior = data.machines.find(m => m.id === body.id)
      created.hasAdminPassword = !body.clearAdmin && !!(body.adminPassword || prior?.hasAdminPassword)
      created.usesAdminPassword = !body.clearAdmin && !!(body.adminPassword || prior?.usesAdminPassword)
      created.hasLoginPassword = !!(body.loginPassword || body.useSavedLogin || prior?.hasLoginPassword)
      created.version = 'v2'
      created.name = body.config.name
      created.config = body.config
      created.kind = body.config.target.kind
      created.id = body.id || 'new'
      data.machines = [created, ...data.machines.filter(m => m.id !== created.id)]
      return route.fulfill({ json: { ok: true, id: created.id, version: 'v2' } })
    }
    actions.push(body)
    if (body.action === 'cancel') data.jobs[0].cancelRequested = true
    if (body.action === 'frame') return route.fulfill({ json: { png: 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=' } })
    if (body.action === 'pause') {
      const row = data.machines.find(m => m.id === body.id && m.version === body.version)
      if (!row) return route.fulfill({ status: 409, json: { error: 'Machine changed.' } })
      row.enabled = row.config.policy.enabled = false
      row.reason = 'Paused'
      row.version = 'paused'
    }
    if (body.action === 'forget') data.machines = data.machines.filter(m => m.id !== body.id)
    return route.fulfill({ json: { ok: true } })
  })
  await page.goto('/src/e2e-fixtures/network-resources.html')
  await page.getByRole('button', { name: 'Agent machines' }).click()
  return { actions, saves }
}

async function reflow(page: Page) {
  expect(await page.locator('.machine-workspace, .machine-detail, [role=dialog], form').evaluateAll(elements =>
    elements.filter(el => el.clientWidth && el.scrollWidth > el.clientWidth + 2).map(el => el.tagName + '.' + el.className))).toEqual([])
}

test('health, tasks, private display and owner-only confirmations', async ({ page }) => {
  await page.setViewportSize({ width: 1240, height: 1000 })
  const { actions } = await open(page, inventory())
  await expect(page.getByRole('heading', { name: 'Build studio' })).toBeVisible()
  await expect(page.getByText('cargo build --locked')).toBeVisible()
  await expect(page.getByText('30 min limit')).toBeVisible()
  await expect(page.getByText('.jait/artifacts/machine-results/build/')).toBeVisible()
  await reflow(page)
  expect(actions).toEqual([])
  await page.screenshot({ animations: 'disabled', path: shot('agent-machines') })
  await page.getByRole('button', { name: 'Watch display' }).click()
  await expect(page.getByRole('img', { name: 'Virtual display for browser-tests' })).toBeVisible()
  expect(actions[0]).toEqual({ action: 'frame', id: 'm1', jobId: 'browser' })
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Stop', exact: true }).click()
  await page.getByRole('button', { name: 'Stop job' }).click()
  await expect(page.getByText('Stopping')).toBeVisible()
  expect(actions.at(-1)).toEqual({ action: 'cancel', jobId: 'browser' })
  await page.getByRole('button', { name: 'Storage server · Atlas' }).click()
  await expect(page.getByText('Disk reserve reached', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Restart', exact: true }).click()
  await page.getByRole('button', { name: 'Cancel' }).click()
  expect(actions.some(a => a.action === 'maintain')).toBe(false)
  await page.getByText('Install software', { exact: true }).click()
  await page.getByRole('button', { name: 'Review install' }).click()
  await expect(page.getByText(/and their dependencies/)).toBeVisible()
  await page.getByRole('button', { name: 'Install packages' }).click()
  await expect.poll(() => actions.at(-1)).toEqual({ action: 'maintain', id: 'm2', version: 'v1',
    maintenance: { operation: 'prepare', profile: 'basics' }, confirm: true })
  await page.getByRole('button', { name: 'Forget machine' }).click()
  await page.getByRole('button', { name: 'Forget machine' }).last().click()
  await expect(page.getByRole('button', { name: 'Storage server · Atlas' })).toHaveCount(0)
  await page.getByRole('button', { name: 'Back to network' }).click()
  await expect(page.getByRole('button', { name: 'Inspect resource' })).toBeVisible()
})

for (const width of [390, 320]) {
  test(`agent machine selection, keyboard enrollment and reflow at ${width}px`, async ({ browser }) => {
    const page = await browser.newPage({ viewport: { width, height: 844 }, hasTouch: true, reducedMotion: 'reduce' })
    const { saves, actions } = await open(page, inventory())
    await page.evaluate(() => document.documentElement.classList.add('dark'))
    const row = page.getByRole('button', { name: 'Build studio · Atlas' })
    await expect(row).toBeVisible()
    await row.tap()
    await expect(page.getByRole('heading', { name: 'Build studio' })).toBeVisible()
    await reflow(page)
    await page.screenshot({ animations: 'disabled', path: shot('agent-machine-' + width) })
    await page.getByRole('button', { name: 'All machines' }).tap()
    await page.getByRole('button', { name: 'Add machine' }).tap()
    const editor = page.getByRole('dialog', { name: 'Add machine' })
    await editor.getByLabel('Machine name').fill('Extra build worker')
    await editor.getByRole('button', { name: 'Connection' }).click()
    await expect(page.getByRole('option', { name: /Travel/ })).toBeDisabled()
    const find = page.getByRole('combobox', { name: 'Find connection' })
    await find.fill('builder@build')
    await find.press('Enter')
    await editor.getByLabel('Verified host public key').fill('ssh-ed25519 AAAtest')
    await editor.getByLabel('Checkout folder on this machine').fill('/srv/repo')
    await editor.getByRole('button', { name: 'Add task' }).click()
    await editor.getByLabel('Task name 1').fill('test')
    await editor.getByLabel('Command 1').fill('cargo test --locked')
    await editor.getByRole('switch', { name: 'Enable this machine' }).click()
    await editor.getByRole('switch', { name: 'Copy saved SSH password' }).click()
    await reflow(page)
    await editor.getByLabel('Administrator password (optional)').fill('test-only-value')
    await expect(editor.locator('input[type=password]')).toHaveCount(1)
    await editor.getByRole('button', { name: 'Save and enable' }).click()
    await expect(editor).toHaveCount(0)
    expect(saves).toHaveLength(1)
    expect(saves[0]).toMatchObject({
      useSavedLogin: true, adminPassword: 'test-only-value',
      config: { directory: '/srv/repo', projectId: 'project', target: { ...account, kind: 'ssh' },
        policy: { enabled: true, autoRecover: false, tasks: [{ name: 'test', command: 'cargo test --locked' }] } },
    })
    expect(actions).toEqual([])
    await expect(page.getByRole('heading', { name: 'Extra build worker' })).toBeVisible()
    await expect(page.locator('body')).not.toContainText('test-only-value')
    await page.close()
  })
}

test('empty inventory, connection failure, edited pairing and keyboard navigation', async ({ page }) => {
  const data = inventory()
  data.machines = []
  const options = { offline: true }
  const { saves } = await open(page, data, options)
  await expect(page.getByRole('alert')).toContainText('Could not refresh')
  options.offline = false
  await page.getByRole('button', { name: 'Refresh machines' }).click()
  await expect(page.getByText('Choose where agents can work')).toBeVisible()
  await page.getByRole('button', { name: 'Add machine' }).click()
  await page.getByLabel('Machine name').fill('Node worker')
  await page.getByRole('button', { name: 'Connection' }).click()
  await page.getByRole('option', { name: /Studio/ }).click()
  await page.getByLabel('Checkout folder on this machine').fill('/srv/repo')
  await page.getByRole('button', { name: 'Save paused' }).click()
  await expect(page.getByRole('heading', { name: 'Node worker' })).toBeVisible()
  expect(saves[0].config.target).toEqual({ kind: 'node', nodeId: 'node1' })
  expect(saves[0].connectionId).toBe('first-connection')
  expect(saves[0].config.policy.enabled).toBe(false)
  const edit = page.getByRole('button', { name: 'Edit and enable', exact: true })
  await edit.click()
  await expect(page.getByLabel('Checkout folder on this machine')).toHaveAttribute('readonly')
  await expect(page.getByRole('button', { name: 'Project', exact: true })).toBeDisabled()
  await page.keyboard.press('Escape')
  await expect(edit).toBeFocused()
})

test('reusing a project setup starts paused with new permissions and a separate checkout', async ({ page }) => {
  const data = inventory()
  const original = data.machines[0]
  original.config.policy.allowCommands = true
  original.config.policy.isolated = false
  original.config.policy.strictLimits = true
  data.nodes.push({ ...data.nodes[0], name: 'New worker', nodeId: 'node3', connectionId: 'fresh-connection' })
  const { actions, saves } = await open(page, data)
  await page.getByRole('button', { name: 'Reuse tasks and limits' }).click()
  const editor = page.getByRole('dialog', { name: 'Add machine' })
  await expect(editor.getByRole('button', { name: 'Project', exact: true })).toBeDisabled()
  await expect(editor.getByLabel('Machine name')).toHaveValue('')
  await expect(editor.getByLabel('Command 1')).toHaveValue('cargo build --locked')
  await expect(editor.getByLabel('Concurrent jobs')).toHaveValue('3')
  await expect(editor.getByRole('switch', { name: 'Use a disposable Git checkout' })).toBeChecked()
  await expect(editor.getByRole('switch', { name: 'Allow one-off requests' })).not.toBeChecked()
  await expect(editor.getByRole('switch', { name: 'Enable this machine' })).not.toBeChecked()
  await editor.getByLabel('Machine name').fill('Extra machine')
  await editor.getByRole('button', { name: 'Connection' }).click()
  await page.getByRole('option', { name: /New SSH connection/ }).click()
  await editor.getByRole('switch', { name: 'Windows SSH host' }).click()
  await expect(editor.getByRole('alert')).toContainText('need Linux')
  await expect(editor.getByRole('button', { name: 'Save paused' })).toBeDisabled()
  await editor.getByRole('button', { name: 'Connection' }).click()
  await page.getByRole('option', { name: /New worker/ }).click()
  await expect(editor.getByLabel('Administrator password (optional)')).toHaveValue('')
  await expect(editor.getByLabel('Protected service (optional)')).toHaveValue('')
  await expect(editor.getByLabel('Checkout folder on this machine')).toHaveValue('')
  await editor.getByLabel('Checkout folder on this machine').fill('/srv/extra')
  await editor.locator('form').evaluate(form => { form.scrollTop = 0 })
  await page.screenshot({ animations: 'disabled', path: shot('agent-machine-setup') })
  await editor.getByLabel('Command 1').fill('cargo test --locked')
  expect(saves).toHaveLength(0)
  expect(actions).toHaveLength(0)
  await editor.getByRole('button', { name: 'Save paused' }).click()
  await expect(editor).toHaveCount(0)
  expect(saves).toHaveLength(1)
  expect(Object.keys(saves[0]).sort()).toEqual(['config', 'connectionId'])
  expect(saves[0].connectionId).toBe('fresh-connection')
  expect(saves[0].config).toMatchObject({
    name: 'Extra machine', directory: '/srv/extra', projectId: 'project', target: { kind: 'node', nodeId: 'node3' },
    policy: { slots: 3, enabled: false, autoRecover: false, service: null, allowCommands: false,
      strictLimits: true, isolated: true, reserveMemoryMib: 4096 },
  })
  expect(saves[0].config.policy.tasks[0].command).toBe('cargo test --locked')
  expect(saves[0].config.policy.tasks[1].desktop).toBe(true)
  expect(original.config.policy.tasks[0].command).toBe('cargo build --locked')
  expect(actions).toEqual([])
})

test('switching a draft to a different host or project clears its grants and private inputs', async ({ page }) => {
  const data = inventory()
  data.projects.push({ id: 'other', title: 'Notebook', root: '/srv/notebook' })
  const { saves, actions } = await open(page, data)
  await page.getByRole('button', { name: 'Add machine' }).click()
  const editor = page.getByRole('dialog', { name: 'Add machine' })
  const choose = async (label: string, option: RegExp) => {
    await editor.getByRole('button', { name: label, exact: true }).click()
    await page.getByRole('option', { name: option }).click()
  }
  const toggle = (name: string) => editor.getByRole('switch', { name, exact: true })
  const admin = editor.getByLabel('Administrator password (optional)')
  const service = editor.getByLabel('Protected service (optional)')
  const checkout = editor.getByLabel('Checkout folder on this machine')
  const allow = async () => {
    await admin.fill('fixture-for-current-machine')
    await service.fill('worker.service')
    await toggle('Restart a failed service').click()
    await toggle('Allow one-off requests').click()
    await toggle('Use a disposable Git checkout').click()
    await toggle('Enable this machine').click()
  }
  const expectPaused = async () => {
    await expect(admin).toHaveValue('')
    await expect(service).toHaveValue('')
    await expect(toggle('Restart a failed service')).toHaveCount(0)
    await expect(toggle('Allow one-off requests')).not.toBeChecked()
    await expect(toggle('Use a disposable Git checkout')).toBeChecked()
    await expect(toggle('Enable this machine')).not.toBeChecked()
  }

  await editor.getByLabel('Machine name').fill('Extra build worker')
  await choose('Project', /Atlas/)
  await choose('Connection', /builder@build/)
  await editor.getByLabel('Verified host public key').fill('ssh-ed25519 AAAtest')
  await checkout.fill('/srv/atlas')
  await editor.getByRole('button', { name: 'Add task' }).click()
  await editor.getByLabel('Task name 1').fill('test')
  await editor.getByLabel('Command 1').fill('cargo test')
  await toggle('Copy saved SSH password').click()
  await allow()
  await service.fill('changed.service')
  await expect(toggle('Restart a failed service')).not.toBeChecked()
  await toggle('Restart a failed service').click()
  await editor.getByLabel('SSH port').fill('2223')
  await expectPaused()
  await expect(editor.getByLabel('SSH password', { exact: true })).toHaveValue('')
  await allow()
  await choose('Connection', /Studio/)
  await expectPaused()
  await expect(checkout).toHaveValue('')
  await expect(editor.getByLabel('Command 1')).toHaveValue('cargo test')
  await checkout.fill('/srv/node')
  await allow()
  await choose('Project', /Notebook/)
  await expectPaused()
  await expect(checkout).toHaveValue('')
  await expect(editor.getByLabel('Command 1')).toHaveCount(0)
  await checkout.fill('/srv/notebook')
  await editor.getByRole('button', { name: 'Save paused' }).click()
  await expect(editor).toHaveCount(0)
  expect(actions).toEqual([])
  expect(saves).toHaveLength(1)
  expect(Object.keys(saves[0]).sort()).toEqual(['config', 'connectionId'])
  expect(saves[0].config).toMatchObject({
    projectId: 'other', directory: '/srv/notebook', target: { kind: 'node', nodeId: 'node1' },
    policy: { enabled: false, service: null, autoRecover: false, tasks: [], isolated: true, allowCommands: false },
  })
})

test('a replaced node cannot receive credentials from an open enrollment form', async ({ page }) => {
  const data = inventory()
  const { saves } = await open(page, data)
  await page.getByRole('button', { name: 'Add machine' }).click()
  const editor = page.getByRole('dialog', { name: 'Add machine' })
  await editor.getByLabel('Machine name').fill('Agent worker')
  await editor.getByRole('button', { name: 'Connection' }).click()
  await page.getByRole('option', { name: /Studio/ }).click()
  await editor.getByLabel('Checkout folder on this machine').fill('/srv/repo')
  const password = editor.getByLabel('Administrator password (optional)')
  await password.fill('old-connection-fixture')
  await expect(editor.getByRole('button', { name: 'Save paused' })).toBeEnabled()
  data.nodes[0].connectionId = 'different-connection'
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')))
  await expect(editor.getByRole('alert')).toContainText('paired connection changed')
  await expect(editor.getByRole('button', { name: 'Save paused' })).toBeDisabled()
  await expect(password).toHaveValue('')
  await page.keyboard.press('Escape')
  expect(saves).toHaveLength(0)
})

for (const mode of ['changed gateway', 'remote HTTP'] as const) {
  test(`an open enrollment sends no passwords to a ${mode} destination`, async ({ page }) => {
    // All network and machine routes are fulfilled by open(). Block any other
    // request to this fictitious gateway before assigning the desktop setting.
    await page.route('http://gateway.invalid/**', route => route.abort())
    const changeGateway = () => {
      Object.defineProperty(window, '__JAIT_DESKTOP_BOOT__', {
        value: { gatewayConfig: { mode: 'remote', remoteUrl: 'http://gateway.invalid' } },
        configurable: true,
      })
    }
    if (mode === 'remote HTTP') await page.addInitScript(changeGateway)
    const { saves } = await open(page, inventory())
    await page.getByRole('button', { name: 'Add machine' }).click()
    const editor = page.getByRole('dialog', { name: 'Add machine' })
    await editor.getByLabel('Machine name').fill('Agent worker')
    await editor.getByRole('button', { name: 'Connection' }).click()
    await page.getByRole('option', { name: /Studio/ }).click()
    await editor.getByLabel('Checkout folder on this machine').fill('/srv/repo')
    const password = editor.getByLabel('Administrator password (optional)')
    await password.fill('fixture-for-private-field')
    if (mode === 'changed gateway') await page.evaluate(changeGateway)
    await editor.getByRole('button', { name: 'Save paused' }).click()
    await expect(editor.getByRole('alert')).toContainText(
      mode === 'changed gateway' ? 'gateway changed' : 'Use HTTPS or a local gateway',
    )
    await expect(password).toHaveValue('')
    expect(saves).toHaveLength(0)
    if (mode === 'changed gateway') {
      await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')))
      await expect(editor).toHaveCount(0)
      await expect(page.getByText('Build studio', { exact: true })).toHaveCount(0)
    }
  })
}

test('password fields follow the destination, clear on failure and never enter a retry', async ({ page }) => {
  const options = { rejectSave: true }
  const { saves } = await open(page, inventory(), options)
  await page.getByRole('button', { name: 'Add machine' }).click()
  const editor = page.getByRole('dialog', { name: 'Add machine' })
  await editor.getByLabel('Machine name').fill('Test worker')
  await editor.getByRole('button', { name: 'Connection' }).click()
  await page.getByRole('option', { name: /builder@build/ }).click()
  await editor.getByLabel('Verified host public key').fill('ssh-ed25519 AAAtest')
  const login = editor.getByLabel('SSH password', { exact: true })
  const admin = editor.getByLabel('Administrator password (optional)')
  await login.fill('first-login-fixture')
  await admin.fill('first-admin-fixture')
  await editor.getByLabel('Host', { exact: true }).fill('changed.example')
  await expect(login).toHaveValue('')
  await expect(admin).toHaveValue('')
  await expect(editor.getByRole('switch', { name: 'Copy saved SSH password' })).toHaveCount(0)
  await editor.getByLabel('Checkout folder on this machine').fill('/srv/repo')
  await login.fill('retry-login-fixture')
  await admin.fill('retry-admin-fixture')
  await editor.getByRole('button', { name: 'Save paused' }).click()
  await expect(editor.getByRole('alert')).toContainText('Re-enter passwords')
  await expect(login).toHaveValue('')
  await expect(admin).toHaveValue('')
  await expect(page.locator('body')).not.toContainText('retry-admin-fixture')
  expect(saves).toHaveLength(1)
  options.rejectSave = false
  await login.fill('replacement-login-fixture')
  await editor.getByRole('button', { name: 'Save paused' }).click()
  await expect(editor).toHaveCount(0)
  expect(saves).toHaveLength(2)
  expect(saves[1].loginPassword).toBe('replacement-login-fixture')
  expect(saves[1].adminPassword).toBeUndefined()
})

test('removing a saved administrator password keeps SSH login and pause requires a fresh confirmation', async ({ page }) => {
  const { actions, saves } = await open(page, inventory())
  await page.getByRole('button', { name: 'Storage server · Atlas' }).click()
  await page.getByRole('button', { name: 'Edit', exact: true }).click()
  const editor = page.getByRole('dialog', { name: 'Edit machine' })
  const password = editor.getByLabel('Administrator password (optional)')
  const remove = editor.getByRole('switch', { name: 'Remove administrator password' })
  await expect(editor.getByLabel('SSH password', { exact: true })).toHaveValue('')
  await expect(password).toHaveValue('')
  await password.fill('discarded-replacement-fixture')
  await remove.click()
  await expect(password).toHaveCount(0)
  await remove.click()
  await expect(password).toHaveValue('')
  await remove.click()
  await editor.getByRole('button', { name: 'Save and enable' }).click()
  await expect(editor).toHaveCount(0)
  expect(saves).toHaveLength(1)
  expect(Object.keys(saves[0]).sort()).toEqual(['clearAdmin', 'config', 'id', 'version'])
  expect(saves[0]).toMatchObject({ clearAdmin: true, id: 'm2', version: 'v1' })
  await expect(page.getByText('SSH login saved · No administrator password saved')).toBeVisible()

  const pause = page.getByRole('button', { name: 'Pause', exact: true })
  await pause.click()
  await page.getByRole('button', { name: 'Cancel' }).click()
  expect(actions).toEqual([])
  await pause.click()
  await page.getByRole('button', { name: 'Pause machine' }).click()
  await expect(page.getByRole('button', { name: 'Edit and enable' })).toBeVisible()
  expect(actions).toEqual([{ action: 'pause', id: 'm2', version: 'v2' }])
  await expect(page.getByRole('button', { name: 'Check health' })).toBeDisabled()
})

test('personal device picker and maintenance stay within the available grants', async ({ page }) => {
  const data = inventory()
  data.gatewayOwner = false
  data.sshAccounts = []
  data.machines = [data.machines[0]]
  data.nodes[0].privateAdmin = false
  data.jobs[0].state = 'interrupted'
  data.jobs[1].state = 'blocked'
  data.jobs[1].hasArtifacts = false
  data.machines[0].config.policy.tasks[0].name = 'constructor'
  const { actions } = await open(page, data)
  await expect(page.getByText('constructor', { exact: true })).toBeVisible()
  await expect(page.getByText(/Check the machine before retrying/)).toBeVisible()
  await expect(page.getByText(/The task did not start/)).toBeVisible()
  await expect(page.getByRole('button', { name: 'Restart' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Watch display' })).toHaveCount(0)
  await page.getByRole('button', { name: 'Add machine' }).click()
  await page.getByRole('button', { name: 'Connection' }).click()
  await expect(page.getByRole('option', { name: /This gateway|SSH|Spare PC/ })).toHaveCount(0)
  await page.getByRole('option', { name: /Studio/ }).click()
  await expect(page.getByLabel('Administrator password (optional)')).toHaveCount(0)
  await page.getByLabel('Protected service (optional)').fill('test.service')
  await expect(page.getByRole('switch', { name: 'Restart a failed service' })).toBeDisabled()
  expect(actions).toEqual([])
})

test('machine details with long names fit a narrow pane and enlarged text', async ({ page }) => {
  const data = inventory()
  data.machines[0].name = 'Build-machine-'.repeat(6)
  data.machines[0].config.directory = '/work/' + 'a'.repeat(220)
  await open(page, data)
  await page.evaluate(() => {
    document.documentElement.style.fontSize = '200%'
    document.querySelector<HTMLElement>('#network-resource-fixture')!.style.width = '560px'
  })
  await page.getByRole('button', { name: /Build-machine/ }).click()
  await expect(page.getByRole('heading', { name: /Build-machine/ })).toBeVisible()
  await reflow(page)
})
