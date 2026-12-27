import { beforeAll, describe, expect, it } from 'vitest'

let resolveChatImageUrl: typeof import('./chat-image-url')['resolveChatImageUrl']
let getChatImageSource: typeof import('./chat-image-url')['getChatImageSource']

describe('resolveChatImageUrl', () => {
  beforeAll(async () => {
    ;(globalThis as typeof globalThis & { window?: unknown }).window = {
      location: {
        href: 'http://localhost:8000/',
        origin: 'http://localhost:8000',
        port: '8000',
        protocol: 'http:',
        hostname: 'localhost',
      },
    }
    ;({ getChatImageSource, resolveChatImageUrl } = await import('./chat-image-url'))
  })

  const apiUrl = 'http://localhost:8000'

  it('passes through remote image urls', () => {
    expect(resolveChatImageUrl('https://example.com/image.png', apiUrl)).toBe('https://example.com/image.png')
  })

  it('proxies local project image paths through the gateway', () => {
    expect(resolveChatImageUrl('/home/user/project/.tmp-docs-site.png', apiUrl)).toBe(
      'http://localhost:8000/api/browser/screenshot?path=%2Fhome%2Fuser%2Fproject%2F.tmp-docs-site.png',
    )
  })

  it('keeps existing gateway asset routes addressable from the web app origin', () => {
    expect(resolveChatImageUrl('/api/browser/screenshot?path=%2Ftmp%2Fshot.png', apiUrl)).toBe(
      'http://localhost:8000/api/browser/screenshot?path=%2Ftmp%2Fshot.png',
    )
  })

  it('includes the owning chat when resolving a project image', () => {
    expect(resolveChatImageUrl('.jait/shots/provider-selector-390.png', apiUrl, 'chat-1')).toBe(
      'http://localhost:8000/api/browser/screenshot?path=.jait%2Fshots%2Fprovider-selector-390.png&sessionId=chat-1',
    )
  })

  it('loads project GIFs inline through the owning chat without external consent', () => {
    const source = resolveChatImageUrl('.jait/artifacts/interaction.gif', apiUrl, 'chat-1')
    expect(getChatImageSource(source, apiUrl)).toEqual({
      src: `${apiUrl}/api/browser/screenshot?path=.jait%2Fartifacts%2Finteraction.gif&sessionId=chat-1`,
    })
  })

  it('adds the active chat to legacy screenshot links and serves files beside the project root', () => {
    expect(resolveChatImageUrl('/api/browser/screenshot?path=shot.png', apiUrl, 'chat-1')).toBe(
      `${apiUrl}/api/browser/screenshot?path=shot.png&sessionId=chat-1`,
    )
    expect(resolveChatImageUrl(`${apiUrl}/api/browser/screenshot?path=shot.png&sessionId=chat-2`, apiUrl, 'chat-1')).toBe(
      `${apiUrl}/api/browser/screenshot?path=shot.png&sessionId=chat-2`,
    )
    expect(resolveChatImageUrl('shot.png', apiUrl, 'chat-1')).toBe(
      `${apiUrl}/api/browser/screenshot?path=shot.png&sessionId=chat-1`,
    )
  })

  it('requires consent for other origins and non-screenshot routes', () => {
    const path = '/api/browser/screenshot?path=shot.png'
    expect(getChatImageSource(`${apiUrl}${path}`, apiUrl)).toEqual({ src: `${apiUrl}${path}` })
    expect(getChatImageSource(`http://localhost:8001${path}`, apiUrl)?.externalHost).toBe('localhost:8001')
    expect(getChatImageSource(`${apiUrl}/api/dev-proxy/4173/shot.png`, apiUrl)?.externalHost).toBe('localhost:8000')
    expect(getChatImageSource(resolveChatImageUrl('//example.com/shot.png', apiUrl), apiUrl)?.externalHost).toBe('example.com')
    expect(getChatImageSource('https://user@example.com/shot.png', apiUrl)).toBeNull()
  })

  it('routes file:// project images through the gateway screenshot route', () => {
    expect(resolveChatImageUrl('file:///home/user/project/.jait/shots/a.png', apiUrl, 'chat-1')).toBe(
      'http://localhost:8000/api/browser/screenshot?path=%2Fhome%2Fuser%2Fproject%2F.jait%2Fshots%2Fa.png&sessionId=chat-1',
    )
    expect(resolveChatImageUrl('file:///home/user/project/notes.txt', apiUrl)).toBeNull()
  })

  it('rejects non-image custom schemes', () => {
    expect(resolveChatImageUrl('custom://example.com/shot.png', apiUrl)).toBeNull()
  })
})
