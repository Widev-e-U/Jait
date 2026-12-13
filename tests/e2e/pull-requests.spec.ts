import { expect, test } from '@playwright/test'

const summary = {
  number: 42, title: 'Add release review checklist', state: 'OPEN',
  author: { login: 'sample-dev' }, baseBranch: 'main', headBranch: 'release-checklist-'.repeat(6),
  isDraft: false, additions: 28, deletions: 4, changedFiles: 2,
  updatedAt: '2026-12-10T10:25:00.000Z', labels: [], checks: [],
}
const detail = {
  ...summary,
  body: 'Adds a checklist for deployment, verification, and rollback.',
  comments: [], reviews: [], commits: [], files: [],
}
const requestsPath = '**/api/repos/release-tools/pull-requests'

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
  await page.route(`${requestsPath}?*`, route => route.fulfill({ json: { pullRequests: [summary] } }))
  await page.route(`${requestsPath}/42`, route => route.fulfill({ json: { pullRequest: detail } }))
})

test('pull request tabs stay readable and Back restores focus on a phone', async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 640 })
  await page.goto('/src/e2e-fixtures/pull-requests.html')
  const row = page.getByRole('button', { name: /#42 Add release review checklist/ })
  await row.focus()
  await page.keyboard.press('Enter')
  const back = page.getByRole('button', { name: 'Pull requests', exact: true })
  await expect(back).toBeFocused()
  await expect(page.getByRole('tab', { name: 'Conversation' })).toBeVisible()
  await expect(page.getByRole('tab', { name: 'Changes 2' })).toBeVisible()
  const pane = page.getByRole('main')
  expect(await pane.evaluate(element => element.scrollWidth)).toBe(await pane.evaluate(element => element.clientWidth))
  await pane.evaluate(element => { element.scrollTop = element.scrollHeight })
  await expect(back).toBeInViewport()
  await back.click()
  await expect(row).toBeFocused()
})

test('a failed patch stays available for an explicit retry', async ({ page }) => {
  let requests = 0
  await page.route(`${requestsPath}/42/diff`, async route => {
    requests += 1
    if (requests === 1) return route.fulfill({ status: 503 })
    return route.fulfill({ json: { patch: '+Check deployment status', truncated: false } })
  })
  await page.goto('/src/e2e-fixtures/pull-requests.html')
  await page.getByRole('tab', { name: 'Changes 2' }).click()
  const retry = page.getByRole('button', { name: 'Retry patch' })
  await expect(retry).toBeVisible()
  await page.getByRole('tab', { name: 'Conversation' }).click()
  await page.getByRole('tab', { name: 'Changes 2' }).click()
  await expect(retry).toBeVisible()
  expect(requests).toBe(1)
  await retry.click()
  await expect(page.getByText('+Check deployment status')).toBeVisible()
  expect(requests).toBe(2)
})
