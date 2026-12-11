import type { Terminal } from '@xterm/xterm'

export const PROGRAM_STATUS_QUERY_REPLY = '\x1b]7501;?\x1b\\'

const states = ['idle', 'working', 'done', 'blocked', 'error', 'clear'] as const
const kinds = ['permission', 'question', 'auth'] as const
const segment = /^[A-Za-z0-9_.+-]{1,32}$/
const decoder = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true })
const encoder = new TextEncoder()

export interface ProgramStatusRecord {
  id: string
  state: Exclude<(typeof states)[number], 'clear'>
  kind?: (typeof kinds)[number]
  progress?: number
  app?: string
  title?: string
  msg?: string
}

function decodeText(value: string | undefined, limit: number): string | undefined {
  if (value === undefined) return undefined
  const bytes = atob(value)
  if (bytes.length > limit) throw new RangeError('Program status text is too long')
  const text = decoder.decode(Uint8Array.from(bytes, byte => byte.charCodeAt(0)))
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f\u007f-\u009f]/u.test(text)) throw new Error('Invalid program status text')
  return text
}

function parseReport(payload: string): ProgramStatusRecord | { id: string; state: 'clear' } | undefined {
  // xterm omits the framing bytes. Budget for ESC ] 7501 ; and ESC \\.
  if (payload.length > 4087 || encoder.encode(payload).length > 4087) return
  const pairs = new Map<string, string>()
  for (const pair of payload.split(':')) {
    const equals = pair.indexOf('=')
    if (equals < 0) continue
    const key = pair.slice(0, equals).trim()
    const value = pair.slice(equals + 1).trim()
    if (!/^[a-z]+$/.test(key)) continue
    if (key.length > 16) return
    if (key === 'id') {
      const segments = value.split('/')
      if (value.length > 128 || segments.length > 8 || segments.some(part => part.length > 32)) return
    }
    if (key !== 'id' && !/^[A-Za-z0-9_.,+/=-]*$/.test(value)) continue
    if (key === 'app' && value.length > 32) return
    if (key === 'msg' && value.length > 2732) return
    if (key === 'title' && value.length > 256) return
    pairs.set(key, value)
  }
  const state = states.find(value => value === pairs.get('state'))
  if (!state) return
  const explicitId = pairs.get('id')
  if (explicitId !== undefined && !explicitId.split('/').every(part => segment.test(part))) return
  const id = explicitId ?? ''
  let msg: string | undefined
  let title: string | undefined
  try {
    msg = decodeText(pairs.get('msg'), 2048)
    title = decodeText(pairs.get('title'), 192)
  } catch {
    return
  }
  if (state === 'clear') return { id, state }
  const active = state === 'working' || state === 'blocked'
  const rawProgress = pairs.get('progress') ?? ''
  const progress = active && /^\d+$/.test(rawProgress) && Number(rawProgress) <= 100
    ? Number(rawProgress) : undefined
  const kind = state === 'blocked' ? kinds.find(value => value === pairs.get('kind')) : undefined
  const app = pairs.get('app')
  return { id, state, kind, progress, app: app && segment.test(app) ? app : undefined, title, msg }
}

export class ProgramStatus {
  private readonly records = new Map<string, ProgramStatusRecord>()

  report(payload: string): boolean {
    const report = parseReport(payload)
    if (!report) return false
    if (report.state === 'clear') {
      if (!report.id) return this.clear()
      return this.remove(record => record.id === report.id || record.id.startsWith(`${report.id}/`))
    }
    this.records.delete(report.id)
    this.records.set(report.id, report)
    if (this.records.size > 256) this.records.delete(this.records.keys().next().value!)
    return true
  }

  clear(): boolean {
    if (!this.records.size) return false
    this.records.clear()
    return true
  }

  endActivity(): boolean {
    return this.remove(({ state }) => state === 'working' || state === 'blocked')
  }

  snapshot(): ProgramStatusRecord[] {
    return Array.from(this.records.values(), record => {
      let id = record.id
      let app = record.app
      while (!app && id) {
        id = id.slice(0, Math.max(0, id.lastIndexOf('/')))
        app = this.records.get(id)?.app
      }
      return { ...record, app }
    })
  }

  private remove(predicate: (record: ProgramStatusRecord) => boolean): boolean {
    let changed = false
    for (const record of this.records.values()) {
      if (predicate(record)) changed = this.records.delete(record.id) || changed
    }
    return changed
  }
}

export function installProgramStatus(
  terminal: Terminal,
  publish: (records: ProgramStatusRecord[]) => void,
  reply: (data: string) => void,
) {
  const status = new ProgramStatus()
  let frame: number | undefined
  const notify = () => {
    frame ??= requestAnimationFrame(() => {
      frame = undefined
      publish(status.snapshot())
    })
  }
  const endActivity = () => { if (status.endActivity()) notify() }
  const handlers = [
    terminal.parser.registerOscHandler(7501, payload => {
      if (payload === '?') reply(PROGRAM_STATUS_QUERY_REPLY)
      else if (status.report(payload)) notify()
      return true
    }),
    ...[133, 633].map(osc => terminal.parser.registerOscHandler(osc, payload => {
      if (payload === 'A' || payload.startsWith('A;')) endActivity()
      return false
    })),
    terminal.parser.registerEscHandler({ final: 'c' }, () => {
      if (status.clear()) notify()
      return false
    }),
  ]
  return {
    endActivity,
    dispose() {
      if (frame !== undefined) cancelAnimationFrame(frame)
      for (const handler of handlers) handler.dispose()
    },
  }
}
