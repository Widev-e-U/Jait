import path from 'node:path'
import { expect, test } from '@playwright/test'

for (const width of [390, 1280]) {
  test(`a running loop keeps its status when progress is unconfirmed at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 850 })
    await page.goto('/src/e2e-fixtures/chat-loop.html?unconfirmed')
    const card = page.getByTestId('loop-goal-card')
    await expect(card.getByRole('status')).toHaveText('Running')
    await expect(card.getByText('Progress unconfirmed', { exact: true })).toBeVisible()
    await expect(card.locator('[data-live]')).toBeVisible()
    if (width === 1280) await card.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-loop-progress-unconfirmed.png'), animations: 'disabled' })

    await card.getByRole('button', { name: /Review milestones/ }).click()
    const details = page.getByRole('dialog', { name: 'Milestones', exact: true })
    await expect(details.getByText('Progress was not confirmed in the last 5 checkpoints.')).toBeVisible()
    await details.getByRole('button', { name: 'Pause goal loop' }).click()
    await expect(card.getByRole('status')).toHaveText('paused')
    await expect(card.getByText('Progress unconfirmed', { exact: true })).toHaveCount(0)
  })
}

test('a branching chat keeps its loading indicator before the title as a loop starts', async ({ page }) => {
  await page.goto('/src/e2e-fixtures/chat-loop.html?starting')
  const rows = page.locator('main > div').first()
  const parentRow = rows.locator(':scope > div').first()
  const title = parentRow.getByText('Network inventory', { exact: true })
  const initialSpinner = parentRow.locator('svg.animate-spin')
  await expect(initialSpinner).toBeVisible()
  expect((await initialSpinner.boundingBox())!.x).toBeLessThan((await title.boundingBox())!.x)

  await page.getByRole('button', { name: 'Receive loop metadata' }).click()
  const loopSpinner = parentRow.getByRole('status', { name: 'Goal loop running' })
  await expect(loopSpinner).toBeVisible()
  expect((await loopSpinner.boundingBox())!.x).toBeLessThan((await title.boundingBox())!.x)
  await rows.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-loop-sidebar.png') })
})

for (const personal of [false, true]) {
  test(`mobile goal recovers missed updates for ${personal ? 'personal' : 'project'} chats`, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 850 })
    const session = {
      id: 'recover-chat', projectId: personal ? null : 'recover-project', name: 'Recover goal',
      status: 'active', metadata: null as string | null, createdAt: '2026-10-26T10:00:00Z',
      lastActiveAt: '2026-10-26T10:00:00Z', viewedAt: null, projectPath: null,
    }
    const project = { id: 'recover-project', sessions: [session] }
    let sessionReads = 0
    await page.route('**/api/**', async route => {
      const path = new URL(route.request().url()).pathname
      const data = path === '/api/projects/last-active' ? { project: personal ? null : project, session }
        : path === '/api/projects' ? { projects: personal ? [] : [project], hasMore: false }
        : path === '/api/sessions' ? { sessions: personal ? [session] : [] }
        : path === '/api/sessions/recover-chat' ? (sessionReads++, session)
        : {}
      await route.fulfill({ json: data })
    })
    await page.goto('/src/e2e-fixtures/goal-recovery.html')
    await expect(page.getByText('Ready', { exact: true })).toBeVisible()
    await expect.poll(() => sessionReads).toBeGreaterThan(0)
    const trigger = page.getByRole('button', { name: /Review milestones/ })
    await expect(trigger).toHaveCount(0)
    session.metadata = JSON.stringify({ loop: {
      id: 'recovered-loop', goal: 'Finish the saved migration', criteria: ['Verify parity'],
      status: 'running', iteration: 7, revision: 9, checkedIteration: 6, summary: '',
      nextMessage: '', evidence: [], updatedAt: '2026-10-26T11:00:00Z',
    } })
    // A loop started on another device while this mobile client was asleep.
    await page.getByRole('button', { name: 'Reconnect chat' }).click()
    await expect(trigger).toBeVisible()
    await trigger.click()
    const card = page.getByRole('region', { name: 'Chat loop goal' })
    await expect(page.getByRole('dialog')).toContainText('Finish the saved migration')
    await expect(card.getByRole('status')).toHaveText('Running')
    session.metadata = session.metadata.replace('"running"', '"paused"')
    // Returning from a mobile app background also refreshes the saved status.
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')))
    await expect(card.getByRole('status')).toHaveText('paused')
    await expect(page.getByTestId('session-count')).toHaveText('1')
  })
}


test('shows live progress reports and their corrections even with the same milestone', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 850 })
  await page.goto('/src/e2e-fixtures/chat-loop.html?updates')
  const card = page.getByTestId('loop-goal-card')
  const plan = card.getByRole('button', { name: /Review milestones/ })
  await expect(card.getByRole('status')).toHaveText('Waiting for terminal command')
  await plan.click()
  const reports = page.getByRole('region', { name: 'Progress updates' })
  await expect(reports.getByRole('listitem')).toHaveCount(5)
  await expect(reports.getByRole('listitem').first()).toContainText('Batch 6 type-checked')
  await reports.getByRole('button', { name: 'Show earlier updates (1)' }).click()
  await expect(reports.getByRole('listitem').last()).toContainText('Batch 1 type-checked')
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Finish terminal command' }).click()
  await expect(card.getByRole('status')).toHaveText('Running')
  await expect(card.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '1')
  await plan.click()
  await expect(reports.getByRole('listitem').first()).toContainText('Batch 6 regression passed')
  await expect(reports.getByText('Batch 6 type-checked')).toHaveCount(0)
})


for (const width of [320, 390, 768, 1280]) {
  test(`progress controls and live checkpoints at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 850 })
    await page.goto('/src/e2e-fixtures/chat-loop.html')
    const card = page.getByTestId('loop-goal-card')
    const plan = card.getByRole('button', { name: /Review milestones/ })
    const panel = page.getByRole('dialog')
    await expect(plan).toContainText('Fix the inventory check')
    await expect(card.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '1')
    const bounds = await card.boundingBox()
    await plan.focus()
    await page.keyboard.press('Enter')
    await expect(panel).toContainText('Fix the failing network inventory check')
    await expect(panel.getByRole('listitem')).toHaveCount(4)
    await expect(panel.locator('[aria-current=step]')).toContainText('Fix the inventory check')
    expect(await card.boundingBox()).toEqual(bounds)
    await page.keyboard.press('Escape')
    await expect(plan).toBeFocused()
    await page.getByText('Advance milestone').click()
    await expect(plan).toContainText('Run the regression suite')
    await expect(card.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '2')
    const loopIndicator = page.getByTestId('session-row-loop')
    const chatTitle = page.getByText('Network inventory', { exact: true })
    await expect(page.getByRole('button', { name: 'Collapse subchats' })).toBeVisible()
    await expect(loopIndicator).toBeVisible()
    const indicatorBounds = (await loopIndicator.boundingBox())!
    const titleBounds = (await chatTitle.boundingBox())!
    expect(indicatorBounds.x + indicatorBounds.width).toBeLessThan(titleBounds.x)
    await plan.click()
    await panel.getByRole('button', { name: 'Pause goal loop' }).click()
    await expect(card.getByRole('status')).toHaveText('paused')
    await expect(card.locator('[data-live]')).toHaveCount(0)
    await expect(loopIndicator).toHaveCount(0)
    await panel.getByRole('button', { name: 'Resume goal loop' }).click()
    await expect(loopIndicator).toBeVisible()
    await page.keyboard.press('Escape')
    await page.getByText('Toggle gateway failure').click()
    await plan.click()
    await panel.getByRole('button', { name: 'Pause goal loop' }).click()
    await expect(panel.getByRole('alert')).toContainText('Gateway unavailable')
    await expect(card.getByRole('status')).toHaveText('Running')
    await page.keyboard.press('Escape')
    await page.getByText('Ask question', { exact: true }).click()
    await expect(page.getByLabel('Loop waiting for your answer')).toBeVisible()
    await page.getByText('Complete goal', { exact: true }).click()
    await expect(card.getByRole('status')).toHaveText('completed')
    await card.getByRole('button', { name: /Finish conditions/ }).click()
    await expect(panel.getByRole('button', { name: /goal loop/ })).toHaveCount(0)
    await expect(panel).toContainText('Regression check exited 0')
    await expect(panel).toContainText('Scope boundary tests exited 0')
    await expect(panel).toContainText('2 of 2 verified')
  })
}

for (const width of [1280, 390, 320]) test(`loop confirmation and history at ${width}px`, async ({ page }) => {
  await page.setViewportSize({ width, height: 900 })
  await page.goto('/src/e2e-fixtures/chat-loop.html?width=240px')
  const triggerButton = page.getByRole('button', { name: /Review milestones/ })
  await triggerButton.click()
  const card = page.getByRole('dialog', { name: 'Milestones', exact: true })
  await card.getByRole('button', { name: 'Pause goal loop' }).click()
  const resume = card.getByRole('button', { name: 'Resume goal loop' })
  const stop = card.getByRole('button', { name: 'Stop goal loop' })
  await expect(resume).toBeVisible()
  await expect(stop).toBeVisible()
  const milestones = card.getByRole('list')
  await stop.focus()
  await page.keyboard.press('Enter')
  const confirm = page.getByRole('dialog', { name: 'Are you sure you want to exit this loop?' })
  await expect(confirm.getByRole('button', { name: 'Cancel' })).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(stop).toBeFocused()

  const trigger = (await stop.boundingBox())!
  const pointer = { x: trigger.x + trigger.width / 2, y: trigger.y + trigger.height / 2 }
  await page.mouse.click(pointer.x, pointer.y)
  await expect(confirm).toBeVisible()
  await expect.poll(async () => {
    const popup = (await confirm.boundingBox())!
    const gap = Math.min(Math.abs(popup.y - pointer.y), Math.abs(popup.y + popup.height - pointer.y))
    return popup.x >= 0 && popup.x + popup.width <= width && gap < 20
  }).toBe(true)
  if (width === 1280) await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-loop-exit-confirmation.png'), animations: 'disabled' })
  await confirm.getByRole('button', { name: 'Cancel' }).click()
  await expect(resume).toBeVisible()
  await stop.click()
  await confirm.getByRole('button', { name: 'Exit loop' }).click()
  await expect(page.getByTestId('loop-goal-card').getByRole('status')).toHaveText('stopped')
  await expect(card.getByRole('button', { name: /goal loop/ })).toHaveCount(0)
  await expect(milestones).toBeVisible()
  const historyTrigger = page.getByRole('button', { name: 'Loop history' })
  const historyBounds = await historyTrigger.boundingBox()
  await page.keyboard.press('Escape')
  await expect(triggerButton).toBeVisible()
  expect(await historyTrigger.boundingBox()).toEqual(historyBounds)
  await historyTrigger.click()
  const history = page.getByRole('dialog', { name: 'Loop history' })
  const earlier = history.getByRole('listitem').filter({ hasText: 'Audit inventory access' }).first()
  await earlier.getByText('Audit inventory access').click()
  await expect(earlier.getByText('Found two access checks to verify.')).toBeVisible()
  if (width === 1280) await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-loop-history.png'), animations: 'disabled' })
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
  await earlier.getByRole('button', { name: 'Resume loop' }).click()
  await expect(history).toBeHidden()
  await expect(page.getByTestId('loop-goal-card').getByRole('status')).toHaveText('Running')
})

for (const width of [320, 390, 768, 900, 1440]) {
  test(`measured loop in the workspace at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 820 })
    await page.emulateMedia({ reducedMotion: width === 320 ? 'reduce' : 'no-preference' })
    await page.route('**/api/**', route => route.fulfill({ json: { providers: [], models: [], skills: [], agents: [], projects: [], sessions: [] } }))
    await page.goto('/src/e2e-fixtures/queue-edit-workspace.html?goal=measured')
    const scroll = page.locator('[data-conversation-viewport]')
    await expect(scroll).toBeVisible({ timeout: 15_000 })
    await page.getByText('Toggle goal overlay').evaluate(el => el.remove())
    const card = page.getByTestId('loop-goal-card')
    const meter = page.getByRole('progressbar')
    await expect(meter).toHaveAttribute('aria-valuetext', '18/32 tests run · 56%')
    await expect(meter.locator('[data-live]')).toHaveCSS('animation-name', width === 320 ? 'none' : 'loop-activity')
    if (width >= 768 && width < 1440) {
      const rail = page.getByRole('button', { name: /Review loop progress/ })
      await expect(rail).toBeVisible()
      await rail.click()
      await expect(page.getByRole('dialog')).toContainText('14 remaining')
      await page.keyboard.press('Escape')
      await expect(rail).toBeFocused()
      expect((await rail.boundingBox())!.height).toBeGreaterThan(100)
    }
    const box = (await meter.boundingBox())!
    const segments = meter.locator(':scope > span')
    await expect(segments).toHaveCount(5)
    const current = segments.nth(2)
    await expect(current).toHaveAttribute('data-live', 'true')
    const segment = (await current.boundingBox())!
    const fill = (await current.locator('.loop-fill').boundingBox())!
    const horizontal = width < 768
    expect(box.width > box.height).toBe(horizontal)
    expect(horizontal ? fill.width / segment.width : fill.height / segment.height).toBeCloseTo(18 / 32, 1)
    const bounds = (await card.boundingBox())!
    if (width === 1440) {
      const overlay = (await page.getByTestId('chat-goal-overlay').boundingBox())!
      expect(Math.abs(box.height - overlay.height * 0.6)).toBeLessThan(2)
      const labels = card.locator('.loop-labels > span')
      await expect(labels).toHaveCount(5)
      for (let i = 0; i < 5; i++) {
        const label = (await labels.nth(i).boundingBox())!
        const bar = (await segments.nth(i).boundingBox())!
        expect(Math.abs(label.y - bar.y)).toBeLessThan(1)
        expect(Math.abs(label.height - bar.height)).toBeLessThan(1)
      }
      expect(bounds.x + bounds.width).toBeLessThanOrEqual((await page.getByTestId('chat-composer').boundingBox())!.x)
    } else {
      expect(bounds.y + bounds.height).toBeLessThanOrEqual((await scroll.boundingBox())!.y)
      if (horizontal) expect(bounds.y).toBeGreaterThanOrEqual(48)
    }
    await expect(card.getByText('18/32 tests run · 56%', { exact: true })).toBeVisible()
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
    const shot = (suffix: string) => page.screenshot({ path: path.resolve(__dirname, `../../.jait/shots/loop-live-${width}${suffix}.png`), animations: 'disabled' })
    await shot('')
    await card.getByRole('button', { name: /Finish conditions/ }).click()
    const panel = page.getByRole('dialog')
    await expect(panel).toContainText('All 32 regression tests pass.')
    await expect(panel).toContainText('0 of 2 verified')
    await shot('-flag')
    await panel.getByRole('button', { name: /Milestones/ }).click()
    await expect(panel.getByRole('listitem')).toHaveCount(5)
    await expect(panel).toContainText('14 remaining')
    await shot('-plan')
    await panel.getByRole('button', { name: /Finish conditions/ }).click()
    await panel.getByRole('button', { name: 'Close details' }).click()
    await expect(panel).toBeHidden()
    expect(await card.boundingBox()).toEqual(bounds)
  })
}

test('the loop card is docked with its history below the file diff', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 850 })
  await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' })
  await page.route('**/api/**', route => route.fulfill({ json: {} }))
  await page.route('**/api/git/status**', route => route.fulfill({ json: {
    index: { files: [{ path: 'example.ts', status: 'M' }], insertions: 12, deletions: 3 },
    workingTree: { files: [], insertions: 0, deletions: 0 },
  } }))
  await page.goto('/src/e2e-fixtures/queue-edit-workspace.html?goal=with-diff')
  const diff = page.getByRole('button', { name: '1 changed file. Open source control.' })
  const card = page.getByTestId('loop-goal-card')
  const history = card.getByRole('button', { name: 'Loop history' })
  await expect(diff).toBeVisible()
  await expect(history).toBeVisible()
  const diffBox = (await diff.boundingBox())!
  const cardBox = (await card.boundingBox())!
  const historyBox = (await history.boundingBox())!
  expect(historyBox.x).toBe(diffBox.x)
  expect(cardBox.y).toBeCloseTo(diffBox.y + diffBox.height + 4, 0)
  const milestones = card.getByText('Milestones', { exact: true })
  const headingBox = (await milestones.boundingBox())!
  expect(headingBox.y + headingBox.height / 2).toBeCloseTo(historyBox.y + historyBox.height / 2, 0)
  await card.getByRole('button', { name: /Review milestones/ }).click()
  await expect(page.getByRole('dialog')).toContainText('1 of 4 done')
  await page.keyboard.press('Escape')
  expect(await history.boundingBox()).toEqual(historyBox)
  await history.click()
  await expect(page.getByRole('dialog', { name: 'Loop history' })).toBeVisible()
})

for (const width of [320, 390, 1440]) {
  test(`long expanded goal scrolls to its controls at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 660 })
    let pauseRequests = 0
    await page.route('**/api/**', route => {
      if (new URL(route.request().url()).pathname.endsWith('/loop') && route.request().method() === 'POST') pauseRequests++
      return route.fulfill({ json: { providers: [], models: [], skills: [], agents: [], projects: [], sessions: [] } })
    })
    await page.goto('/src/e2e-fixtures/queue-edit-workspace.html?goal=long')
    // This fixture-only control sits in the lower corner used by the goal card.
    await page.getByRole('button', { name: 'Toggle goal overlay' }).evaluate(el => el.remove())
    const card = page.getByTestId('loop-goal-card')
    await card.getByRole('button', { name: /Review milestones/ }).click()
    const panel = page.getByRole('dialog')
    await expect(panel.getByRole('listitem')).toHaveCount(20)
    const last = panel.getByRole('listitem').last()
    await last.scrollIntoViewIfNeeded()
    await expect(last).toBeInViewport()
    const pause = panel.getByRole('button', { name: 'Pause goal loop' })
    await expect(pause).toBeInViewport()
    await pause.click()
    await expect.poll(() => pauseRequests).toBe(1)
    await page.keyboard.press('Escape')
    await expect(page.getByTestId('chat-composer')).toBeVisible()
  })
}

for (const mobile of [false, true]) {
  test(`unread chat navigation updates and clears on ${mobile ? 'mobile' : 'desktop'}`, async ({ page }) => {
    await page.setViewportSize({ width: mobile ? 390 : 1280, height: 850 })
    let count = 0
    let requests = 0
    let holdNext = false
    let releaseHeld!: () => void
    let heldStarted!: () => void
    const held = new Promise<void>(resolve => { releaseHeld = resolve })
    const started = new Promise<void>(resolve => { heldStarted = resolve })
    await page.route('**/api/sessions/unread-count', async route => {
      const responseCount = count
      requests++
      if (holdNext) {
        holdNext = false
        heldStarted()
        await held
      }
      await route.fulfill({ json: { count: responseCount } }).catch(() => {})
    })
    await page.goto(`/src/e2e-fixtures/unread-chat-badge.html${mobile ? '?mobile' : ''}`)
    const chat = page.getByRole('button', { name: 'Chat', exact: true })
    await expect.poll(() => requests).toBeGreaterThan(0)
    await expect(chat).not.toHaveAttribute('aria-describedby', /./)

    count = 2
    await page.getByRole('button', { name: 'Chat event' }).click()
    await expect(chat).toHaveAccessibleDescription('2 unread chats')
    const badge = page.locator(mobile ? '#mobile-nav-badge-chat' : '#sidebar-badge-chat')
    await expect(badge).toHaveText('2')

    // A delayed count from before a newer update must never replace that update.
    count = 11
    holdNext = true
    await page.getByRole('button', { name: 'Chat event' }).click()
    await started
    count = 1
    await page.getByRole('button', { name: 'Reconnect' }).click()
    await expect(chat).toHaveAccessibleDescription('1 unread chat')
    releaseHeld()
    await expect(badge).toHaveText('1')

    count = 0
    await page.getByRole('button', { name: 'Chat event' }).click()
    await expect(badge).toHaveCount(0)
    count = 3
    await page.getByRole('button', { name: 'Reconnect' }).click()
    await expect(badge).toHaveText('3')
    await page.getByRole('button', { name: 'Sign out' }).click()
    await expect(badge).toHaveCount(0)
  })
}
