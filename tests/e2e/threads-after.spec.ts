import path from 'node:path'
import { test, expect } from '@playwright/test'

// The Threads header must not carry the skills chip, and no runtime or
// provider line may render under the composer. The fixture passes runtime
// data in on purpose, so its absence here proves the line stays removed.
test('threads view has no skills chip or runtime line under the composer', async ({ page }) => {
  test.setTimeout(90_000)
  await page.setViewportSize({ width: 1400, height: 900 })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.route('**/api/auth/refresh', route => route.fulfill({ status: 401, json: {} }))
  await page.goto('/src/e2e-fixtures/threads-after.html')

  const fixture = page.getByTestId('threads-fixture')
  await expect(fixture).toContainText('Fix thread lag and tidy the composer')
  await expect(fixture).toContainText('worktree-threads-cleanup')
  await expect(fixture).toContainText('Send a follow-up message...')

  const text = await fixture.innerText()
  expect(text).not.toContain('Skills:')
  expect(text).not.toContain('Gateway machine')

  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/threads-after.png'), fullPage: true })
})
