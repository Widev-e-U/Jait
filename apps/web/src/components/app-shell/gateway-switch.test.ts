import { describe, expect, it } from 'vitest'
import {
  gatewayPair,
  localGatewayPair,
  recoveryUrl,
  switchActionUrl,
  switchStatusUrl,
} from './gateway-switch'

describe('live gateway switch endpoints', () => {
  it.each([
    'https://jait.basenetwork.net/chat?sessionId=x#draft',
    'http://localhost:8000/settings',
    'http://127.0.0.1:8000',
    'http://192.168.178.60:8000',
  ])('resolves same-origin status and switch endpoints for %s', (api) => {
    const origin = new URL(api).origin
    expect(switchStatusUrl(api)).toBe(`${origin}/_jait/gateway/status`)
    expect(switchActionUrl(api)).toBe(`${origin}/_jait/gateway/switch`)
  })

  it.each(['javascript:alert(1)', 'https://user:pass@jait.example', 'not-a-url'])(
    'rejects unsafe API bases %s',
    (api) => {
      expect(switchStatusUrl(api)).toBeNull()
      expect(switchActionUrl(api)).toBeNull()
    },
  )
})

describe('local gateway switch', () => {
  it.each(['localhost', '127.0.0.1'])('keeps cookies separate and drops chat parameters on %s', host => {
    const source = new URL(`http://${host}:8000/chat?sessionId=private#draft`)
    const target = new URL(localGatewayPair(source)!.href)
    expect(target.hostname).not.toBe(host)
    expect(target.port).toBe('18323')
    expect(target.href).toBe(`${target.origin}/`)
    expect(localGatewayPair(target)?.href).toBe(`${source.origin}/`)
  })

  it.each(['https://localhost:8000', 'http://example.org:8000', 'http://localhost:3000'])(
    'hides the switch on %s', url => expect(localGatewayPair(new URL(url))).toBeNull(),
  )
})

describe('mobile gateway pair', () => {
  const ts = 'https://ts.example.org'
  const rust = 'https://rust.example.org'
  it('uses the paired host in both directions without passing the chat URL', () => {
    expect(gatewayPair(`${ts}/chat?sessionId=private`, ts, rust)?.href).toBe(`${rust}/`)
    expect(gatewayPair(rust, ts, rust)?.href).toBe(`${ts}/`)
    expect(gatewayPair('https://other.example.org', ts, rust)).toBeNull()
  })
  it.each([`${ts}:18323`, 'http://rust.example.org', `${rust}/?token=test`, 'invalid'])(
    'rejects unsafe or invalid pairing with %s', url => expect(gatewayPair(ts, ts, url)).toBeNull(),
  )
})

describe('shared gateway recovery', () => {
  it('uses a fixed independent page without carrying chat or auth details', () => {
    expect(recoveryUrl('https://app.example/chat?sessionId=x', 'https://control.example')).toBe('https://control.example/')
    expect(recoveryUrl('http://127.0.0.1:8000', 'http://127.0.0.1:18325')).toBe('http://127.0.0.1:18325/')
  })
  it.each(['https://app.example', 'https://secret@control.example', 'https://control.example/?token=x', 'http://localhost:18325'])(
    'rejects unsafe recovery URLs %s', url => expect(recoveryUrl('https://app.example', url)).toBeNull(),
  )
})

it('opens only the configured recovery path on the mobile HTTPS gateway', () => {
  const path = '/_jait/gateway'
  expect(recoveryUrl('https://phone.example:8443/chat?sessionId=x', path)).toBe('https://phone.example:8443/_jait/gateway')
  expect(recoveryUrl('http://phone.example', path)).toBeNull()
  expect(recoveryUrl('https://phone.example', '//other.example')).toBeNull()
})

it.each(['http://localhost:18328', 'http://127.0.0.1:18328', 'http://[::1]:8000', 'https://desktop.example', 'https://mobile.example:8443'])(
  'uses the current client gateway at %s', api => {
    expect(recoveryUrl(`${api}/chat?sessionId=x#draft`, '/_jait/gateway')).toBe(`${api}/_jait/gateway`)
  },
)
