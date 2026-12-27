import { test, expect } from '@playwright/test'
import path from 'node:path'

const shotDir = path.resolve(__dirname, '../../.jait/shots')

for (const kind of ['sessions', 'threads'] as const) {
test(`team identity reflects membership and confirmed ${kind} execution, respects reduced motion`, async ({ page }) => {
  let members = ['Nova', 'Cosmo', 'Atlas', 'Pixel', 'Sage', 'Bolt'].map((avatar, index) => ({ id: `agent-${index}`, name: avatar, avatar, paused: false }))
  let running = false
  let unavailable = false
  const room = { id: 'fixture-room', name: 'Avatar team', rootAgentId: 'agent-0', goal: null }
  const deliveries = [{ id: 'delivery', roomId: room.id, messageId: 'message', agentId: 'agent-0', sessionId: 'work', threadId: kind === 'threads' ? 'work-thread' : undefined, status: 'running', error: null }]
  deliveries.push({ ...deliveries[0]!, id: 'failed-delivery', agentId: 'agent-1', status: 'failed' })
  await page.route('**/api/team-rooms/fixture-room?*', route => route.fulfill({ json: { room, members, messages: [], deliveries } }))
  await page.route(`**/api/${kind}/${kind === 'threads' ? 'work-thread' : 'work'}/runtime`, route => route.fulfill(unavailable ? { status: 503, json: {} } : { json: { running, startedAt: null } }))
  await page.route('**/api/auth/refresh', route => route.fulfill({ status: 401, json: {} }))
  await page.goto('/team-chat.html')
  const avatar = page.getByRole('img', { name: /^Team:/ })
  await expect(avatar.locator('[data-member-id]')).toHaveCount(4)
  await expect(avatar).toContainText('+2')
  await expect(avatar.locator('[data-member-id="agent-0"] image').first()).toHaveAttribute('href', /nova(?:-[\w-]+)?\.png/)
  await expect(avatar).toHaveAccessibleName('Team: Nova, Cosmo (failed), Atlas, Pixel, Sage, Bolt')
  await expect(avatar.locator('.agent-creature-working')).toHaveCount(0)
  const body = avatar.locator('[data-member-id="agent-0"] .agent-creature-body')
  await expect.poll(() => body.evaluate(element => getComputedStyle(element).animationName)).toBe('none')
  await page.screenshot({ path: path.join(shotDir, 'team-avatar-cluster.png') })
  const composer = page.locator('[data-conversation-composer]')
  const working = composer.getByRole('status').filter({ hasText: 'Nova is working' })
  const workingAvatar = working.getByTitle('Nova').locator('svg')
  const dots = working.locator('[data-typing-dots] > span')
  await expect(composer.getByRole('status').filter({ hasText: /Nova|Cosmo/ })).toHaveCount(0)
  running = true
  await expect(workingAvatar).toBeVisible()
  await expect(dots).toHaveCount(3)
  await expect(dots.first()).toHaveCSS('animation-name', 'bounce')
  await expect(working.getByTitle('Cosmo')).toHaveCount(0)
  await expect(avatar.locator('.agent-creature-working')).toHaveCount(1)
  await expect.poll(() => body.evaluate(element => getComputedStyle(element).animationName)).toBe('agent-work')
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await expect(dots.first()).toHaveCSS('animation-name', 'none')
  await expect.poll(() => body.evaluate(element => getComputedStyle(element).animationName)).toBe('none')
  await expect(avatar.locator('[data-agent-state="running"]')).toBeVisible()
  await expect(avatar).toHaveAccessibleName('Team: Nova (working), Cosmo (failed), Atlas, Pixel, Sage, Bolt')
  if (kind === 'threads') {
    for (const width of [960, 390, 320]) {
      await page.setViewportSize({ width, height: 720 })
      await expect(working).toBeVisible()
      await expect(workingAvatar).toBeInViewport()
      const avatarBounds = (await workingAvatar.boundingBox())!
      const frameTop = (await composer.getByTestId('chat-composer').boundingBox())!.y
      expect(avatarBounds.y).toBeLessThan(frameTop)
      expect(avatarBounds.y + avatarBounds.height).toBeGreaterThan(frameTop)
      if (width === 960) await composer.screenshot({ path: path.join(shotDir, 'team-chat-typing-peek.png') })
    }
  }
  unavailable = true
  await expect(working).toHaveCount(0)
  await expect(avatar.locator('.agent-creature-working')).toHaveCount(0)
  unavailable = false; running = false
  members = [{ id: 'new', name: 'New teammate', avatar: 'Pixel', paused: false }, members[0]]
  await expect(avatar).toHaveAccessibleName('Team: New teammate, Nova')
  await expect(avatar.locator('[data-member-id]')).toHaveCount(2)
  await expect(avatar.locator('.team-avatar-more')).toHaveCount(0)
  await page.setViewportSize({ width: 375, height: 812 })
  await expect(avatar).toBeVisible()
  await expect(avatar).toHaveCSS('width', '32px')
  await page.screenshot({ path: path.join(shotDir, 'team-avatar-mobile.png') })
  members = []
  await expect(avatar).toHaveAccessibleName('Team: no members')
})
}
