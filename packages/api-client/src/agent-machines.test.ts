import { expect, it, vi } from 'vitest'
import type { MachineEnrollment } from '@jait/shared'
import { createMachineApi } from './agent-machines.js'

it('keeps secrets in a single private enrollment request and sends only identifiers on subsequent actions', async () => {
  const request = vi.fn(async (_path: string, _init: RequestInit) => Response.json({ ok: true }))
  const api = createMachineApi(request)
  const draft: MachineEnrollment = {
    adminPassword: 'fake-admin',
    loginPassword: 'fake-login',
    config: {
      name: 'Machine', directory: '/srv/repo', projectId: 'project',
      target: { kind: 'ssh', host: 'build.example', username: 'builder', port: 22, hostKey: 'fixture', passwordLogin: true, windows: false },
      policy: {
        slots: 1, reserveCpu: 1, reserveMemoryMib: 1024, reserveDiskMib: 1024, cpu: 1, memoryMib: 512, diskMib: 2048,
        timeoutSeconds: 30, enabled: false, isolated: true, strictLimits: false, allowCommands: false,
        tasks: [], service: null, autoRecover: false,
      },
    },
  }
  await api.save(draft)
  const echo = vi.fn(async () => Response.json({ error: 'Rejected fake-admin fake-login' }, { status: 409 }))
  await expect(createMachineApi(echo).save(draft)).rejects.toMatchObject({
    status: 409, message: expect.not.stringContaining('fake-'),
  })
  expect(echo).toHaveBeenCalledTimes(1)
  const version = { id: 'm', version: 'v', ...draft }
  await api.action('check', version)
  await api.maintain(version, { operation: 'restart', unit: 'test.service' })
  await api.cancel('j')
  await api.list()
  expect(request.mock.calls[0][0]).toBe('/api/machines')
  expect(request.mock.calls[0][1].body).toBe(JSON.stringify(draft))
  for (const [, init] of request.mock.calls) {
    expect(init).toMatchObject({ credentials: 'include', redirect: 'error', cache: 'no-store' })
  }
  expect(request.mock.calls.slice(1).map(([path, init]) => [path, init.body && JSON.parse(String(init.body))])).toEqual([
    ['/api/machines/actions', { action: 'check', id: 'm', version: 'v' }],
    ['/api/machines/actions', { action: 'maintain', id: 'm', version: 'v', maintenance: { operation: 'restart', unit: 'test.service' }, confirm: true }],
    ['/api/machines/actions', { action: 'cancel', jobId: 'j' }],
    ['/api/machines', undefined],
  ])
})

it('does not automatically resubmit an interrupted action or render a raw proxy response', async () => {
  const fetchRequest = vi.fn(async () => new Response('unexpected proxy content', { status: 502 }))
  const api = createMachineApi(fetchRequest)
  await expect(api.cancel('job')).rejects.toMatchObject({ status: 502, message: expect.stringContaining('Refresh') })
  expect(fetchRequest).toHaveBeenCalledTimes(1)
})
