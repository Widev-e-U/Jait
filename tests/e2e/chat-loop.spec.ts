import path from 'node:path'
import { expect, test } from '@playwright/test'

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
    const trigger = page.getByRole('button', { name: 'Expand goal card' })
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
    await expect(card).toContainText('Finish the saved migration')
    await expect(card.getByRole('status')).toHaveText('running')
    session.metadata = session.metadata.replace('"running"', '"paused"')
    // Returning from a mobile app background also refreshes the saved status.
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')))
    await expect(card.getByRole('status')).toHaveText('paused')
    await expect(page.getByTestId('session-count')).toHaveText('1')
  })
}

test('the collapsed count updates and the expanded milestones follow the active step', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 850 })
  await page.goto('/src/e2e-fixtures/chat-loop.html')
  const viewport = page.getByRole('region', { name: 'Goal milestones' })
  const current = viewport.locator('[aria-current="step"]')
  const horizontalOverflow = () => viewport.evaluate(el => el.scrollWidth - el.clientWidth)
  const activeStepIsInView = () => current.evaluate(el => {
    const item = el.getBoundingClientRect()
    const viewport = el.closest('[aria-label="Goal milestones"]')!.getBoundingClientRect()
    return item.left >= viewport.left - 1 && item.right <= viewport.right + 1
  })
  const expand = page.getByRole('button', { name: 'Expand goal card' })
  await expect(expand).toHaveText('Milestones1/4')
  await expect(viewport).toBeHidden()
  await expand.click()
  await expect(current).toContainText('Fix the inventory check')
  await expect.poll(activeStepIsInView).toBe(true)
  await page.getByRole('button', { name: 'Pause goal loop' }).click()
  await expect(page.getByRole('button', { name: 'Resume goal loop' })).toBeVisible()
  expect(await horizontalOverflow()).toBe(0)

  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.getByRole('button', { name: 'Collapse goal card' }).click()
  await page.getByRole('button', { name: 'Advance milestone' }).click()
  await expect(expand).toHaveText('Milestones2/4')
  await expect(viewport).toBeHidden()
  await expand.click()
  await expect(current).toContainText('Run the regression suite')
  await expect.poll(activeStepIsInView).toBe(true)
  await page.getByRole('button', { name: 'Resume goal loop' }).click()
  await expect(page.getByRole('button', { name: 'Pause goal loop' })).toBeVisible()
  await page.getByTestId('loop-goal-card').screenshot({ path: path.resolve(__dirname, '../../.jait/shots/goal-milestones.png') })
})

for (const width of [390, 1280]) {
  test(`goal card controls, evidence and sidebar status at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 850 })
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await page.goto('/src/e2e-fixtures/chat-loop.html')
    if (width < 768) {
      await page.getByRole('button', { name: 'Expand goal card' }).click()
    }
    const card = page.getByRole('region', { name: 'Chat loop goal' })
    await expect(card).toContainText('Fix the failing network inventory check')
    const loopIndicator = page.getByTestId('session-row-loop')
    const chatTitle = page.getByText('Network inventory', { exact: true })
    await expect(page.getByRole('button', { name: 'Collapse subchats' })).toBeVisible()
    await expect(loopIndicator).toBeVisible()
    const indicatorBounds = (await loopIndicator.boundingBox())!
    const titleBounds = (await chatTitle.boundingBox())!
    expect(indicatorBounds.x + indicatorBounds.width).toBeLessThan(titleBounds.x)
    await card.getByRole('button', { name: 'Pause goal loop' }).click()
    await expect(card.getByRole('status')).toHaveText('paused')
    await expect(page.getByTestId('session-row-loop')).toHaveCount(0)
    await card.getByRole('button', { name: 'Resume goal loop' }).click()
    await expect(page.getByTestId('session-row-loop')).toBeVisible()
    await page.getByRole('button', { name: 'Toggle gateway failure' }).click()
    await card.getByRole('button', { name: 'Pause goal loop' }).click()
    await expect(card.getByRole('alert')).toContainText('Gateway unavailable')
    await expect(card.getByRole('status')).toHaveText('running')
    await page.getByRole('button', { name: 'Ask question', exact: true }).click()
    await expect(page.getByLabel('Loop waiting for your answer')).toBeVisible()
    await page.getByRole('button', { name: 'Complete goal', exact: true }).click()
    await expect(card.getByRole('status')).toHaveText('completed')
    await expect(card.getByRole('button', { name: /goal loop/ })).toHaveCount(0)
    await card.locator('summary').click()
    await expect(card).toContainText('Regression check exited 0')
    await expect(card).toContainText('Scope boundary tests exited 0')
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/', `chat-loop-${width}.png`) })
  })
}


for (const width of [1280, 390, 320]) test(`loop confirmation and history at ${width}px`, async ({ page }) => {
  await page.setViewportSize({ width, height: 900 })
  await page.goto('/src/e2e-fixtures/chat-loop.html?width=240px')
  if (width < 768) await page.getByRole('button', { name: 'Expand goal card' }).click()
  const card = page.getByRole('region', { name: 'Chat loop goal' })
  await card.getByRole('button', { name: 'Pause goal loop' }).click()
  const resume = card.getByRole('button', { name: 'Resume goal loop' })
  const stop = card.getByRole('button', { name: 'Stop goal loop' })
  await expect(resume).toBeVisible()
  await expect(stop).toBeVisible()
  const milestones = card.getByRole('region', { name: 'Goal milestones' })
  expect((await resume.boundingBox())!.y).toBeLessThan((await milestones.boundingBox())!.y)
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
  await expect(card.getByRole('status')).toHaveText('stopped')
  await expect(card.getByRole('button', { name: /goal loop/ })).toHaveCount(0)
  await expect(milestones).toBeVisible()
  const historyTrigger = page.getByRole('button', { name: 'Loop history' })
  const historyBounds = await historyTrigger.boundingBox()
  await card.getByRole('button', { name: 'Collapse goal card' }).click()
  await expect(card.getByRole('button', { name: 'Expand goal card' })).toBeVisible()
  await expect(card.getByRole('button', { name: 'Loop history' })).toHaveCount(0)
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
  await card.getByRole('button', { name: 'Expand goal card' }).click()
  await expect(card.getByRole('status')).toHaveText('running')
})

test('mobile goal keeps horizontal milestones compact while browsing details', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 850 })
  await page.goto('/src/e2e-fixtures/chat-loop.html')

  const trigger = page.getByRole('button', { name: 'Expand goal card' })
  const card = page.getByRole('region', { name: 'Chat loop goal' })
  const goal = page.getByText('Fix the failing network inventory check and verify the result', { exact: true })

  await expect(trigger).toBeVisible()
  const milestones = card.getByRole('region', { name: 'Goal milestones' })
  await expect(trigger).toHaveText('Milestones1/4')
  await expect(milestones).toBeHidden()
  await expect(card.getByRole('button', { name: 'Pause goal loop' })).toBeHidden()
  await expect(goal).toBeHidden()
  await card.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-loop-mobile-compact.png') })
  await trigger.click()
  await expect(milestones.getByRole('listitem')).toHaveCount(4)
  await expect(milestones.locator('[aria-current="step"]')).toContainText('Fix the inventory check')

  const compactSize = await milestones.evaluate(el => ({ height: el.clientHeight, scrollHeight: el.scrollHeight }))
  expect(compactSize.scrollHeight).toBe(compactSize.height)

  await milestones.getByRole('button', { name: 'Fix the inventory check' }).click()
  await expect(goal).toBeVisible()
  await expect(card.getByRole('button', { name: 'Collapse goal card' })).toHaveAttribute('aria-expanded', 'true')
  const detail = card.locator('[aria-live="polite"]').filter({ hasText: 'Milestone' })
  await expect(detail).toHaveText('Milestone 2 of 4Fix the inventory check')
  const next = milestones.getByRole('button', { name: 'Run the regression suite' })
  await next.click()
  await expect(next).toHaveAttribute('aria-pressed', 'true')
  await expect(milestones.locator('[aria-current="step"]')).toContainText('Fix the inventory check')
  await expect(detail).toHaveText('Milestone 3 of 4Run the regression suite')
  expect(await milestones.evaluate(el => ({ height: el.clientHeight, scrollHeight: el.scrollHeight }))).toEqual(compactSize)
  await card.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-loop-mobile-expanded.png') })

  // Clicking anywhere outside the milestone list closes the opened milestone
  // popup, but leaves the goal card itself expanded; clicking a milestone
  // again reopens it.
  await page.locator('body').click({ position: { x: 5, y: 5 } })
  await expect(detail).toHaveCount(0)
  await expect(card.getByRole('button', { name: 'Collapse goal card' })).toHaveAttribute('aria-expanded', 'true')
  await next.click()
  await expect(detail).toHaveText('Milestone 3 of 4Run the regression suite')

  await card.getByRole('button', { name: 'Collapse goal card' }).click()
  await expect(trigger).toBeVisible()
  await expect(trigger).toHaveAttribute('aria-expanded', 'false')
  await expect(milestones).toBeHidden()
  await expect(goal).toBeHidden()
})

test('mobile goal fades its details while closing and respects reduced motion', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 850 })
  await page.goto('/src/e2e-fixtures/chat-loop.html')
  const frame = page.getByTestId('loop-goal-card')
  const goal = page.getByText('Fix the failing network inventory check and verify the result', { exact: true })
  await page.getByRole('button', { name: 'Expand goal card' }).click()
  await expect(goal).toBeVisible()
  await expect.poll(async () => (await frame.boundingBox())!.height).toBeGreaterThan(100)
  const closing = await frame.evaluate(async el => {
    const width = el.getBoundingClientRect().width
    const radius = getComputedStyle(el).borderRadius
    const button = el.querySelector<HTMLButtonElement>('button[aria-label="Expand goal card"], button[aria-label="Collapse goal card"]')!
    button.click()
    await new Promise(requestAnimationFrame)
    const details = document.getElementById(button.getAttribute('aria-controls')!)!
    return { hidden: details.hidden, inert: details.inert, expanded: button.getAttribute('aria-expanded'), widthHeld: Math.abs(el.getBoundingClientRect().width - width) < 1, radiusHeld: getComputedStyle(el).borderRadius === radius }
  })
  expect(closing).toEqual({ hidden: false, inert: true, expanded: 'false', widthHeld: true, radiusHeld: true })
  await expect(goal).toBeHidden()

  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.getByRole('button', { name: 'Expand goal card' }).click()
  await page.getByRole('button', { name: 'Collapse goal card' }).click()
  await expect(goal).toBeHidden()
})

test('goal card remembers its collapsed state per chat across navigation and reloads', async ({ page }) => {
  await page.goto('/src/e2e-fixtures/chat-loop.html')
  const card = page.getByRole('region', { name: 'Chat loop goal' })
  const goal = card.getByText('Fix the failing network inventory check and verify the result', { exact: true })
  await expect(goal).toBeVisible()
  const collapse = card.getByRole('button', { name: 'Collapse goal card' })
  await expect(collapse).toHaveAttribute('aria-expanded', 'true')
  await collapse.focus()
  await collapse.press('Enter')
  await expect(card.getByRole('button', { name: 'Expand goal card' })).toHaveAttribute('aria-expanded', 'false')
  await expect(goal).toBeHidden()
  await expect(card.getByRole('button', { name: 'Pause goal loop' })).toBeHidden()
  await expect(card.getByRole('status')).toBeHidden()

  await page.getByRole('button', { name: 'Open chat B' }).click()
  await expect(goal).toBeVisible()
  await card.getByRole('button', { name: 'Collapse goal card' }).click()
  await page.getByRole('button', { name: 'Open chat A' }).click()
  await expect(goal).toBeHidden()
  await card.getByRole('button', { name: 'Expand goal card' }).click()
  await expect(goal).toBeVisible()

  await page.reload()
  await expect(goal).toBeVisible()
  await page.getByRole('button', { name: 'Open chat B' }).click()
  await expect(goal).toBeHidden()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-loop-collapsed.png') })
  await page.reload()
  await page.getByRole('button', { name: 'Open chat B' }).click()
  await expect(goal).toBeHidden()
})

for (const width of [390, 1280]) {
  for (const reducedMotion of [false, true]) {
    test(`goal frame grows and shrinks at ${width}px with reduced motion ${reducedMotion}`, async ({ page }) => {
      await page.setViewportSize({ width, height: 850 })
      await page.emulateMedia({ reducedMotion: reducedMotion ? 'reduce' : 'no-preference' })
      await page.goto('/src/e2e-fixtures/chat-loop.html')
      const frame = page.getByTestId('loop-goal-card')
      await expect(frame.getByRole('button', { name: /goal card/ })).toHaveAttribute('aria-expanded', width < 768 ? 'false' : 'true')
      if (reducedMotion) await expect(frame).toHaveCSS('transition-property', 'none')
      else {
        await expect(frame).toHaveCSS('transition-duration', '0.18s')
        await expect(frame).toHaveCSS('transition-property', 'height')
      }
      for (let toggle = 0; toggle < 2; toggle++) {
        const sizes = await frame.evaluate(async element => {
          const before = element.getBoundingClientRect()
          const samples: Array<{ width: number; height: number }> = []
          element.querySelector<HTMLButtonElement>('button[aria-label="Expand goal card"], button[aria-label="Collapse goal card"]')!.click()
          const started = performance.now()
          do {
            await new Promise(requestAnimationFrame)
            const rect = element.getBoundingClientRect()
            samples.push({ width: rect.width, height: rect.height })
          } while (performance.now() - started < 400)
          return { before: { width: before.width, height: before.height }, samples }
        })
        const after = sizes.samples.at(-1)!
        expect(Math.abs(after.height - sizes.before.height)).toBeGreaterThan(30)
        // Measure actual intermediate sizes, not just the transition class.
        const intermediateHeight = sizes.samples.some(sample => sample.height > Math.min(after.height, sizes.before.height) + 1 && sample.height < Math.max(after.height, sizes.before.height) - 1)
        expect(intermediateHeight).toBe(!reducedMotion)
      }
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
    })
  }
}

for (const width of [390, 900, 1440]) {
  test(`milestones stay clear of the transcript at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 850 })
    if (width < 768) await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' })
    await page.route('**/api/**', route => route.fulfill({ json: { providers: [], models: [], skills: [], agents: [], projects: [], sessions: [] } }))
    await page.goto('/src/e2e-fixtures/queue-edit-workspace.html?goal=1')
    const scroll = page.locator('[data-conversation-viewport]')
    await expect(scroll).toBeVisible({ timeout: 15_000 })
    const overlay = page.getByTestId('chat-goal-overlay')
    const card = page.getByTestId('loop-goal-card')
    if (width < 768) {
      const history = page.getByRole('button', { name: 'Loop history' })
      const expand = card.getByRole('button', { name: 'Expand goal card' })
      const historyBox = (await history.boundingBox())!
      const collapsedBox = (await expand.boundingBox())!
      expect(collapsedBox.x).toBeGreaterThan(historyBox.x + historyBox.width)
      expect(Math.abs(collapsedBox.y + collapsedBox.height / 2 - (historyBox.y + historyBox.height / 2))).toBeLessThanOrEqual(2)
      expect(collapsedBox.width).toBeLessThan(160)
      await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-milestones-mobile.png') })
      await expand.click()
      const expandedBox = (await card.boundingBox())!
      expect(expandedBox.y).toBeGreaterThan(historyBox.y + historyBox.height)
    }
    const milestones = card.getByRole('listitem')
    await expect(milestones).toHaveCount(4)
    const steps = card.getByRole('region', { name: 'Goal milestones' }).getByRole('button')
    const arrows = milestones.locator('svg.lucide-arrow-right, svg.lucide-arrow-down')
    await expect(arrows).toHaveCount(3)
    await expect(arrows.first()).toHaveClass(width < 768 ? /lucide-arrow-right/ : /lucide-arrow-down/)
    const first = (await steps.first().boundingBox())!
    let previous = first
    for (let index = 1; index < 4; index++) {
      const step = (await steps.nth(index).boundingBox())!
      const arrow = (await arrows.nth(index - 1).boundingBox())!
      if (width < 768) {
        expect(step.y).toBe(first.y)
        expect(step.height).toBe(first.height)
        expect(arrow.x).toBeGreaterThanOrEqual(previous.x + previous.width)
        expect(arrow.x + arrow.width).toBeLessThanOrEqual(step.x)
      } else {
        // Vertical milestones share a width and have a centered arrow.
        expect(step.x).toBe(first.x)
        expect(step.width).toBe(first.width)
        expect(Math.abs(arrow.x + arrow.width / 2 - (first.x + first.width / 2))).toBeLessThanOrEqual(2)
        expect(arrow.y).toBeGreaterThanOrEqual(previous.y + previous.height)
        expect(arrow.y + arrow.height).toBeLessThanOrEqual(step.y)
      }
      previous = step
    }
    const bounds = (await card.boundingBox())!
    const transcriptTop = (await scroll.boundingBox())!.y
    if (width === 1440) {
      const composer = (await page.getByTestId('chat-composer').boundingBox())!
      expect(bounds.x + bounds.width).toBeLessThanOrEqual(composer.x)
      const goalText = await card.getByText('Improve the milestone layout in chat', { exact: true }).boundingBox()
      expect(bounds.width).toBe(240)
      expect(goalText!.width).toBe(bounds.width - 24)
      expect(Math.abs(bounds.x + bounds.width / 2 - 136)).toBeLessThanOrEqual(2)
      for (let index = 0; index < 4; index++) {
        const step = (await steps.nth(index).boundingBox())!
        expect(step.width).toBeLessThanOrEqual(128)
        expect(step.width).toBeLessThan(goalText!.width)
        expect(Math.abs(step.x + step.width / 2 - 136)).toBeLessThanOrEqual(2)
      }
      await expect.poll(async () => {
        const cardBox = (await card.boundingBox())!
        const overlayBox = (await overlay.boundingBox())!
        return Math.abs(cardBox.y + cardBox.height / 2 - (overlayBox.y + overlayBox.height / 2))
      }).toBeLessThanOrEqual(2)
    } else {
      expect(bounds.width).toBe(width - 16)
      expect(bounds.y + bounds.height).toBeLessThanOrEqual(transcriptTop)
    }
    if (width === 390) {
      const header = (await page.getByTestId('fixture-mobile-header').boundingBox())!
      expect(bounds.y).toBeGreaterThanOrEqual(header.y + header.height)
    }
    await page.screenshot({ path: path.resolve(__dirname, `../../.jait/shots/goal-overlay-${width}.png`), animations: 'disabled' })
    await page.getByRole('button', { name: 'Toggle goal overlay' }).click()
    await expect(overlay).toHaveCount(0)
    const transcriptTopWithoutGoal = (await scroll.boundingBox())!.y
    if (width === 1440) expect(transcriptTopWithoutGoal).toBe(transcriptTop)
    else expect(transcriptTopWithoutGoal).toBeLessThan(transcriptTop)
  })
}

test('loop history stays below the file diff when milestones collapse', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 850 })
  await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' })
  await page.route('**/api/**', route => route.fulfill({ json: {} }))
  await page.route('**/api/git/status**', route => route.fulfill({ json: {
    index: { files: [{ path: 'example.ts', status: 'M' }], insertions: 12, deletions: 3 },
    workingTree: { files: [], insertions: 0, deletions: 0 },
  } }))
  await page.goto('/src/e2e-fixtures/queue-edit-workspace.html?goal=with-diff')
  const diff = page.getByRole('button', { name: '1 changed file. Open source control.' })
  const history = page.getByRole('button', { name: 'Loop history' })
  const card = page.getByTestId('loop-goal-card')
  await expect(diff).toBeVisible()
  const diffBox = (await diff.boundingBox())!
  const historyBox = (await history.boundingBox())!
  expect(historyBox.x).toBe(diffBox.x)
  const diffToHistoryGap = historyBox.y - (diffBox.y + diffBox.height)
  expect(diffToHistoryGap).toBeGreaterThan(0)
  await card.getByRole('button', { name: 'Collapse goal card' }).click()
  const collapsedRow = card.getByRole('button', { name: 'Expand goal card' })
  await expect(collapsedRow).toHaveText('Milestones1/4')
  await expect(collapsedRow).toHaveCSS('border-top-width', '1px')
  await expect(card.getByRole('region', { name: 'Goal milestones' })).toBeHidden()
  expect(await history.boundingBox()).toEqual(historyBox)
  const cardBox = (await card.boundingBox())!
  const rowBox = (await collapsedRow.boundingBox())!
  expect(rowBox.x).toBe(historyBox.x)
  expect(rowBox.width).toBeLessThan(160)
  const historyToMilestonesGap = rowBox.y - (historyBox.y + historyBox.height)
  expect(historyToMilestonesGap).toBeCloseTo(diffToHistoryGap)
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-milestones-collapsed.png'),
    clip: { x: 0, y: 0, width: Math.ceil(cardBox.x + cardBox.width + 8), height: Math.ceil(cardBox.y + cardBox.height + 16) } })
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
    if (width < 768) await card.getByRole('button', { name: 'Expand goal card' }).click()
    const milestones = card.getByRole('region', { name: 'Goal milestones' })
    const listSize = () => milestones.evaluate(el => ({
      width: el.clientWidth, height: el.clientHeight, scrollWidth: el.scrollWidth, scrollHeight: el.scrollHeight,
    }))
    const compactSize = await listSize()
    if (width < 768) {
      expect(compactSize.scrollWidth).toBeGreaterThan(compactSize.width)
      expect(compactSize.scrollHeight).toBe(compactSize.height)
    } else {
      expect(compactSize.scrollHeight).toBe(compactSize.height)
      await expect(milestones).toHaveCSS('overflow-y', 'visible')
      await expect(card).toHaveCSS('overflow-y', 'auto')
      const workspace = (await page.locator('[data-browser-chat-scope]').boundingBox())!
      const bounds = (await card.boundingBox())!
      expect(workspace.y + workspace.height - (bounds.y + bounds.height)).toBeCloseTo(8, 0)
      expect(bounds.height).toBeGreaterThan(500)
      await expect(page.locator('[data-conversation-viewport]')).toBeVisible()
      await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-goal-full-height.png'), animations: 'disabled' })
      await card.press('PageDown')
      await expect.poll(() => card.evaluate(el => el.scrollTop)).toBeGreaterThan(0)
    }
    const criteria = card.locator('details')
    await criteria.locator('summary').click()
    await expect(criteria).toHaveAttribute('open', '')
    await expect.poll(() => card.evaluate(el => el.scrollHeight > el.clientHeight)).toBe(true)
    await card.evaluate(el => { el.scrollTop = el.scrollHeight })
    await expect.poll(() => card.evaluate(el => el.scrollHeight - el.clientHeight - el.scrollTop)).toBeLessThan(2)
    await expect(criteria.getByText('Criterion 20:', { exact: false })).toBeInViewport()
    const pause = card.getByRole('button', { name: 'Pause goal loop' })
    await expect(pause).toBeInViewport()
    const bounds = (await card.boundingBox())!
    expect(bounds.y + bounds.height).toBeLessThanOrEqual(660)
    const composerBounds = (await page.getByTestId('chat-composer').boundingBox())!
    if (width < 768) {
      expect(bounds.y + bounds.height).toBeLessThanOrEqual(composerBounds.y)
    } else {
      expect(bounds.width).toBeLessThanOrEqual(width / 2)
    }
    await pause.click({ timeout: 3000 })
    await expect.poll(() => pauseRequests).toBe(1)
    const secondMilestone = milestones.getByRole('button', { name: /^Criterion 2:/ })
    await secondMilestone.click()
    const fullMilestone = card.locator('[aria-live="polite"] p').filter({ hasText: /^Criterion 2:/ })
    await expect(fullMilestone).toBeInViewport()
    await expect(fullMilestone).toHaveText('Criterion 2: Verify the migration preserves authorization boundaries and records deterministic evidence.')
    if (width === 390) await card.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-loop-mobile-milestone-detail.png'), animations: 'disabled' })
    await card.getByRole('button', { name: 'Collapse goal card' }).click()
    const composer = page.getByRole('textbox', { name: 'Message' })
    await composer.click()
    await expect(composer).toBeFocused()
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
