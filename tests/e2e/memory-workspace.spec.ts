import { resolve } from 'node:path'
import { expect, test } from '@playwright/test'

const fixture = '/src/e2e-fixtures/memory-workspace.html'
const shots = resolve(__dirname, '../../.jait/shots')
const timestamp = '2026-10-16T12:00:00Z'
const snapshot = {
  reminders: [{
    id: 'release-note', content: 'Keep release notes concise and link to the relevant changes.',
    status: 'active', tags: '["writing","releases"]', updatedAt: timestamp, createdAt: timestamp,
  }],
  projects: [{ id: 'reports', title: 'Release reports', rootPath: '/projects/release-reports', reminderCount: 1, sessions: [] }],
  hasMoreProjects: false,
  threads: [],
}

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    localStorage.setItem('jait-auth-token', 'memory-fixture')
    localStorage.setItem('jait-gateway-url', window.location.origin)
  })
  await page.route('**/api/auth/me', route => route.fulfill({ json: { id: 'memory-user' } }))
  await page.route('**/api/auth/settings', route => route.fulfill({ json: {} }))
})

test.describe('Memory on touch screens', () => {
  test.use({ hasTouch: true })

  test('all sections fit and Secrets can recover independently', async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 760 })
    let memoryRequests = 0
    let secretRequests = 0
    const submittedSecrets: unknown[] = []
    await page.route('**/api/reminders?**', route => {
      memoryRequests++
      return route.fulfill({ json: snapshot })
    })
    await page.route('**/api/secrets', route => {
      if (route.request().method() === 'POST') {
        submittedSecrets.push(route.request().postDataJSON())
        return route.fulfill({ json: { secret: { id: 'preview', label: 'Preview server', type: 'ssh-password', key: 'preview@example.test:22' } } })
      }
      secretRequests++
      return secretRequests === 1
        ? route.fulfill({ status: 503 })
        : route.fulfill({ json: { secrets: [{ id: 'reports', label: 'Reporting API', key: 'reports', type: 'api-key' }] } })
    })
    await page.goto(fixture)
    await expect(page.getByRole('textbox', { name: 'Memory content' })).toHaveValue(snapshot.reminders[0].content)
    const tabs = page.getByRole('tablist', { name: 'Memory sections' }).getByRole('tab')
    await expect(tabs).toHaveCount(6)
    for (const tab of await tabs.all()) {
      const target = await tab.boundingBox()
      expect(target?.height).toBeGreaterThanOrEqual(44)
      await expect(tab).toBeInViewport({ ratio: 1 })
    }
    await page.getByRole('tab', { name: 'Projects & chats' }).tap()
    await expect(page.getByText('Release reports')).toBeVisible()
    await page.getByRole('tab', { name: 'Threads' }).tap()
    await expect(page.getByText('No past threads yet')).toBeVisible()
    expect(memoryRequests).toBe(1)
    expect(secretRequests).toBe(0)

    await page.getByRole('tab', { name: 'Secrets' }).tap()
    await expect(page.getByRole('alert')).toHaveText(/Could not load saved secrets/)
    await expect(page.getByText('No saved secrets')).toHaveCount(0)
    await page.getByRole('button', { name: 'Retry' }).tap()
    await expect(page.getByRole('button', { name: 'Delete Reporting API' })).toBeVisible()
    await expect(page.getByRole('alert')).toHaveCount(0)
    expect(memoryRequests).toBe(1)
    expect(secretRequests).toBe(2)
    await page.setViewportSize({ width: 390, height: 820 })
    await page.screenshot({ path: resolve(shots, 'memory-workspace-mobile.png') })
    await page.getByLabel('Label', { exact: true }).fill('Preview server')
    await page.getByLabel('SSH connection').fill('preview@example.test:22')
    const password = page.getByLabel('Password', { exact: true })
    await password.fill('fixture-only')
    await password.press('Enter')
    await expect(page.getByRole('button', { name: 'Delete Preview server' })).toBeVisible()
    expect(submittedSecrets).toEqual([{ type: 'ssh-password', label: 'Preview server', key: 'preview@example.test:22', value: 'fixture-only' }])
    await expect(password).toHaveValue('')
  })
})

test('keyboard users can switch sections while memory data loads', async ({ page }) => {
  await page.setViewportSize({ width: 1152, height: 760 })
  let releaseSnapshot!: () => void
  const pendingSnapshot = new Promise<void>(resolve => { releaseSnapshot = resolve })
  await page.route('**/api/reminders?**', async route => {
    await pendingSnapshot
    await route.fulfill({ json: snapshot })
  })
  await page.goto(fixture)
  await expect(page.getByRole('status')).toHaveText('Loading memories…')
  const memories = page.getByRole('tab', { name: 'Memories' })
  await expect(page.getByRole('tab', { name: 'Meetings' })).toBeVisible()
  await memories.focus()
  await page.keyboard.press('End')
  await expect(page.getByRole('tab', { name: 'Biometric data' })).toHaveAttribute('aria-selected', 'true')
  await page.keyboard.press('Home')
  await expect(memories).toHaveAttribute('aria-selected', 'true')
  releaseSnapshot()
  await expect(page.getByRole('textbox', { name: 'Memory content' })).toHaveValue(snapshot.reminders[0].content)
  await page.screenshot({ path: resolve(shots, 'memory-workspace-desktop.png') })
})

test('meeting Markdown gives temporary feedback on the copy button', async ({ page }) => {
  const entry = { id: 'release-meeting', path: 'Meetings/2026/10/Release planning.md', startedAt: timestamp }
  const markdown = '# Release planning\n\n- Update the release notes.'
  await page.addInitScript(() => {
    let copiedText = ''
    Object.defineProperty(navigator, 'clipboard', { value: {
      writeText: async (text: string) => { copiedText = text },
      readText: async () => copiedText,
    } })
  })
  await page.route('**/api/meeting-recordings/notes', route => route.fulfill({ json: [entry] }))
  await page.route(`**/api/meeting-recordings/notes/${entry.id}`, route => route.fulfill({ json: { ...entry, markdown, revision: 1 } }))
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.goto(`${fixture}?meeting=${entry.id}`)
  const note = page.getByRole('region', { name: 'Meeting note' })
  const copy = note.getByRole('button', { name: 'Copy Markdown' })
  await expect(copy).toBeVisible()
  await page.clock.install()
  await copy.press('Enter')
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(markdown)
  await expect(note.getByRole('status')).toHaveText('Copied')
  await expect(copy.getByText('Copied', { exact: true })).toHaveCSS('opacity', '1')
  await expect(note.getByText('Markdown copied', { exact: true })).toHaveCount(0)

  await page.clock.fastForward(1600)
  await expect(note.getByRole('status')).toBeEmpty()
  await expect(copy.getByText('Copy Markdown', { exact: true })).toHaveCSS('opacity', '1')

  await note.getByRole('button', { name: 'Edit', exact: true }).click()
  const draft = '# Updated release planning'
  await note.getByRole('textbox', { name: 'Meeting Markdown' }).fill(draft)
  await copy.click()
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(draft)
  await expect(note.getByRole('status')).toHaveText('Copied')
})
