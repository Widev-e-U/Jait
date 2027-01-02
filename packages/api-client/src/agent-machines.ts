import type { MachineEnrollment, MachineMaintenance, MachineOverview, MachineVersion } from '@jait/shared'

export class MachineRequestError extends Error {
  constructor(message: string, readonly status: number) {
    super(message)
  }
}

/** Keep private input out of URLs, caches, generic retry paths and diagnostics. */
export function createMachineApi(fetchRequest: (path: string, init: RequestInit) => Promise<Response>) {
  async function request<T>(path: string, body?: unknown, timeout = 30_000, signal?: AbortSignal): Promise<T> {
    const limit = AbortSignal.timeout(timeout)
    const response = await fetchRequest(path, {
      method: body === undefined ? 'GET' : 'POST',
      cache: 'no-store',
      credentials: 'include',
      redirect: 'error',
      headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: signal ? AbortSignal.any([signal, limit]) : limit,
    })
    if (!response.ok) {
      // A proxy can echo a rejected submission. Do not decode that body when
      // the request contained a password, even if it identifies itself as JSON.
      if (body && typeof body === 'object' && ('loginPassword' in body || 'adminPassword' in body)) {
        throw new MachineRequestError('Could not save this machine. Refresh and verify the connection, host key and permissions.', response.status)
      }
      const result = await response.json().catch(() => null) as { error?: unknown } | null
      const message = typeof result?.error === 'string' && result.error.length < 320
        ? result.error : 'The gateway could not complete this request. Refresh the machine list.'
      throw new MachineRequestError(message, response.status)
    }
    return response.json() as Promise<T>
  }

  type Success = { ok: true }
  const actionPath = '/api/machines/actions'
  return {
    list: (signal?: AbortSignal) => request<MachineOverview>('/api/machines', undefined, 20_000, signal),
    save: (input: MachineEnrollment) => request<Success & MachineVersion>('/api/machines', input),
    action: (action: 'check' | 'pause' | 'forget', { id, version }: MachineVersion) =>
      request<Success>(actionPath, { action, id, version }),
    cancel: (jobId: string) => request<Success>(actionPath, { action: 'cancel', jobId }),
    maintain: ({ id, version }: MachineVersion, maintenance: MachineMaintenance) =>
      request<Success>(actionPath, { action: 'maintain', id, version, maintenance, confirm: true }, 950_000),
    frame: (id: string, jobId: string, signal?: AbortSignal) =>
      request<{ png: string }>(actionPath, { action: 'frame', id, jobId }, 12_000, signal),
  }
}

export type MachineApi = ReturnType<typeof createMachineApi>
