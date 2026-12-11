import path from 'node:path'
import { test, expect } from '@playwright/test'

function at(daysAgo: number, hour: number, minute: number): string {
  const date = new Date()
  date.setDate(date.getDate() - daysAgo)
  date.setHours(hour, minute, 0, 0)
  return date.toISOString()
}

const members = [
  { id: 'captain', name: 'Captain Standup', avatar: 'Nova', role: 'Coordinator', persona: 'Coordinates the team' },
  { id: 'sir', name: 'Sir Push-a-Lot', avatar: 'Nova', role: 'Implementation', persona: 'Implements changes' },
]

function message(overrides: Record<string, unknown>) {
  return {
    roomId: 'messenger-style-room', kind: 'discussion', recipientIds: [], depth: 0,
    sender: { kind: 'agent', id: 'captain', name: 'Captain Standup', avatar: 'Nova' },
    ...overrides,
  }
}

test('team chat reuses the messenger grouping, dividers and attachments', async ({ page }) => {
  test.setTimeout(90_000)
  await page.setViewportSize({ width: 900, height: 820 })
  await page.route('**/api/auth/refresh', route => route.fulfill({ status: 401, json: {} }))
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.route('**/api/team-rooms/*', route => {
    const id = new URL(route.request().url()).pathname.split('/').pop()
    return route.fulfill({ json: {
      room: { id, name: 'Captain Standup · Team', rootAgentId: 'captain', goal: null },
      members,
      messages: [
        message({ id: 'm1', content: 'Yesterday\u2019s plan is wrapped up.', createdAt: at(1, 10, 0) }),
        message({ id: 'm2', content: 'Morning team \u2014 here is today\u2019s run.', createdAt: at(0, 9, 0) }),
        message({ id: 'm3', content: 'Second note in the same run.', createdAt: at(0, 9, 2) }),
        message({ id: 'm4', content: 'Got it, thanks.', createdAt: at(0, 9, 3), sender: { kind: 'user', id: 'jakob', name: 'Jakob', avatar: null } }),
        message({
          id: 'm5', content: 'Screenshot attached.', createdAt: at(0, 9, 4),
          attachments: [{ name: 'shot.png', mimeType: 'image/png', data: 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8Xw8AAwMCAO+ip1sAAAAASUVORK5CYII=' }],
        }),
        message({ id: 'm6', content: 'Acknowledged.', createdAt: at(0, 9, 6), sender: { kind: 'agent', id: 'sir', name: 'Sir Push-a-Lot', avatar: 'Nova' } }),
      ],
      deliveries: [],
    } })
  })
  await page.goto('/team-chat.html?roomId=messenger-style-room')

  const messages = page.getByTestId('team-message')
  await expect(messages).toHaveCount(6)

  // Messenger day dividers separate the days.
  const dividers = page.locator('[data-day-divider]')
  await expect(dividers).toHaveCount(2)
  await expect(dividers.nth(0)).toHaveText('Yesterday')
  await expect(dividers.nth(1)).toHaveText('Today')

  // The second message of Captain's run carries no avatar gutter content:
  // only the run opener shows avatar, sender name and time, like Messenger.
  await expect(messages.nth(0).locator('[data-avatar-gutter] > *')).toHaveCount(1)
  await expect(messages.nth(2).locator('[data-avatar-gutter] > *')).toHaveCount(0)

  // Image attachments render as image thumbnails, not file names.
  await expect(messages.nth(4).locator('img')).toBeVisible()

  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/team-chat-messenger-style.png'), fullPage: true })
})
