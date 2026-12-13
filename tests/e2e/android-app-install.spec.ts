import { devices, expect as baseExpect, test, type Page } from '@playwright/test'
import { registerAgentTestUser } from './helpers/agent-user'

const expect = baseExpect.configure({ timeout: 15_000 })
const apiUrl = process.env.API_URL || 'http://localhost:8000'
const downloadUrl = 'https://github.com/Widev-e-U/Jait/releases/download/v1.2.3/Jait-1.2.3-android.apk'

test.beforeEach(async ({ page, request }) => {
  const username = `e2e-android-install-${crypto.randomUUID().slice(0, 8)}`
  const token = await registerAgentTestUser(request, apiUrl, username, 'e2e-test-password')
  await page.context().addCookies([{ name: 'jait_token', value: token, url: apiUrl, httpOnly: true, sameSite: 'Lax' }])
})

function installNotice(page: Page) {
  return page.getByRole('complementary', { name: 'Install Jait for Android' })
}

async function startDownload(page: Page, buttonName: string) {
  const download = page.waitForEvent('download')
  await page.getByRole('button', { name: buttonName, exact: true }).click()
  expect((await download).suggestedFilename()).toBe('Jait-1.2.3-android.apk')
}

test.describe('Android web install notice', () => {
  test.use({
    userAgent: devices['Pixel 5'].userAgent,
    viewport: { width: 390, height: 844 },
    hasTouch: true,
  })

  test('keeps Never show again through reload and leaves a searchable download in Settings', async ({ page }) => {
    await page.goto('/calendar')
    const notice = installNotice(page)
    await expect(notice).toBeVisible()
    const toolbarBottom = await page.locator('[data-app-header]').evaluate(header => header.getBoundingClientRect().bottom)
    const noticeTop = await notice.evaluate(element => element.getBoundingClientRect().top)
    expect(noticeTop).toBeGreaterThanOrEqual(toolbarBottom)
    await notice.getByRole('button', { name: 'Never show again' }).tap()
    await expect(notice).toBeHidden()

    await page.reload()
    await expect(page.getByRole('button', { name: 'Account menu' })).toBeVisible()
    await expect(notice).toBeHidden()

    await page.goto('/settings')
    await page.getByRole('searchbox', { name: 'Search settings' }).fill('Android app')
    await expect(page.getByRole('heading', { name: 'Android app', exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Download Android app' })).toBeVisible()
    await expect(notice).toBeHidden()
  })

  test('only shows once even if the user leaves without acting', async ({ page }) => {
    await page.goto('/calendar')
    await expect(installNotice(page)).toBeVisible()
    await page.reload()
    await expect(page.getByRole('button', { name: 'Account menu' })).toBeVisible()
    await expect(installNotice(page)).toBeHidden()
  })

  test('downloads the phone APK from the notice and can retry from Settings', async ({ page }) => {
    await page.route('**/api/mobile-update/check', route => route.fulfill({ json: { downloadUrl } }))
    await page.route(downloadUrl, route => route.fulfill({
      headers: { 'Content-Disposition': 'attachment; filename="Jait-1.2.3-android.apk"' },
      contentType: 'application/vnd.android.package-archive',
      body: 'Test download',
    }))
    await page.goto('/calendar')
    await expect(installNotice(page)).toBeVisible()
    await startDownload(page, 'Download app')
    await expect(installNotice(page)).toBeHidden()

    await page.route('**/api/mobile-update/check', route => route.fulfill({
      json: { downloadUrl: downloadUrl.replace('-android.apk', '-wear.apk') },
    }), { times: 1 })
    await page.goto('/settings')
    await page.getByRole('button', { name: 'Download Android app' }).click()
    await expect(page.getByText('The Android download is unavailable.', { exact: false })).toBeVisible()
    await expect(page.getByRole('link', { name: 'browse releases on GitHub' })).toBeVisible()
    await startDownload(page, 'Download Android app')
  })
})

test.describe('iOS web', () => {
  test.use({ userAgent: devices['iPhone 13'].userAgent, viewport: { width: 390, height: 844 } })

  test('does not get the Android install notice', async ({ page }) => {
    await page.goto('/calendar')
    await expect(page.getByRole('button', { name: 'Account menu' })).toBeVisible()
    await expect(installNotice(page)).toBeHidden()
  })
})
