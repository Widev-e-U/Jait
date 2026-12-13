import { expect, test } from '@playwright/test'
import path from 'node:path'

const timestamp = '2026-01-15T12:00:00Z'
const repo = {
  id: 'release-tools', name: 'Release Tools', defaultBranch: 'main', localPath: '/workspace/release-tools',
  userId: 'fixture-user', deviceId: null, githubUrl: null, strategy: null, createdAt: timestamp, updatedAt: timestamp,
}
const firstTask = 'Write the release checklist and verify the rollback steps'
const plan = {
  id: 'release-plan', repoId: repo.id, userId: repo.userId, status: 'active',
  title: 'Release preparation with smoke testing, rollback, and verification', createdAt: timestamp, updatedAt: timestamp,
  tasks: [
    { id: 'checklist', title: firstTask, description: 'Document the release steps.', status: 'approved' },
    { id: 'verify', title: 'Verify the staged artifacts across supported environments', description: 'Review the artifacts.', status: 'approved', dependsOn: ['checklist'] },
  ],
}

for (const viewport of [{ width: 360, height: 740 }, { width: 1440, height: 900 }]) {
  const mobile = viewport.width < 600
  const layout = mobile ? 'mobile' : 'desktop'
  test(`Threads sidebar and Plans fit the ${layout} viewport`, async ({ page }) => {
    test.skip(test.info().project.name !== 'chromium', 'Tests set both viewport sizes explicitly')
    await page.setViewportSize(viewport)
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await page.addInitScript(() => {
      localStorage.setItem('jait-auth-token', 'fixture-token')
      localStorage.setItem('jait-gateway-url', window.location.origin)
    })
    await page.routeWebSocket(() => true, () => {})
    await page.route('**/api/**', async (route) => {
      const { pathname } = new URL(route.request().url())
      const responses: Record<string, unknown> = {
        '/api/auth/status': { authenticated: true, setupRequired: false },
        '/api/auth/me': { id: repo.userId, username: 'Fixture' },
        '/api/secrets/requests': { requests: [] },
        '/api/user-questions/requests': { requests: [] },
        '/api/filesystem/nodes': { nodes: [] },
        '/api/repos': { repos: [repo] },
        '/api/threads': { threads: [], hasMore: false },
        '/api/providers': { providers: [], remoteProviders: [] },
        [`/api/repos/${repo.id}/plans`]: { plans: [plan] },
        [`/api/repos/${repo.id}/strategy`]: { strategy: 'Validate the release before rollout.' },
        '/api/plan-runs': { runs: [] },
      }
      const json = responses[pathname]
      await route.fulfill(json === undefined ? { status: 404, json: {} } : { json })
    })
    await page.goto('/threads')
    await expect(page.getByRole('heading', { name: 'What do you want to build?' })).toBeVisible({ timeout: 20_000 })
    const action = page.getByRole('button', { name: `Actions for ${repo.name}` })
    await expect(action).toHaveCount(0)

    const openNavigation = () => page.getByRole('button', { name: 'Open menu' }).click()
    if (mobile) await openNavigation()
    const tools = page.getByRole('navigation', { name: mobile ? 'Thread tools' : 'Workspace tools' })
    await expect(tools.getByRole('button', { name: 'Strategy' })).toBeEnabled()
    await expect(tools.getByRole('button', { name: 'Plans' })).toBeEnabled()
    await tools.getByRole('button', { name: 'Repositories' }).click()
    await expect(action).toBeVisible()
    const targetSize = mobile ? '44px' : '36px'
    await expect(action).toHaveCSS('width', targetSize)
    await expect(action).toHaveCSS('height', targetSize)
    if (mobile) await action.click()
    else {
      await action.focus()
      await action.press('Enter')
    }
    const menu = page.getByRole('menu')
    await expect(menu.getByRole('menuitem', { name: 'Strategy' })).toBeVisible()
    await expect(menu.getByRole('menuitem', { name: 'Remove repository' })).toBeVisible()
    await page.screenshot({ path: path.resolve(__dirname, `../../.jait/shots/threads-repositories-${layout}.png`), animations: 'disabled' })
    await menu.getByRole('menuitem', { name: 'Plans' }).click()

    const dialog = page.getByRole('dialog', { name: /^Plans/ })
    await expect(dialog.getByText(firstTask)).toBeVisible()
    await expect(dialog.getByRole('button', { name: 'Run workflow' })).toBeVisible()
    await dialog.getByRole('combobox', { name: 'Plan' }).click()
    const option = page.getByRole('option', { name: new RegExp(plan.title) })
    await expect(option).toBeInViewport()
    await option.click()
    const title = await dialog.getByText(firstTask).boundingBox()
    const close = dialog.locator('[data-slot="dialog-close"]')
    const progress = await dialog.getByText('0/2 done').boundingBox()
    const closeBox = await close.boundingBox()
    expect(title!.width).toBeGreaterThan(140)
    expect(progress!.x + progress!.width).toBeLessThan(closeBox!.x)
    expect(await dialog.evaluate(element => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
    await page.screenshot({ path: path.resolve(__dirname, `../../.jait/shots/threads-plans-${layout}.png`), animations: 'disabled' })
    await close.click()
    await expect(dialog).toBeHidden()

    if (mobile) await openNavigation()
    await tools.getByRole('button', { name: 'Plans' }).click()
    await expect(dialog.getByText(firstTask)).toBeVisible()
  })
}
