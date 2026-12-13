import { defaultTreeAdapter, html, parse, serialize, type DefaultTreeAdapterTypes } from 'parse5'

import { createLoadingIndicator } from '@/components/ui/loading-state'
import loadingStyle from '@/components/ui/loading-state.css?inline'

const blockedElements = new Set(['base', 'embed', 'frame', 'frameset', 'iframe', 'link', 'object'])

function preparePresentation(content: string, interactive: boolean) {
  // Parse without a browsing context so sanitizing the file cannot fetch its resources.
  const options = { scriptingEnabled: interactive }
  const document = parse(content, options)
  const root = document.childNodes.find(defaultTreeAdapter.isElementNode)!
  const head = root.childNodes.filter(defaultTreeAdapter.isElementNode).find(node => node.tagName === 'head')!
  let hasScripts = false
  const pending: DefaultTreeAdapterTypes.ParentNode[] = [document]

  while (pending.length) {
    const parent = pending.pop()!
    parent.childNodes = parent.childNodes.filter(node => {
      if (!defaultTreeAdapter.isElementNode(node)) return true
      const { tagName, attrs } = node
      // Resource hints and refresh can act independently of the subresource policy.
      if (blockedElements.has(tagName)) return false
      if (tagName === 'meta' && attrs.some(attr => attr.name === 'http-equiv' && attr.value.trim().toLowerCase() === 'refresh')) return false
      if (!interactive && tagName === 'script') {
        hasScripts ||= !attrs.some(attr => attr.name === 'src') && node.childNodes.some(child => defaultTreeAdapter.isTextNode(child) && child.value.trim() !== '')
        return false
      }
      if (!interactive) hasScripts ||= attrs.some(attr => attr.name.startsWith('on'))
      if (tagName === 'a' || tagName === 'area') {
        const href = attrs.find(attr => attr.name === 'href')
        const target = href?.value.trim()
        if (!interactive) hasScripts ||= !!target && /^javascript:/i.test(target)
        node.attrs = attrs.filter(attr => attr.name !== 'ping' && (interactive || attr.name !== 'href' || attr.value.trim().startsWith('#')))
        // A bare fragment would otherwise resolve against the popup's inherited base URL.
        if (href && target?.startsWith('#')) href.value = `about:srcdoc${target}`
      }
      pending.push(tagName === 'template' && 'content' in node ? node.content : node)
      return true
    })
  }

  const policy = [
    "default-src 'none'",
    `script-src ${interactive ? "'unsafe-inline'" : "'none'"}`,
    "style-src 'unsafe-inline'",
    'img-src data: blob:',
    'font-src data: blob:',
    'media-src data: blob:',
    "base-uri 'none'",
    "form-action 'none'",
  ].join('; ')
  head.childNodes.unshift(
    defaultTreeAdapter.createElement('meta', html.NS.HTML, [
      { name: 'http-equiv', value: 'Content-Security-Policy' },
      { name: 'content', value: policy },
    ]),
    defaultTreeAdapter.createElement('meta', html.NS.HTML, [
      { name: 'name', value: 'referrer' },
      { name: 'content', value: 'no-referrer' },
    ]),
  )
  return { srcdoc: serialize(document, options), hasScripts }
}

/** Reserve the tab during the click, before fetching the authenticated file. */
export async function openHtmlPresentation(path: string, read: () => Promise<string>): Promise<void> {
  const tab = window.open('about:blank', '_blank')
  if (!tab) throw new Error('Allow pop-ups for Jait to open the presentation.')
  tab.opener = null
  const { document } = tab
  document.title = path.split(/[\\/]/).pop() || 'Presentation'
  const style = document.createElement('style')
  style.textContent = loadingStyle
  document.head.append(style)
  const loading = document.createElement('p')
  loading.setAttribute('role', 'status')
  loading.style.cssText = 'display:flex;align-items:center;gap:8px;font:14px system-ui'
  loading.append(createLoadingIndicator(document), 'Loading presentation…')
  document.body.replaceChildren(loading)
  // Permit the initial srcdoc and block navigation to network documents in its frame.
  const framePolicy = document.createElement('meta')
  framePolicy.httpEquiv = 'Content-Security-Policy'
  framePolicy.content = "frame-src 'none'"
  document.head.append(framePolicy)
  try {
    const content = await read()
    if (tab.closed) return
    const preview = preparePresentation(content, false)
    const createFrame = (srcdoc: string, interactive: boolean) => {
      const frame = document.createElement('iframe')
      frame.title = 'Presentation'
      // An opaque origin prevents presentation scripts accessing Jait credentials.
      frame.setAttribute('sandbox', interactive ? 'allow-scripts allow-downloads' : '')
      frame.setAttribute('allow', 'fullscreen')
      frame.referrerPolicy = 'no-referrer'
      frame.style.cssText = 'flex:1;min-height:0;width:100%;border:0;background:white'
      frame.srcdoc = srcdoc
      return frame
    }

    document.body.style.cssText = 'margin:0;display:flex;flex-direction:column;height:100dvh;color-scheme:light dark'
    const frame = createFrame(preview.srcdoc, false)
    if (!preview.hasScripts) {
      document.body.replaceChildren(frame)
      return
    }

    const banner = document.createElement('div')
    banner.style.cssText = 'display:flex;flex-wrap:wrap;align-items:center;gap:8px 16px;padding:8px 16px;font:14px system-ui;color:CanvasText;background:Canvas;border-bottom:1px solid GrayText'
    const description = document.createElement('span')
    description.id = 'presentation-script-warning'
    description.textContent = 'Scripts are off. Enabling scripts can contact external sites.'
    const enable = document.createElement('button')
    enable.textContent = 'Enable presentation scripts'
    enable.setAttribute('aria-describedby', description.id)
    enable.style.cssText = 'font:inherit;padding:5px 10px;cursor:pointer'
    enable.addEventListener('click', () => {
      try {
        const interactive = preparePresentation(content, true)
        document.body.replaceChildren(createFrame(interactive.srcdoc, true))
      } catch {
        description.textContent = 'Could not enable presentation scripts.'
      }
    })
    banner.append(description, enable)
    document.body.replaceChildren(banner, frame)
  } catch (error) {
    if (!tab.closed) document.body.textContent = error instanceof Error ? error.message : 'Failed to open presentation'
    throw error
  }
}
