import { expect, test } from '@playwright/test'
import { resolve } from 'node:path'

const initialInventory = {
  branches: [
    { name: 'main', remote: false, head: 'a'.repeat(40) },
    { name: 'agent/review', remote: false, head: 'b'.repeat(40) },
    { name: 'feature/settings', remote: false, head: 'a'.repeat(40) },
    { name: 'origin/main', remote: true, head: 'a'.repeat(40) },
  ],
  worktrees: [
    { path: '/repo', branch: 'main', current: true },
    { path: '/home/jakob/worktrees/agent-review', branch: 'agent/review', current: false },
  ],
}

for (const mobile of [false, true]) {
  test(`shows branches, worktrees, and live changes on ${mobile ? 'mobile' : 'desktop'}`, async ({ page }) => {
    if (mobile) {
      await page.setViewportSize({ width: 390, height: 844 })
      await page.emulateMedia({ reducedMotion: 'reduce' })
    } else await page.setViewportSize({ width: 800, height: 900 })

    let changed = false
    const remoteActions: string[] = []
    let currentBranch = 'main'
    await page.route('**/api/**', async (route) => {
      const path = new URL(route.request().url()).pathname
      if (path === '/api/git/inventory') {
        return route.fulfill({ json: {
          ...initialInventory,
          worktrees: initialInventory.worktrees.map((worktree) => worktree.current ? { ...worktree, branch: currentBranch } : worktree),
        } })
      }
      if (path === '/api/git/status') {
        return route.fulfill({ json: {
          branch: currentBranch,
          index: { files: [], insertions: 0, deletions: 0 },
          workingTree: { files: changed ? [{ path: 'src/agent-update.ts', status: 'M', insertions: 5, deletions: 1 }] : [], insertions: changed ? 5 : 0, deletions: changed ? 1 : 0 },
          aheadCount: 0,
          behindCount: 0,
        } })
      }
      if (path === '/api/git/fetch' || path === '/api/git/pull') {
        remoteActions.push(path)
        if (path.endsWith('/fetch')) expect(route.request().postDataJSON()).toEqual({ cwd: '/repo', all: true })
        return route.fulfill({ json: { ok: true } })
      }
      if (path === '/api/git/generate-commit-message') {
        expect(route.request().postDataJSON()).toMatchObject({ provider: 'codex' })
        return route.fulfill({ json: { message: 'Update agent source' } })
      }
      if (path === '/api/git/checkout') {
        expect(route.request().postDataJSON()).toEqual({ cwd: '/repo', branch: 'feature/settings', localBranch: true })
        currentBranch = 'feature/settings'
        return route.fulfill({ json: { ok: true } })
      }
      return route.fulfill({ json: { entries: [] } })
    })
    await page.goto(`/src/e2e-fixtures/editor-panel.html?git${mobile ? '&mobile' : ''}`)
    const branchMenu = page.getByRole('button', { name: 'Select branch (main)', exact: true })
    const repository = page.getByRole('region', { name: 'Branches and worktrees' })
    await expect(branchMenu).toBeVisible()
    await expect(repository).toHaveCount(0)
    await branchMenu.focus()
    await page.keyboard.press('Enter')
    await expect(page.getByRole('menuitem', { name: 'agent/review In use' })).toBeDisabled()
    await expect(page.getByRole('menuitem', { name: 'main Current' })).toBeDisabled()
    if (!mobile) {
      await page.screenshot({ path: resolve(__dirname, '../../.jait/shots/source-control-branch-menu.png') })
    }
    await page.getByRole('menuitem', { name: 'Fetch all remotes' }).click()
    await expect.poll(() => remoteActions).toContain('/api/git/fetch')
    await branchMenu.click()
    await page.getByRole('menuitem', { name: 'Pull', exact: true }).click()
    await expect.poll(() => remoteActions).toContain('/api/git/pull')

    await branchMenu.click()
    await page.getByRole('menuitem', { name: 'Show branches & worktrees' }).click()
    await expect(repository).toContainText('Branches · 4')
    await expect(repository).toContainText('Worktrees · 2')
    const worktreePath = repository.getByText('/home/jakob/worktrees/agent-review', { exact: true })
    await worktreePath.scrollIntoViewIfNeeded()
    await expect(worktreePath).toBeInViewport()
    if (!mobile) {
      await page.screenshot({ path: resolve(__dirname, '../../.jait/shots/source-control-worktrees.png') })
    }
    const mode = repository.getByRole('combobox', { name: 'Create', exact: true })
    await mode.click()
    await page.getByRole('option', { name: 'Worktree with new branch' }).click()
    await expect(mode).toHaveText('Worktree with new branch')
    await mode.press('Enter')
    await page.getByRole('option', { name: 'Branch and switch' }).click()
    await expect(mode).toHaveText('Branch and switch')
    await repository.getByRole('button', { name: /Branches.*Worktrees/ }).click()
    await expect(branchMenu).toBeFocused()

    changed = true
    await expect(page.getByText(/agent-update\.ts/).first()).toBeVisible({ timeout: 10_000 })
    const generateMessage = page.getByRole('button', { name: /Generate commit message with codex/i })
    await expect(generateMessage).toBeEnabled()
    if (!mobile) {
      await page.screenshot({ path: resolve(__dirname, '../../.jait/shots/source-control-provider-icon.png') })
    }
    await generateMessage.click()
    await expect(page.getByPlaceholder('Commit message')).toHaveValue('Update agent source')

    await branchMenu.click()
    await page.getByRole('menuitem', { name: 'feature/settings', exact: true }).click()
    await expect(page.getByRole('button', { name: 'Select branch (feature/settings)', exact: true })).toBeVisible()
  })
}
