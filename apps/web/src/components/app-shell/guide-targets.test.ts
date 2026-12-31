import { describe, expect, it, vi } from 'vitest'
import { APP_VIEWS } from '@/lib/app-view'
import { guideButton, guideControls, guideLinkDestination, guideTab, guideTarget, GUIDE_LABELS } from './guide-targets'
import { overlaps } from './guide-motion'

function element(guide: string, extra = {}) {
  return {
    dataset: { guide }, closest: () => null, matches: () => false,
    getClientRects: () => [{}], checkVisibility: () => true,
    ...extra,
  } as unknown as HTMLElement
}

function root(...children: HTMLElement[]) {
  return { querySelectorAll: () => children } as unknown as HTMLElement
}

describe('Web guide targets', () => {
  it('requires a page-local vocabulary for the entire Jait catalog', () => {
    expect(Object.keys(GUIDE_LABELS).sort()).toEqual([...APP_VIEWS].sort())
    for (const labels of Object.values(GUIDE_LABELS)) {
      expect(Object.keys(labels).length).toBeGreaterThan(0)
      for (const [id, label] of Object.entries(labels)) {
        expect(id).toMatch(/^[a-z][a-z0-9.-]{0,63}$/)
        expect(label.trim()).not.toBe('')
      }
    }
  })

  it('keeps plain page links local while preserving destinations with extra state', () => {
    expect(guideLinkDestination('/')).toEqual({ page: 'chat' })
    expect(guideLinkDestination('/calendar')).toEqual({ page: 'calendar' })
    expect(guideLinkDestination('/settings?tab=email')).toEqual({ page: 'settings', tab: 'email' })
    for (const link of ['/?sessionId=another', '/settings?tab=unknown', '/settings?tab=search',
      '/settings?tab=email&accountId=work', '/settings?tab=api&tab=voice', '/threads?threadId=1',
      '/calendar?q=something', '//example.org', 'https://example.org/calendar']) {
      expect(guideLinkDestination(link)).toBeNull()
    }
  })

  it('ignores copied markup, another page, duplicate names and removed refs', () => {
    const real = element('list')
    const copy = element('list')
    const other = element('list')
    const remove = guideButton('agents', 'list', vi.fn()).ref(real)
    guideButton('todo', 'list', vi.fn()).ref(other)
    const page = root(real, copy, other)
    expect(guideControls(page, 'agents').map(t => t.element)).toEqual([real])
    expect(guideControls(page, 'todo').map(t => t.element)).toEqual([other])
    expect(guideControls(page, 'calendar')).toHaveLength(0)
    const unbindCopy = guideTarget('agents', 'list').ref(copy)
    expect(guideControls(page, 'agents')).toHaveLength(0)
    unbindCopy?.()
    remove?.()
    expect(guideControls(page, 'agents')).toHaveLength(0)
  })

  it('never promotes a reveal to an action or reads live text', () => {
    const node = element('compose', { innerText: 'private value' })
    const ref = { current: null as HTMLElement | null }
    const remove = guideTarget('email', 'compose', { ref }).ref(node)
    const [target] = guideControls(root(node), 'email')
    expect(target.label).toBe('Write an email')
    expect(target.activate).toBeUndefined()
    expect(ref.current).toBe(node)
    remove?.()
    expect(ref.current).toBeNull()
  })

  it('uses the view handler directly for buttons and tabs', () => {
    const change = vi.fn()
    const button = element('next')
    const tab = element('voice')
    const props = guideButton('calendar', 'next', change)
    props.ref(button)
    guideTab('settings', 'voice', change).ref(tab)
    const entries = root(button, tab)
    expect(guideControls(entries, 'calendar')[0].activate).toBe(props.onClick)
    guideControls(entries, 'settings')[0].activate?.()
    expect(change).toHaveBeenCalledWith('voice')
  })

  it.each([
    { closest: () => ({ inert: true }) }, { matches: () => true },
    { getClientRects: () => [] }, { checkVisibility: () => false },
  ])('skips unavailable controls (%#)', extra => {
    const node = element('nodes', extra)
    guideButton('network', 'nodes', vi.fn()).ref(node)
    expect(guideControls(root(node), 'network')).toHaveLength(0)
  })

  it('leaves room for the outline on all sides of the target', () => {
    const target = { top: 20, bottom: 40, left: 20, right: 40 }
    expect(overlaps(target, { ...target, left: 47, right: 80 })).toBe(true)
    expect(overlaps(target, { ...target, top: 48, bottom: 80 })).toBe(false)
    expect(overlaps(target, { ...target, left: 0, right: 12 })).toBe(false)
  })
})
