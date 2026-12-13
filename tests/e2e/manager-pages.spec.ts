import { registerTestUser } from './helpers/agent-user'
import { test, expect } from '@playwright/test'

const API_URL = process.env.API_URL || 'http://127.0.0.1:8100'

test('manager pages have separate routes and keep server saved agents', async ({ page, request }) => {
  const registration = await registerTestUser(request, API_URL, {
    data: { username: `manager-pages-${Date.now()}`, password: 'manager-pages-test-password' },
  })
  expect(registration.ok()).toBeTruthy()
  const { access_token: token } = await registration.json()
  await page.context().addCookies([{ name: 'jait_token', value: token, url: API_URL, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ token, api }) => {
    localStorage.setItem('jait-auth-token', token)
    sessionStorage.setItem('jait-auth-token', token)
    localStorage.setItem('token', token)
    localStorage.setItem('jait-gateway-url', api)
  }, { token, api: API_URL })

  for (let attempt = 0; attempt < 2; attempt++) {
    await page.goto('/agents', { waitUntil: 'domcontentloaded', timeout: 60_000 })
    try {
      await expect(page.getByRole('button', { name: 'New agent' })).toBeVisible({ timeout: 20_000 })
      break
    } catch (error) {
      if (attempt === 1) throw error
    }
  }
  const mainNav = page.getByRole('navigation', { name: 'Main navigation' })
  await expect(mainNav.getByRole('button', { name: 'Chat', exact: true })).toBeVisible()
  await expect(mainNav.getByRole('button', { name: 'Threads', exact: true })).toBeVisible()
  await expect(mainNav.getByRole('button', { name: 'Agents', exact: true })).toBeVisible()
  await expect(page.locator('header').getByText('Pull Requests')).toHaveCount(0)

  await page.addLocatorHandler(page.getByRole('heading', { name: 'Set up your first project', exact: true }), async () => { await page.getByRole('button', { name: 'Skip for now', exact: true }).click() })
  await page.addLocatorHandler(page.getByText('A node needs your permission', { exact: true }), async () => { await page.getByRole('button', { name: 'Dismiss', exact: true }).click() })
  await page.getByRole('button', { name: 'Threads', exact: true }).click()
  await expect(page).toHaveURL(/\/threads$/)
  await page.getByRole('button', { name: 'Agents', exact: true }).click()
  await expect(page).toHaveURL(/\/agents$/)
  await page.getByRole('button', { name: 'New agent' }).click()
  await page.getByRole('textbox', { name: 'Name', exact: true }).fill('Researcher')
  await page.getByRole('textbox', { name: 'Role and responsibilities' }).fill('Research web topics and write reports')
  await Promise.all([
    page.waitForResponse((response) => response.url().includes('/api/persona-agents/') && response.request().method() === 'PUT' && response.ok() && response.request().postData()?.includes('Researcher') === true),
    page.getByRole('button', { name: 'Create agent', exact: true }).click(),
  ])
  await expect(page.getByRole('heading', { name: 'Researcher', exact: true })).toBeVisible()
  const sections = page.getByRole('navigation', { name: 'Agent sections' })
  await expect(sections.getByRole('button', { name: 'Skills' })).toBeVisible()
  await sections.getByRole('button', { name: 'Tasks & runs' }).click()
  await page.getByRole('button', { name: 'New task', exact: true }).click()
  await page.getByRole('textbox', { name: 'Task name' }).fill('Weekly brief')
  await page.getByRole('textbox', { name: 'Task instructions' }).fill('Summarize the most important updates')
  await page.getByRole('combobox', { name: 'Schedule', exact: true }).click()
  await page.getByRole('option', { name: 'Custom schedule' }).click()
  await page.getByRole('textbox', { name: 'Cron expression' }).fill('0 9 * * 1')
  await Promise.all([
    page.waitForResponse((response) => response.url().endsWith('/api/jobs') && response.request().method() === 'POST' && response.ok()),
    page.getByRole('button', { name: 'Add task' }).click(),
  ])
  await expect(page.getByText('Weekly brief', { exact: true })).toBeVisible()
  await page.reload()
  await expect(page.getByRole('button', { name: 'Open Researcher', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Open Researcher', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Researcher', exact: true })).toBeVisible()
  await sections.getByRole('button', { name: 'Tasks & runs' }).click()
  await expect(page.getByText('Weekly brief', { exact: true })).toBeVisible()

  await mainNav.getByRole('button', { name: 'Chat', exact: true }).click()
  await expect(page).toHaveURL(/\/$/)
  await mainNav.getByRole('button', { name: 'Agents', exact: true }).click()
  await expect(page).toHaveURL(/\/agents$/)
})
