import { expect, test } from '@playwright/test'

test('web notifications stack down from the top right and can be dismissed independently', async ({ page }) => {
  await page.goto('/src/e2e-fixtures/notification-deck.html')
  await page.getByRole('button', { name: 'Add notifications' }).click()
  const cards = page.locator('[data-sonner-toast]')
  await expect(cards).toHaveCount(3)
  await expect(cards.first()).toHaveAttribute('data-expanded', 'true')
  await expect.poll(() => cards.evaluateAll(elements => {
    const boxes = elements.map(element => element.getBoundingClientRect())
    return Math.abs(boxes[0].top - 16) < 1
      && boxes.every((box, index) => Math.abs(window.innerWidth - box.right - 16) < 1
        && (index === 0 || Math.abs(box.top - boxes[index - 1].bottom - 8) < 1))
  })).toBe(true)
  const first = cards.filter({ hasText: 'First notification' })
  await expect(first.getByRole('button', { name: 'Mark as read' })).toBeVisible()
  await expect(first.getByRole('button', { name: 'Open' })).toBeVisible()
  await cards.filter({ hasText: 'Second notification' }).getByRole('button', { name: 'Close toast' }).click()
  await expect(cards).toHaveCount(2)
})


test('progress stays in the stack until the operation completes', async ({ page }) => {
  await page.clock.install()
  await page.goto('/src/e2e-fixtures/notification-deck.html')
  await page.getByRole('button', { name: 'Start backup' }).click()
  const progress = page.locator('[data-sonner-toast]').filter({ hasText: 'Backing up workspace' })
  await expect(progress).toBeVisible()
  await page.clock.fastForward(10_000)
  await expect(progress).toBeVisible()
  await page.getByRole('button', { name: 'Finish backup' }).click()
  await expect(page.locator('[data-sonner-toast]').filter({ hasText: 'Backup finished' })).toBeVisible()
  await expect(progress).toHaveCount(0)
  await page.clock.fastForward(1_000)
  await expect(page.locator('[data-sonner-toast]')).toHaveCount(0)
})
