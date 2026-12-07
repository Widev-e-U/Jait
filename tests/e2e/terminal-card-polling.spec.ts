import { test, expect, type WebSocketRoute } from '@playwright/test'

test('terminal lifecycle and execution events update the UI without refetching the list', async ({ page }) => {
  let snapshotRequests = 0
  let gateway: WebSocketRoute | undefined
  const existing = {
    id: 'existing-terminal', type: 'terminal', state: 'running',
    sessionId: 'terminal-repro', projectRoot: null, metadata: {},
  }
  let terminals = [existing]
  await page.route('**/api/terminals', route => {
    snapshotRequests += 1
    return route.fulfill({ json: { terminals } })
  })
  await page.routeWebSocket('**', socket => {
    socket.onMessage(raw => {
      const message = JSON.parse(String(raw))
      if (message.type === 'resource.subscribe' && message.payload?.resource === 'root:/surfaces') {
        gateway = socket
      }
    })
  })
  await page.goto('/terminal-card-repro.html?gateway')
  const main = page.getByRole('main')
  await expect.poll(() => Boolean(gateway)).toBe(true)
  await expect(main).toHaveAttribute('data-terminal-ids', existing.id)
  const initialRequests = snapshotRequests

  const surface = { ...existing, id: 'terminal-repro-pty' }
  const send = (type: string, payload: unknown) => gateway!.send(JSON.stringify({ type, sessionId: surface.sessionId, payload }))
  send('surface.updated', { surface })
  await expect(main).toHaveAttribute('data-terminal-ids', `${existing.id} ${surface.id}`)
  await page.evaluate(() => Reflect.get(window, '__announceTerminalBinding')(true, false))
  send('terminal.execution', { terminalId: surface.id, execution: {
    actionId: 'terminal-repro-call', command: 'bun run test', startedAt: new Date().toISOString(),
    completedAt: null, outputOffset: 12, outputEndOffset: null, isBackground: true, watched: true,
  } })
  await expect(page.getByText('background · waiting', { exact: true })).toBeVisible()
  send('terminal.execution', { terminalId: surface.id, execution: null })
  send('surface.disconnected', { surfaceId: surface.id, surface })
  await expect(main).toHaveAttribute('data-terminal-ids', existing.id)
  await expect(page.getByText('background · waiting', { exact: true })).toHaveCount(0)
  expect(snapshotRequests).toBe(initialRequests)

  // Simulate a terminal created while the socket was offline.
  const missed = { ...existing, id: 'terminal-created-offline' }
  terminals = [existing, missed]
  await gateway!.close()
  await expect(main).toHaveAttribute('data-terminal-ids', `${existing.id} ${missed.id}`)
  expect(snapshotRequests).toBe(initialRequests + 1)
})
