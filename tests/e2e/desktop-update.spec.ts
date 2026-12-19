import { expect, test } from '@playwright/test'
import { mkdir } from 'node:fs/promises'
import path from 'node:path'

test('desktop update spins, reports progress, and can be retried after installation fails', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 640 })
  await page.emulateMedia({ reducedMotion: 'no-preference' })
  await page.addInitScript(() => {
    localStorage.setItem('jait.navigationSidebarCollapsed', 'false')
    Object.assign(window, {
      jaitDesktop: {
        getInfo: async () => ({ appVersion: '1.0.0' }),
        checkForUpdate: async () => ({ updateAvailable: true, version: '2.0.0' }),
        onUpdateEvent: (name: string, callback: (event: Event, data: unknown) => void) => {
          const listener = (event: Event) => callback(event, (event as CustomEvent).detail)
          window.addEventListener(`updater:${name}`, listener)
          return () => window.removeEventListener(`updater:${name}`, listener)
        },
        downloadUpdate: () => new Promise(resolve => {
          window.addEventListener('updater:finish-download', () => resolve({ ok: true }), { once: true })
        }),
        installUpdate: () => new Promise(resolve => {
          window.addEventListener('updater:fail-install', () => {
            resolve({ ok: false, error: 'Test installer failed' })
          }, { once: true })
        }),
      },
    })
  })
  await page.route('**/fixture-updater/health', route => route.fulfill({ json: { version: '1.0.0' } }))
  await page.route('**/fixture-updater/api/update/changelog?*', route => route.fulfill({ json: { releases: [] } }))
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/sidebar-overflow.tsx'))

  const sidebar = page.getByRole('complementary', { name: 'Workspace sidebar' })
  const update = sidebar.getByRole('button', { name: 'Update to v2.0.0' })
  await update.click()
  const downloading = sidebar.getByRole('button', { name: 'Downloading update…' })
  await expect(downloading).toBeDisabled()
  await expect(downloading.locator('svg')).toHaveCSS('animation-name', 'spin')

  await page.evaluate(() => window.dispatchEvent(new CustomEvent('updater:download-progress', {
    detail: { percent: 0, total: null },
  })))
  await expect(downloading).toBeDisabled()
  await page.evaluate(() => window.dispatchEvent(new CustomEvent('updater:download-progress', {
    detail: { percent: 42.8, total: 1000 },
  })))
  const progress = sidebar.getByRole('button', { name: 'Downloading 42%' })
  await expect(progress).toBeDisabled()
  await expect(progress).toHaveText('Downloading 42%')
  await expect(progress).toHaveCSS('opacity', '1')

  await sidebar.getByRole('button', { name: 'Collapse sidebar' }).click()
  await expect(progress).toBeInViewport()
  const ring = progress.getByTestId('sidebar-update-progress-ring')
  await expect(ring).toBeVisible()
  await expect(ring).toHaveText('42%')
  await expect(ring.locator('svg')).not.toHaveCSS('animation-name', 'spin')


  if (process.env.JAIT_CAPTURE_DESKTOP_UPDATE === '1') {
    const shots = path.resolve(__dirname, '../../.jait/shots')
    await mkdir(shots, { recursive: true })
    await sidebar.screenshot({ path: path.join(shots, 'desktop-update-progress.png') })
  }
  await page.evaluate(() => window.dispatchEvent(new Event('updater:finish-download')))
  const installing = sidebar.getByRole('button', { name: 'Installing update…' })
  await expect(installing).toBeDisabled()
  await expect(installing.locator('svg')).toHaveCSS('animation-name', 'spin')

  await page.evaluate(() => window.dispatchEvent(new Event('updater:fail-install')))
  await expect(page.getByText('Test installer failed')).toBeVisible()
  await update.click()
  await expect(downloading).toBeDisabled()
})
