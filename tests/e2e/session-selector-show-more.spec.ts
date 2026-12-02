import { expect, test, type Locator, type Page, type WebSocketRoute } from '@playwright/test'
import path from 'node:path'

// The order saved by an earlier drag, made when only the first five projects were loaded.
const savedOrder = ['project-3', 'project-1', 'project-2', 'project-5', 'project-4']

const projectIds = (page: Page) => page.locator('[data-dnd-key^="project:"]').evaluateAll(
  rows => rows.map(row => row.getAttribute('data-dnd-key')!.slice('project:'.length)),
)
const projectRow = (page: Page, id: string) => page.locator(`[data-dnd-key="project:${id}"]`)

async function openSidebar(page: Page, { order, touch = false }: { order?: string[]; touch?: boolean } = {}) {
  await page.setViewportSize({ width: 800, height: 1000 })
  if (order) {
    await page.addInitScript(ids => localStorage.setItem('jait.sidebar.manualOrder.v1', JSON.stringify({ projects: ids })), order)
  }
  await page.goto(`/src/e2e-fixtures/index.html${touch ? '?touch=1' : ''}`)
  await loadSidebar(page)
}

async function loadSidebar(page: Page) {
  await page.evaluate(() => import('/src/e2e-fixtures/session-selector-show-more.tsx'))
}

test('archive confirmation has rounded corners and fits a mobile viewport', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/src/e2e-fixtures/index.html?archive=1')
  await loadSidebar(page)
  await page.locator('[data-dnd-key="session:Personal chat-1"]').click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Archive chat' }).click()

  const dialog = page.getByRole('dialog', { name: 'Archive chat' })
  await expect(dialog).toBeVisible()
  const corners = await dialog.evaluate(element => {
    const style = getComputedStyle(element)
    return [style.borderTopLeftRadius, style.borderTopRightRadius, style.borderBottomRightRadius, style.borderBottomLeftRadius]
  })
  expect(new Set(corners).size).toBe(1)
  expect(parseFloat(corners[0]!)).toBeGreaterThan(0)
  const bounds = (await dialog.boundingBox())!
  expect(bounds.x).toBeGreaterThan(0)
  expect(bounds.x + bounds.width).toBeLessThan(390)
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/archive-chat-rounded-modal.png'), animations: 'disabled' })

  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toHaveCount(0)
})

test('Show more projects reveals older projects below the arranged ones', async ({ page }) => {
  await openSidebar(page, { order: savedOrder })
  await expect.poll(() => projectIds(page)).toEqual(savedOrder)
  const arrangedTop = (await projectRow(page, 'project-3').boundingBox())!.y
  const arrangedLastTop = (await projectRow(page, 'project-4').boundingBox())!.y

  await page.getByRole('button', { name: 'Show more projects' }).click()

  const older = ['project-6', 'project-7', 'project-8', 'project-9', 'project-10']
  await expect.poll(() => projectIds(page)).toEqual([...savedOrder, ...older])
  // The arranged projects stay where they were; the revealed ones start under them.
  expect((await projectRow(page, 'project-3').boundingBox())!.y).toBe(arrangedTop)
  expect((await projectRow(page, 'project-6').boundingBox())!.y).toBeGreaterThan(arrangedLastTop)
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/session-selector-show-more.png') })

  // A further page is appended the same way.
  await page.getByRole('button', { name: 'Show more projects' }).click()
  await expect.poll(() => projectIds(page)).toEqual([...savedOrder, ...older, 'project-11', 'project-12'])
})

test('a project newer than the arranged ones still appears on top', async ({ page }) => {
  await openSidebar(page, { order: savedOrder })
  await expect.poll(() => projectIds(page)).toEqual(savedOrder)
  await page.getByRole('button', { name: 'Add newest project' }).click()

  // The first page holds five projects, so the least recently active one (project 5) drops off it.
  await expect.poll(() => projectIds(page)).toEqual(['project-new', 'project-3', 'project-1', 'project-2', 'project-4'])
})

test('project header actions collapse and expand projects with search-bar alignment', async ({ page }) => {
  await openSidebar(page)
  const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
  const header = sidebar.locator('[data-dnd-key="zone:root"]')
  const search = sidebar.getByRole('searchbox').locator('..')
  const collapse = header.getByRole('button', { name: 'Collapse all', exact: true })
  const expand = header.getByRole('button', { name: 'Expand all', exact: true })
  const project = projectRow(page, 'project-1')
  const chat = sidebar.locator('[data-dnd-key="session:Project chat-1"]')
  const personalChat = sidebar.locator('[data-dnd-key="session:Personal chat-1"]')

  await expect(chat).toBeVisible()
  await collapse.click()
  await expect(project).toBeVisible()
  await expect(chat).toHaveCount(0)
  await expect(personalChat).toBeVisible()
  const projectToggle = project.getByRole('button', { name: 'Expand project', exact: true })
  const projectBox = (await project.boundingBox())!
  const toggleBox = (await projectToggle.boundingBox())!
  const gripBox = (await project.locator('.lucide-grip-vertical').boundingBox())!
  const rowCenter = projectBox.y + projectBox.height / 2
  for (const box of [toggleBox, gripBox]) {
    expect(Math.abs(box.y + box.height / 2 - rowCenter)).toBeLessThan(0.5)
  }
  expect(toggleBox.x - (gripBox.x + gripBox.width)).toBeLessThanOrEqual(7)
  await projectToggle.click()
  await expect(chat).toBeVisible()
  await collapse.click()
  await page.reload()
  await loadSidebar(page)
  await expect(project).toBeVisible()
  await expect(chat).toHaveCount(0)
  await expand.click()
  await expect(chat).toBeVisible()

  const headerBox = (await header.boundingBox())!
  expect(headerBox.height).toBe((await search.boundingBox())!.height)
  for (const button of await header.getByRole('button').all()) {
    const box = (await button.boundingBox())!
    expect(Math.abs(box.y + box.height / 2 - (headerBox.y + headerBox.height / 2))).toBeLessThanOrEqual(1)
  }
  await page.mouse.move(400, 100)
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/projects-header.png') })
})

for (const touch of [false, true]) {
  test(`reorders projects and chats with the ${touch ? 'touch' : 'desktop'} drag handler`, async ({ page }) => {
    await openSidebar(page, { touch })
    const chatRows = (prefix: string) => page.locator(`[data-dnd-key^="session:${prefix}-"]`)
    const chatRow = (name: string) => page.locator(`[data-dnd-key="session:${name}"]`)
    const chatIds = (prefix: string) => chatRows(prefix).evaluateAll(rows => rows.map(row => row.getAttribute('data-dnd-key')!.slice('session:'.length)))
    const drag = async (source: Locator, target: Locator, label: string, after: boolean) => {
      await target.scrollIntoViewIfNeeded()
      const bounds = (await target.boundingBox())!
      const position = { x: bounds.width / 2, y: bounds.height * (after ? 0.85 : 0.15) }
      if (!touch) {
        await source.dragTo(target, { targetPosition: position })
        return
      }
      const handle = (await source.getByRole('button', { name: `Drag ${label}`, exact: true }).boundingBox())!
      await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2)
      await page.mouse.down()
      await page.mouse.move(bounds.x + position.x, bounds.y + position.y, { steps: 5 })
      await expect(target).toHaveCSS('box-shadow', /inset/)
      await page.mouse.up()
    }

    await expect.poll(() => projectIds(page)).toEqual(['project-1', 'project-2', 'project-3', 'project-4', 'project-5'])
    await expect.poll(() => chatIds('Project chat')).toEqual(['Project chat-1', 'Project chat-2', 'Project chat-3'])
    await expect.poll(() => chatIds('Personal chat')).toEqual(['Personal chat-1', 'Personal chat-2', 'Personal chat-3'])

    await drag(projectRow(page, 'project-2'), projectRow(page, 'project-1'), 'Project 2', false)
    await drag(chatRow('Project chat-1'), chatRow('Project chat-3'), 'Project chat 1', true)
    await drag(chatRow('Personal chat-3'), chatRow('Personal chat-1'), 'Personal chat 3', false)

    const expectManualOrder = async () => {
      await expect.poll(() => projectIds(page)).toEqual(['project-2', 'project-1', 'project-3', 'project-4', 'project-5'])
      await expect.poll(() => chatIds('Project chat')).toEqual(['Project chat-2', 'Project chat-3', 'Project chat-1'])
      await expect.poll(() => chatIds('Personal chat')).toEqual(['Personal chat-3', 'Personal chat-1', 'Personal chat-2'])
    }
    await expectManualOrder()
    await page.reload()
    await loadSidebar(page)
    await expectManualOrder()
  })
}

test.describe('mobile status filters', () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } })

  test('center each icon and reveal unread chats in collapsed projects', async ({ page }) => {
    await openSidebar(page, { touch: true })
    await page.setViewportSize({ width: 390, height: 844 })
    const project = projectRow(page, 'project-1')
    const chat = page.locator('[data-dnd-key="session:Project chat-1"]')
    await project.getByRole('button', { name: 'Collapse project', exact: true }).click()
    await expect(chat).toHaveCount(0)

    const filters = page.getByRole('group', { name: 'Filter chats by status' })
    for (const button of await filters.getByRole('button').all()) {
      const box = (await button.boundingBox())!
      const icon = (await button.locator('svg').boundingBox())!
      expect(box.width).toBeCloseTo(box.height)
      expect(icon.x + icon.width / 2).toBeCloseTo(box.x + box.width / 2)
      expect(icon.y + icon.height / 2).toBeCloseTo(box.y + box.height / 2)
    }

    await filters.getByRole('button', { name: 'Unread', exact: true }).click()
    await expect(chat).toBeVisible()
    await filters.getByRole('button', { name: 'All chats' }).click()
    await expect(chat).toHaveCount(0)
  })
})


test('forks appear below their parent in project and personal chats', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 760 })
  await page.goto('/src/e2e-fixtures/index.html?forks=1')
  await loadSidebar(page)
  const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
  const chatRow = (id: string) => sidebar.locator(`[data-dnd-key="session:${id}"]`)
  const expectChild = async (parent: string, child: string) => {
    await expect(chatRow(parent)).toBeVisible()
    await expect(chatRow(child)).toBeVisible()
    const parentBounds = (await chatRow(parent).boundingBox())!
    const childBounds = (await chatRow(child).boundingBox())!
    expect(childBounds.x).toBeGreaterThan(parentBounds.x)
    expect(childBounds.y).toBeGreaterThan(parentBounds.y)
    expect(childBounds.y - parentBounds.y - parentBounds.height).toBeLessThan(8)

    const parentGrip = chatRow(parent).locator('.lucide-grip-vertical')
    const forkArrow = chatRow(child).locator('.lucide-corner-down-right')
    await expect(parentGrip).toBeVisible()
    await expect(forkArrow).toBeVisible()
    const gripBounds = (await parentGrip.boundingBox())!
    const arrowBounds = (await forkArrow.boundingBox())!
    expect(arrowBounds.x + arrowBounds.width / 2).toBeCloseTo(gripBounds.x + gripBounds.width / 2)
    expect(arrowBounds.x + arrowBounds.width).toBeLessThanOrEqual(childBounds.x + 0.5)
  }
  await expectChild('Project chat-3', 'terminal-fork')
  await expectChild('terminal-fork', 'watcher-fork')
  await expectChild('Personal chat-3', 'manual-fork')

  const gripToLabel = async (row: Locator, label: string) => {
    const grip = (await row.locator('.lucide-grip-vertical').boundingBox())!
    const text = (await row.getByText(label, { exact: true }).boundingBox())!
    return text.x - (grip.x + grip.width)
  }
  const leadingGaps = async (row: Locator, label: string, hasArrow: boolean) => {
    const gripSlot = row.locator('.lucide-grip-vertical').locator('..')
    const iconSlot = gripSlot.locator('xpath=following-sibling::*[1]')
    const grip = (await gripSlot.boundingBox())!
    const icon = (await iconSlot.boundingBox())!
    const text = (await row.getByText(label, { exact: true }).boundingBox())!
    const arrow = hasArrow ? (await row.locator('.lucide-corner-down-right').boundingBox())! : null
    return {
      arrowToGrip: arrow ? grip.x - (arrow.x + arrow.width) : null,
      gripToIcon: icon.x - (grip.x + grip.width),
      iconToLabel: text.x - (icon.x + icon.width),
    }
  }
  const project = projectRow(page, 'project-1')
  const projectSpacing = await gripToLabel(project, 'Project 1')
  const projectGaps = await leadingGaps(project, 'Project 1', false)
  expect(projectGaps.gripToIcon).toBeCloseTo(projectGaps.iconToLabel, 0)
  for (const [id, label, hasArrow] of [
    ['Project chat-3', 'Rust migration', false],
    ['terminal-fork', 'Background terminal · Rust migration', true],
    ['watcher-fork', 'Build review', true],
    ['manual-fork', 'Fork · Release notes', true],
  ] as const) {
    expect(await gripToLabel(chatRow(id), label)).toBeCloseTo(projectSpacing)
    const gaps = await leadingGaps(chatRow(id), label, hasArrow)
    expect(gaps.gripToIcon).toBeCloseTo(gaps.iconToLabel, 0)
    if (hasArrow) {
      expect(gaps.arrowToGrip).toBeCloseTo(gaps.gripToIcon, 0)
      expect(gaps.arrowToGrip).toBeCloseTo(gaps.iconToLabel, 0)
    }
  }

  await chatRow('manual-fork').click()
  await expect(chatRow('manual-fork')).toHaveClass(/bg-secondary/)
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/session-sidebar-subchats.png') })
})


test('collapses nested subchats locally and with the sidebar controls', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 1000 })
  await page.goto('/src/e2e-fixtures/index.html?forks=1')
  await loadSidebar(page)
  const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
  const chatRow = (id: string) => sidebar.locator(`[data-dnd-key="session:${id}"]`)
  const projectParent = chatRow('Project chat-3')
  const watcher = chatRow('terminal-fork')
  const grandchild = chatRow('watcher-fork')
  const personalParent = chatRow('Personal chat-3')
  const personalChild = chatRow('manual-fork')
  const collapse = (row: Locator) => row.getByRole('button', { name: 'Collapse subchats' })
  const expand = (row: Locator) => row.getByRole('button', { name: 'Expand subchats' })

  await expect(grandchild).toBeVisible()
  await collapse(watcher).click()
  await expect(grandchild).toHaveCount(0)
  await collapse(projectParent).click()
  await expect(watcher).toHaveCount(0)
  await expect(personalChild).toBeVisible()
  await expect(projectParent).not.toHaveClass(/bg-secondary/)
  await page.reload()
  await loadSidebar(page)
  await expect(expand(projectParent)).toHaveAttribute('aria-expanded', 'false')
  await expand(projectParent).click()
  await expect(expand(watcher)).toBeVisible()
  await expect(grandchild).toHaveCount(0)

  await sidebar.getByRole('button', { name: 'Collapse all', exact: true }).click()
  await expect(expand(personalParent)).toBeVisible()
  await expect(personalChild).toHaveCount(0)
  await projectRow(page, 'project-1').getByRole('button', { name: 'Expand project' }).click()
  await expect(expand(projectParent)).toBeVisible()
  await expect(watcher).toHaveCount(0)
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/session-sidebar-collapsed-subchats.png') })

  await sidebar.getByRole('button', { name: 'Expand all', exact: true }).click()
  await expect(collapse(projectParent)).toHaveAttribute('aria-expanded', 'true')
  await expect(grandchild).toBeVisible()
  await expect(personalChild).toBeVisible()
})


test('the mobile sidebar applies live events and catches up after being hidden', async ({ page }) => {
  const sockets: WebSocketRoute[] = []
  await page.routeWebSocket(url => url.searchParams.get('token')?.startsWith('fixture.') === true, socket => { sockets.push(socket) })
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/src/e2e-fixtures/index.html?touch=1&live=1')
  await loadSidebar(page)
  await expect.poll(() => sockets.length).toBe(1)
  await expect(projectRow(page, 'project-1')).toBeVisible()

  const liveChat = await page.evaluate(async () => {
    const fixture = await import('/src/e2e-fixtures/session-selector-show-more.tsx')
    return fixture.renameProjectChat('Project chat-1', 'Release notes updated live')
  })
  sockets[0].send(JSON.stringify({ type: 'chat.updated', payload: { session: liveChat } }))
  await expect(page.getByText('Release notes updated live')).toBeVisible()

  const projectActivity = await page.evaluate(async () => {
    const fixture = await import('/src/e2e-fixtures/session-selector-show-more.tsx')
    return fixture.touchGatewayProject('project-2', '2026-07-01T08:00:00.000Z')
  })
  sockets[0].send(JSON.stringify({ type: 'project.activity', payload: projectActivity }))
  await expect.poll(async () => (await projectIds(page))[0]).toBe('project-2')

  await page.evaluate(async () => {
    Object.defineProperty(document, 'hidden', { configurable: true, value: true })
    document.dispatchEvent(new Event('visibilitychange'))
    const fixture = await import('/src/e2e-fixtures/session-selector-show-more.tsx')
    fixture.renameProjectChat('Project chat-2', 'Build review recovered on resume')
  })
  await expect(page.getByText('Build review recovered on resume')).toHaveCount(0)
  await page.evaluate(async () => {
    const fixture = await import('/src/e2e-fixtures/session-selector-show-more.tsx')
    const snapshotReady = fixture.holdNextProjectIndex()
    Reflect.deleteProperty(document, 'hidden')
    document.dispatchEvent(new Event('visibilitychange'))
    await snapshotReady
  })
  await expect.poll(() => sockets.length).toBe(2)

  const newerChat = await page.evaluate(async () => {
    const fixture = await import('/src/e2e-fixtures/session-selector-show-more.tsx')
    return fixture.renameProjectChat('Project chat-1', 'Release notes finalized')
  })
  sockets[1].send(JSON.stringify({ type: 'chat.updated', payload: { session: newerChat } }))
  await expect(page.getByText('Release notes finalized')).toBeVisible()
  await page.evaluate(async () => {
    const fixture = await import('/src/e2e-fixtures/session-selector-show-more.tsx')
    fixture.releaseHeldProjectIndex()
  })
  await expect(page.getByText('Build review recovered on resume')).toBeVisible()
  await expect(page.getByText('Release notes finalized')).toBeVisible()
  await expect.poll(async () => (await projectIds(page))[0]).toBe('project-2')
  await page.getByRole('complementary', { name: 'Projects and chats' }).screenshot({
    path: path.resolve(__dirname, '../../.jait/shots/sidebar-live-sync.png'),
  })
})
