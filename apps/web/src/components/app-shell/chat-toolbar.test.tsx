import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { ChatToolbar } from './chat-toolbar'

describe('desktop chat toolbar visibility', () => {
  it.each(['chat', 'threads'] as const)('omits the extra header in desktop developer %s', currentView => {
    // Hidden toolbars must return before reading unrelated workspace state.
    const props = { currentView, isMobile: false, viewMode: 'developer' } as Parameters<typeof ChatToolbar>[0]
    expect(renderToStaticMarkup(createElement(ChatToolbar, props))).toBe('')
  })
})

describe('mobile chat toolbar visibility', () => {
  const mobileProps = (viewMode: 'manager' | 'developer') => ({
    currentView: viewMode === 'manager' ? 'threads' : 'chat',
    isMobile: true,
    viewMode,
    compactManagerToolbar: false,
    automation: { selectedThread: null, selectedRepo: null },
    mobileProjectControlState: {},
  }) as unknown as Parameters<typeof ChatToolbar>[0]

  it('omits the mobile Threads toolbar until a thread is selected', () => {
    expect(renderToStaticMarkup(createElement(ChatToolbar, mobileProps('manager')))).toBe('')
  })

  it('still hides the toolbar in mobile developer chat', () => {
    const html = renderToStaticMarkup(createElement(ChatToolbar, mobileProps('developer')))
    expect(html).toMatch(/^<div class="[^"]*\bhidden\b/)
  })
})
