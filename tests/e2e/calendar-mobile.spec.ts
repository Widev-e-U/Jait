import path from 'node:path'
import { expect, test } from '@playwright/test'

test('month view fits a phone and shows selected day events', async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 })
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
  const today = new Date()
  const start = new Date(today.getFullYear(), today.getMonth(), 15, 12).toISOString()
  await page.route('**/api/calendar/**', route => route.fulfill({ json: route.request().url().includes('/accounts')
    ? { accounts: [{ id: 'cal', provider: 'google', displayName: 'Calendar', email: 'test@example.com' }] }
    : { events: [{ id: 'event', calendarId: 'cal', calendarName: 'Calendar', title: 'An event with a long descriptive title', start, end: start, allDay: false }] } }))
  await page.goto('/src/e2e-fixtures/calendar-mobile.html')
  const day = page.getByRole('button', { name: /15, .*1 event/ })
  await expect(day).toBeVisible()
  await day.click()
  await expect(page.locator('p').getByText('An event with a long descriptive title')).toBeVisible()
  await expect(day).toHaveAttribute('aria-pressed', 'true')
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
})


test('calendar opens by default and centers today on desktop', async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 800 })
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
  await page.route('**/api/calendar/**', route => route.fulfill({ json: route.request().url().includes('/accounts')
    ? { accounts: [{ id: 'cal', provider: 'google', displayName: 'Calendar', email: 'test@example.com' }] }
    : { events: [] } }))
  await page.goto('/src/e2e-fixtures/calendar-mobile.html')
  await expect(page.getByRole('button', { name: 'Today', exact: true })).toBeVisible()
  const today = page.locator('span.rounded-full.bg-primary:visible').filter({ hasText: new RegExp(`^${new Date().getDate()}$`) }).first()
  await expect(today).toBeVisible()
  await expect(today).toHaveCSS('display', 'flex')
  await expect(today).toHaveCSS('justify-content', 'center')
  await expect(today).toHaveCSS('align-items', 'center')
  const list = page.getByRole('button', { name: 'List', exact: true })
  await list.click()
  await expect(list).toHaveAttribute('aria-pressed', 'true')
  await expect(page.getByRole('button', { name: 'Today', exact: true })).toBeHidden()
})


test('calendar offers a retry when events fail to load', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
  await page.route('**/api/calendar/accounts', route => route.fulfill({ json: {
    accounts: [{ id: 'cal', provider: 'google', displayName: 'Calendar' }],
  } }))
  await page.route('**/api/calendar/events?*', route => route.fulfill({ json: { events: [] } }))
  await page.route('**/api/calendar/events?*', route => route.fulfill({ status: 503, json: { error: 'Calendar is unavailable' } }), { times: 1 })
  await page.goto('/src/e2e-fixtures/calendar-mobile.html')
  await expect(page.getByRole('alert')).toContainText('Calendar is unavailable')
  await page.getByRole('button', { name: 'Retry' }).click()
  await expect(page.getByRole('alert')).toBeHidden()
  await expect(page.getByRole('button', { name: 'Refresh events' })).toBeEnabled()
})

test('desktop calendar opens the full agenda for a crowded day', async ({ page }) => {
  await page.setViewportSize({ width: 1140, height: 1080 })
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
  const today = new Date()
  const start = new Date(today.getFullYear(), today.getMonth(), 15, 12).toISOString()
  const events = ['Design review', 'Project check-in', 'Release planning'].map((title, index) => ({
    id: `event-${index}`, calendarId: 'cal', calendarName: 'Calendar', title, start, end: start, allDay: false,
  }))
  await page.route('**/api/calendar/**', route => route.fulfill({ json: route.request().url().includes('/accounts')
    ? { accounts: [{ id: 'cal', provider: 'google', displayName: 'Work calendar' }] }
    : { events } }))
  await page.goto('/src/e2e-fixtures/calendar-mobile.html')
  const day = page.getByRole('button', { name: /15, .*3 events/ })
  await expect(day.getByText('+1 more', { exact: true })).toBeVisible()
  await day.focus()
  await page.keyboard.press('Enter')
  await expect(day).toHaveAttribute('aria-pressed', 'true')
  await expect(day).toBeFocused()
  const agenda = page.getByRole('region', { name: 'Day agenda' })
  await expect(agenda.getByText('Release planning', { exact: true })).toBeVisible()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/calendar-day-desktop.png') })
  await page.getByRole('button', { name: 'Today', exact: true }).click()
  await expect(page.locator('button[aria-current="date"]')).toHaveAttribute('aria-pressed', 'true')
})
