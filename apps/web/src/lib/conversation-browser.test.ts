import { describe, expect, it } from 'vitest'
import { findConversationBrowser } from './conversation-browser'

const data = { browserId: 'browser-a', browserSession: { sessionId: 'chat-a', previewUrl: '/noVNC/vnc_lite.html?path=api/live-view/6080/websockify' } }
const navigate = { tool: 'mcp__jait__browser_navigate', result: { data } }

describe('conversation browser selection', () => {
  it('selects one live browser across turns and actions without session metadata', () => {
    expect(findConversationBrowser([{ toolCalls: [navigate] }, { toolCalls: [{ tool: 'browser.click' }, { tool: 'browser.snapshot' }] }], 'chat-a')).toEqual({ data })
  })
  it('does not leave a blank browser panel after a failed opening', () => {
    expect(findConversationBrowser([{ toolCalls: [{ tool: 'browser.open', result: { ok: false, message: 'Invalid URL' } }] }], 'chat-a')).toBeNull()
    expect(findConversationBrowser([{ toolCalls: [navigate, { tool: 'browser.open', result: { ok: false } }] }], 'chat-a')).toEqual({ data })
  })
  it('keeps saved data and offline operations out of the live browser', () => {
    for (const tool of ['browser.profiles', 'browser.workflow.list', 'browser.workflow.get', 'browser.workflow.save',
      'browser.workflow.runs', 'browser.workflow.cancel', 'browser.fetch', 'browser.search', 'mcp__jait__browser_workflow_list']) {
      const metadata = { tool, status: 'success', result: { ok: true, data: { sessionId: 'chat-a' } } }
      expect(findConversationBrowser([{ toolCalls: [metadata] }], 'chat-a'), tool).toBeNull()
      expect(findConversationBrowser([{ toolCalls: [navigate, metadata] }], 'chat-a'), tool).toEqual({ data })
    }
    expect(findConversationBrowser([{ toolCalls: [{ tool: 'browser.workflow.run' }] }], 'chat-a')).toEqual({ data: undefined })
  })
  it('does not open a new viewer for recording status or a previously finished recording', () => {
    const status = { tool: 'browser.record', args: { action: 'status' }, status: 'success',
      result: { ok: true, message: 'No recording for this chat.' } }
    const stop = { tool: 'mcp-tool', args: { server: 'jait', tool: 'browser_record', arguments: '{"action":"stop"}' },
      status: 'success', result: { ok: true, data: { path: '.jait/artifacts/result.gif', format: 'gif' } } }
    for (const call of [status, stop]) {
      expect(findConversationBrowser([{ toolCalls: [call] }], 'chat-a')).toBeNull()
      expect(findConversationBrowser([{ toolCalls: [navigate, call] }], 'chat-a')).toEqual({ data })
    }
    for (const action of ['start', 'capture']) {
      const current = { tool: 'browser.record', args: { action } }
      expect(findConversationBrowser([{ toolCalls: [current] }], 'chat-a')).toEqual({ data: undefined })
    }
  })
  it('forgets the viewer after a successful close, including across turns', () => {
    for (const tool of ['browser.close', 'mcp__jait_core__browser_close', 'preview.stop']) {
      const close = { tool, status: 'success', result: { ok: true } }
      expect(findConversationBrowser([{ toolCalls: [navigate, close] }], 'chat-a')).toBeNull()
      expect(findConversationBrowser([{ toolCalls: [navigate, { ...close, status: 'error' }] }], 'chat-a')).toEqual({ data })
      expect(findConversationBrowser([{ toolCalls: [navigate, { tool, status: 'running' }] }], 'chat-a')).toEqual({ data })
      expect(findConversationBrowser([{ toolCalls: [navigate, close, { tool: 'browser.open' }] }], 'chat-a')).toEqual({ data: undefined })
    }
  })
  it('matches wrapped Jait calls to their own chat and ignores rejected calls', () => {
    const call = (result: unknown) => ({
      tool: 'mcp-tool', args: { server: 'jait', tool: 'browser_open', arguments: {} }, status: 'success',
      result: { ok: true, data: { result: { content: [{ type: 'text', text: JSON.stringify(result) }] } } },
    })
    const opened = call({ ok: true, message: 'Opened', data })
    expect(findConversationBrowser([{ toolCalls: [opened] }], 'chat-a')).toEqual({ data })
    expect(findConversationBrowser([{ toolCalls: [opened] }], 'chat-b')).toBeNull()
    const denied = call({ ok: false, message: 'Denied' })
    expect(findConversationBrowser([{ toolCalls: [denied] }], 'chat-a')).toBeNull()
    expect(findConversationBrowser([{ toolCalls: [{ tool: 'browser.open', status: 'error' }] }], 'chat-a')).toBeNull()
  })
  it('recognizes a running browser call before its result arrives', () => {
    expect(findConversationBrowser([{ toolCalls: [{ tool: 'functions.mcp__jait_core__browser_navigate' }] }], 'chat-a')).toEqual({ data: undefined })
  })
  it('ignores other sessions, unrelated tools, and malformed history', () => {
    expect(findConversationBrowser([{ toolCalls: [navigate, null, { tool: 'terminal.run' }] }, { toolCalls: {} }], 'chat-b')).toBeNull()
  })
  it('ignores preview results whose top-level session belongs to another chat', () => {
    const foreignPreview = { tool: 'preview.open', result: { data: { sessionId: 'chat-a', url: data.browserSession.previewUrl } } }
    expect(findConversationBrowser([{ toolCalls: [foreignPreview] }], 'chat-b')).toBeNull()
    expect(findConversationBrowser([{ toolCalls: [foreignPreview] }], 'chat-a')).toEqual({ data: foreignPreview.result.data })
  })
  it('does not use unrelated tool arguments as browser activity', () => {
    const ordinary = { tool: 'file.read', args: { server: 'jait', tool: 'browser_open' }, status: 'success' }
    expect(findConversationBrowser([{ toolCalls: [ordinary] }], 'chat-a')).toBeNull()
  })
  it('uses the latest browser after a restart', () => {
    const restarted = { ...data, browserId: 'browser-b' }
    expect(findConversationBrowser([{ toolCalls: [navigate, { tool: 'preview.restart', result: { data: restarted } }] }], 'chat-a')).toEqual({ data: restarted })
  })
  it('hides the browser when the user sends another message', () => {
    const turn = [{ role: 'user', toolCalls: null }, { role: 'assistant', toolCalls: [navigate] }, { role: 'user', toolCalls: null }]
    expect(findConversationBrowser(turn, 'chat-a')).toBeNull()
  })
  it('retains browser metadata across turns', () => {
    const turn = [{ role: 'assistant', toolCalls: [navigate] }, { role: 'user' }, { role: 'assistant', toolCalls: [{ tool: 'browser.click' }] }]
    expect(findConversationBrowser(turn, 'chat-a')).toEqual({ data })
  })
  it('keeps the browser while only system notices arrive', () => {
    // System notices reuse role 'user' but are not turns.
    const turn = [{ role: 'user' }, { role: 'assistant', toolCalls: [navigate] }, { role: 'user', kind: 'system-notice' }]
    expect(findConversationBrowser(turn, 'chat-a')).toEqual({ data })
  })
})
