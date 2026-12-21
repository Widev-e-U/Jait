import { expect, test, type Locator, type Page, type WebSocketRoute } from '@playwright/test'
import path from 'node:path'

// The order saved by an earlier drag, made when only the first five projects were loaded.
const savedOrder = ['project-3', 'project-1', 'project-2', 'project-5', 'project-4']

const projectIds = (page: Page) => page.locator('[data-dnd-key^="project:"]').evaluateAll(
  rows => rows.map(row => row.getAttribute('data-dnd-key')!.slice('project:'.length)),
)
const projectRow = (page: Page, id: string) => page.locator(`[data-dnd-key="project:${id}"]`)
const openProject = (page: Page, title = 'Project 1') => page.getByRole('button', { name: `Chats in ${title}`, exact: true })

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

test('sidebar section headers collapse independently and search reveals collapsed projects', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 900 })
  await page.goto('/src/e2e-fixtures/index.html?status=1&preview=1&sections=1')
  await loadSidebar(page)

  const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
  const projects = sidebar.getByRole('button', { name: 'Projects', exact: true })
  const personal = sidebar.getByRole('button', { name: 'Personal chats', exact: true })
  const agents = sidebar.getByRole('button', { name: 'Agents & Team Chats', exact: true })
  const jait = projectRow(page, 'project-1')
  const personalChat = sidebar.getByText('Personal chat 1', { exact: true })
  const releaseAssistant = sidebar.getByText('Release assistant', { exact: true })
  const search = sidebar.getByRole('searchbox', { name: 'Search chats and projects' })

  await openProject(page, 'Jait').click()
  await expect(jait.getByText('Local-first agent workspace')).toHaveCount(0)
  await expect(sidebar.getByRole('separator', { name: /Resize/ })).toHaveCount(0)

  await projects.focus()
  await projects.press('Enter')
  await expect(projects).toHaveAttribute('aria-expanded', 'false')
  await expect(jait).toBeHidden()
  await expect(personalChat).toBeVisible()
  await expect(sidebar.getByRole('button', { name: 'New project' })).toBeVisible()

  await personal.click()
  await expect(personalChat).toBeHidden()
  await expect(releaseAssistant).toBeVisible()
  await agents.click()
  await expect(releaseAssistant).toBeHidden()
  await expect(agents).toHaveAttribute('aria-expanded', 'false')
  await page.setViewportSize({ width: 800, height: 224 })
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/jait-collapsible-sidebar-closed.png') })
  await page.setViewportSize({ width: 800, height: 900 })

  await search.fill('local-first')
  await expect(jait).toBeVisible()
  await search.clear()
  await expect(jait).toBeHidden()
  await expect(personalChat).toBeHidden()

  await projects.click()
  await expect(openProject(page, 'Jait')).toHaveAttribute('aria-expanded', 'true')
  await personal.click()
  await agents.click()
  await expect(releaseAssistant).toBeVisible()
  await page.mouse.move(0, 0)
  for (const header of [projects, personal, agents]) {
    const title = header.locator('span')
    const arrow = header.locator('svg')
    await expect(arrow).toHaveCSS('opacity', '0')
    await title.hover()
    await expect(arrow).toHaveCSS('opacity', '1')
    const titleBox = (await title.boundingBox())!
    expect((await arrow.boundingBox())!.x).toBeGreaterThan(titleBox.x + titleBox.width)
    await page.mouse.move(0, 0)
    await expect(arrow).toHaveCSS('opacity', '0')
  }
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/jait-collapsible-sidebar-open.png') })
  await projects.getByText('Projects', { exact: true }).hover()
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/jait-sidebar-section-arrow-hover.png') })

  await personal.click()
  await expect(personalChat).toBeHidden()
  await sidebar.getByRole('region', { name: 'Chats', exact: true }).getByRole('button', { name: 'New personal chat' }).click()
  await expect(page.getByRole('status')).toHaveText('Personal chat draft')
})

test.describe('sidebar metadata layout', () => {
  test.use({ locale: 'de-DE', timezoneId: 'UTC' })

  test('aligns provider icons beside relative and localized dates', async ({ page }) => {
    await page.setViewportSize({ width: 800, height: 720 })
    await page.clock.setFixedTime(new Date('2026-07-04T12:00:00Z'))
    await page.goto('/src/e2e-fixtures/index.html?preview=1&sections=1&sidebarMetadata=1')
    await loadSidebar(page)

    const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
    await openProject(page).click()
    const recent = sidebar.locator('[data-dnd-key="session:Personal chat-2"]')
    const older = sidebar.locator('[data-dnd-key="session:Personal chat-1"]')
    const projectChat = sidebar.locator('[data-dnd-key="session:Project chat-2"]')
    const agent = sidebar.getByRole('button', { name: 'Release assistant' })
    await expect(recent.locator('time')).toHaveText('3m ago')
    await expect(older.locator('time')).toHaveText('3.7.2026')
    await expect(agent.locator('time')).toHaveText('2m ago')

    const recentIcon = recent.getByRole('img', { name: /Codex/i })
    const olderIcon = older.getByRole('img', { name: /Claude/i })
    for (const width of [320, 390, 800]) {
      await page.setViewportSize({ width, height: 720 })
      expect((await recentIcon.boundingBox())!.x).toBe((await olderIcon.boundingBox())!.x)
    }

    for (const [row, provider] of [[recent, /Codex/i], [older, /Claude/i], [projectChat, 'Jait']] as const) {
      const icon = await row.getByRole('img', { name: provider }).boundingBox()
      const time = await row.locator('time').boundingBox()
      expect(icon).not.toBeNull()
      expect(time).not.toBeNull()
      const gap = time!.x - icon!.x - icon!.width
      expect(gap).toBeGreaterThanOrEqual(0)
      expect(gap).toBeLessThanOrEqual(8)
    }
    await expect(agent.getByRole('img', { name: /Codex · GPT 6.2 Sol/i })).toBeVisible()

    await sidebar.getByRole('button', { name: 'Projects', exact: true }).getByText('Projects').hover()
    await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/jait-sidebar-compact-metadata.png') })
  })
})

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

test('marks one chat or a whole project as read from the sidebar menus', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 900 })
  await page.goto('/src/e2e-fixtures/index.html?status=1&preview=1&readActions=1')
  await loadSidebar(page)

  const project = projectRow(page, 'project-1')
  const unreadCount = (count: number) => project.locator(`[aria-label="Unread chats: ${count}"]`)
  const personal = page.locator('[data-dnd-key="session:Personal chat-1"]')
  const unreadPersonal = personal.getByText('Personal chat 1', { exact: true })
  await expect(unreadPersonal).toHaveClass(/font-bold/)

  await openProject(page, 'Jait').click()
  await expect(unreadCount(43)).toBeVisible()
  await page.locator('[data-dnd-key="session:Project chat-3"]').click({ button: 'right' })
  const markChat = page.getByRole('menuitem', { name: 'Mark as read', exact: true })
  await expect(markChat).toBeEnabled()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-mark-as-read.png'), animations: 'disabled' })
  await markChat.click()
  await expect(unreadCount(42)).toBeVisible()
  await expect(unreadPersonal).toHaveClass(/font-bold/)

  await project.getByText('Jait', { exact: true }).click({ button: 'right' })
  const markProject = page.getByRole('menuitem', { name: 'Mark all as read' })
  await expect(markProject).toBeVisible()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/project-mark-all-as-read.png'), animations: 'disabled' })
  await markProject.click()
  await expect(project.locator('[aria-label^="Unread chats:"]')).toHaveCount(0)
  await expect(unreadPersonal).toHaveClass(/font-bold/)

  await personal.click({ button: 'right' })
  await markChat.click()
  await expect(unreadPersonal).not.toHaveClass(/font-bold/)
})

test('new activity lifts a read chat above a saved sidebar order', async ({ page }) => {
  await page.clock.setFixedTime(new Date('2026-12-21T12:00:00Z'))
  // An old, undated save must not freeze the personal list on upgrade.
  await page.addInitScript(() => {
    const key = 'jait.sidebar.manualOrder.v1'
    if (!localStorage.getItem(key)) localStorage.setItem(key, JSON.stringify({
      'sessions:personal': ['Personal chat-3', 'Personal chat-2', 'Personal chat-1'],
    }))
  })
  await page.setViewportSize({ width: 800, height: 900 })
  await page.goto('/src/e2e-fixtures/index.html?archive=1')
  await loadSidebar(page)
  const rows = (prefix: string) => page.locator(`[data-dnd-key^="session:${prefix} chat-"]`)
  await openProject(page).click()
  for (const prefix of ['Project', 'Personal']) {
    await expect(rows(prefix).first()).toHaveAttribute('data-dnd-key', `session:${prefix} chat-1`)
    await rows(prefix).nth(1).click({ button: 'right' })
    await page.getByRole('menuitem', { name: 'Move chat to top' }).click()
    await expect(rows(prefix).first()).toHaveAttribute('data-dnd-key', `session:${prefix} chat-2`)
  }
  await page.clock.setFixedTime(new Date('2026-12-21T12:02:00Z'))
  await page.goto('/src/e2e-fixtures/index.html?archive=1&reactivated=1')
  await loadSidebar(page)
  await openProject(page).click()
  for (const prefix of ['Project', 'Personal']) {
    await expect.poll(() => rows(prefix).evaluateAll(items => items.map(item => item.getAttribute('data-dnd-key'))))
      .toEqual([3, 2, 1].map(id => `session:${prefix} chat-${id}`))
  }
  await page.getByRole('complementary').screenshot({ path: path.resolve(__dirname, '../../.jait/shots/sidebar-activity.png') })
})

test('offers Move chat to top from search results and applies it to the full lists', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 900 })
  await page.goto('/src/e2e-fixtures/index.html?archive=1')
  await loadSidebar(page)

  const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
  const search = sidebar.getByRole('searchbox', { name: 'Search chats and projects' })
  const chatIds = (prefix: string) => sidebar.locator(`[data-dnd-key^="session:${prefix}-"]`).evaluateAll(
    rows => rows.map(row => row.getAttribute('data-dnd-key')!.slice('session:'.length)),
  )
  const moveChatToTop = async (id: string) => {
    await page.locator(`[data-dnd-key="session:${id}"]`).click({ button: 'right' })
    const item = page.getByRole('menuitem', { name: 'Move chat to top' })
    await expect(item).toBeVisible()
    await expect(item).toBeEnabled()
    return item
  }

  // A personal chat found by searching can be moved to the top of the
  // personal list, even though it is the only search result.
  await expect.poll(() => chatIds('Personal chat')).toEqual(['Personal chat-1', 'Personal chat-2', 'Personal chat-3'])
  await search.fill('Personal chat 3')
  await expect.poll(() => chatIds('Personal chat')).toEqual(['Personal chat-3'])
  const personalMoveToTop = await moveChatToTop('Personal chat-3')
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/search-move-chat-to-top.png'), animations: 'disabled' })
  await personalMoveToTop.click()
  await search.clear()
  await expect.poll(() => chatIds('Personal chat')).toEqual(['Personal chat-3', 'Personal chat-1', 'Personal chat-2'])

  // A project chat moved while searching lands on top of its project's full
  // list, preserving the manual order of the other chats ([2, 1] below)
  // instead of falling back to the search display order.
  await openProject(page).click()
  await expect.poll(() => chatIds('Project chat')).toEqual(['Project chat-1', 'Project chat-2', 'Project chat-3'])
  await (await moveChatToTop('Project chat-2')).click()
  await expect.poll(() => chatIds('Project chat')).toEqual(['Project chat-2', 'Project chat-1', 'Project chat-3'])

  await search.fill('Project chat ')
  await expect.poll(() => chatIds('Project chat')).toEqual(['Project chat-1', 'Project chat-2', 'Project chat-3'])
  await (await moveChatToTop('Project chat-3')).click()
  await search.clear()
  await expect.poll(() => chatIds('Project chat')).toEqual(['Project chat-3', 'Project chat-2', 'Project chat-1'])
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

test('project folders collapse and expand from the list header', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 1000 })
  await page.goto('/src/e2e-fixtures/index.html?folders=1')
  await loadSidebar(page)
  const header = page.locator('[data-dnd-key="zone:root"]')
  const parent = projectRow(page, 'project-1')
  const child = projectRow(page, 'project-2')
  await expect(child).toBeVisible()
  await header.getByRole('button', { name: 'Collapse all', exact: true }).click()
  await expect(parent).toBeVisible()
  await expect(child).toHaveCount(0)
  await page.reload()
  await loadSidebar(page)
  await expect(parent.getByRole('button', { name: 'Expand folder' })).toBeVisible()
  await expect(child).toHaveCount(0)
  await header.getByRole('button', { name: 'Expand all', exact: true }).click()
  await expect(child).toBeVisible()
  await openProject(page, 'Project 2').click()
  await expect(openProject(page, 'Project 2')).toHaveAttribute('aria-expanded', 'true')
  await expect(page.getByText('No chats yet.')).toBeVisible()
})

test('waiting badges disappear at zero and slide up when their count changes', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 600 })
  await page.goto('/src/e2e-fixtures/index.html?status=1')
  await loadSidebar(page)
  const project = projectRow(page, 'project-1')
  const waiting = project.getByRole('button', { name: /^Waiting chats:/ })
  const change = page.getByRole('button', { name: 'Change waiting count' })
  await expect(openProject(page, 'Jait')).toBeVisible()
  await expect(waiting).toHaveCount(0)

  await page.addStyleTag({ content: ':root { --motion-overlay: 2s; }' })
  for (const count of [1, 2]) {
    await change.click()
    await expect(waiting).toHaveAccessibleName(`Waiting chats: ${count}`)
    const number = waiting.locator('[data-badge-text]').locator('..')
    await expect(number).toHaveCSS('animation-name', 'jait-chat-count-enter')
    expect(await number.evaluate(element => {
      const animation = element.getAnimations()[0]
      return animation?.effect instanceof KeyframeEffect && animation.effect.getKeyframes().map(frame => frame.transform)
    })).toEqual(['translateY(8px)', 'translateY(0px)'])
  }
  await change.click()
  await expect(waiting).toHaveCount(0)

  await page.emulateMedia({ reducedMotion: 'reduce' })
  await change.click()
  await expect(waiting).toHaveAccessibleName('Waiting chats: 1')
  await expect(waiting.locator('[data-badge-text]').locator('..')).toHaveCSS('animation-name', 'none')
  await page.getByRole('complementary', { name: 'Projects and chats' }).screenshot({
    path: path.resolve(__dirname, '../../.jait/shots/project-counts-slide.png'),
    animations: 'disabled',
  })
})

test('project badges filter only that project by the counted status', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 650 })
  await page.goto('/src/e2e-fixtures/index.html?status=1')
  await loadSidebar(page)
  const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
  const counts = projectRow(page, 'project-1').getByRole('group', { name: 'Chat counts' })
  const chats = sidebar.getByRole('region', { name: 'Chats in Jait' })
  const chatRows = chats.locator('[data-dnd-key^="session:"]')
  const changeWaitingCount = page.getByRole('button', { name: 'Change waiting count' })

  await expect(chats).toHaveCount(0)
  const running = counts.getByRole('button', { name: 'Running chats: 1' })
  await running.press('Enter')
  await expect(running).toBeFocused()
  await expect(running).toHaveAttribute('aria-pressed', 'true')
  await expect(chatRows).toHaveCount(1)
  await expect(chatRows.first()).toHaveAttribute('data-dnd-key', 'session:Project chat-2')
  await expect(projectRow(page, 'project-2')).toBeVisible()
  await expect(sidebar.getByText('Personal chat 1', { exact: true })).toBeVisible()

  await changeWaitingCount.click()
  await counts.getByRole('button', { name: 'Waiting chats: 1' }).click()
  await expect(running).toHaveAttribute('aria-pressed', 'false')
  await expect(chatRows).toHaveCount(1)
  await expect(chatRows.first()).toContainText('Clean up the settings panel')
  await changeWaitingCount.click()
  await expect(chatRows).toHaveCount(2)
  await changeWaitingCount.click()
  const emptyWaiting = counts.getByRole('button', { name: 'Waiting chats: 0' })
  await expect(emptyWaiting).toHaveAttribute('aria-pressed', 'true')
  await expect(chats.getByText('No matching chats.')).toBeVisible()
  await emptyWaiting.click()
  await expect(emptyWaiting).toHaveCount(0)
  await expect(chatRows).toHaveCount(10)

  await changeWaitingCount.click()
  const error = counts.getByRole('button', { name: 'Error chats: 1' })
  await error.click()
  await expect(error).toHaveAttribute('aria-pressed', 'true')
  await expect(chatRows).toHaveCount(1)
  await expect(chatRows.first()).toContainText('Reconnect after an interrupted stream')
  await page.mouse.move(350, 60)
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/project-chat-count-filter.png'), animations: 'disabled' })

  const unread = counts.getByRole('button', { name: 'Unread chats: 42' })
  await unread.click()
  await expect(unread).toHaveAttribute('aria-pressed', 'true')
  await expect(chatRows).toHaveCount(10)
  for (const id of ['Project chat-1', 'Project chat-2', 'earlier-0']) {
    await expect(chats.locator(`[data-dnd-key="session:${id}"]`)).toHaveCount(0)
  }
  await unread.click()
  await expect(unread).toHaveAttribute('aria-pressed', 'false')
  await expect(chats.locator('[data-dnd-key="session:Project chat-2"]')).toBeVisible()
})

test('expands one project inline and keeps the project list and personal chats available', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 500 })
  await page.goto('/src/e2e-fixtures/index.html?status=1')
  await page.evaluate(() => document.documentElement.classList.add('dark'))
  await loadSidebar(page)
  const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
  const project = projectRow(page, 'project-1')
  const chats = sidebar.locator('[data-dnd-key^="session:Project chat"], [data-dnd-key^="session:earlier-"]')
  const counts = project.getByRole('group', { name: 'Chat counts' })
  for (const [label, count] of [['Running', 1], ['Unread', 43], ['Error', 1]] as const) {
    const badge = counts.getByRole('button', { name: `${label} chats: ${count}` }).locator(':scope > span')
    await expect(badge).toHaveText(String(count))
    await expect.poll(() => badge.evaluate(element => {
      const numeral = element.querySelector<HTMLElement>('[data-badge-text]')!
      const baseline = numeral.querySelector<HTMLElement>('[data-badge-baseline]')!.getBoundingClientRect()
      const text = numeral.getBoundingClientRect()
      const { x, y, width, height } = element.getBoundingClientRect()
      const style = getComputedStyle(numeral)
      const canvas = document.createElement('canvas').getContext('2d')!
      canvas.font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`
      const ink = canvas.measureText(numeral.textContent!)
      const inkX = text.left + (ink.actualBoundingBoxRight - ink.actualBoundingBoxLeft) / 2
      const inkY = baseline.top + (ink.actualBoundingBoxDescent - ink.actualBoundingBoxAscent) / 2
      return Math.max(Math.abs(inkX - (x + width / 2)), Math.abs(inkY - (y + height / 2)))
    })).toBeLessThan(0.1)
  }
  await expect(counts.getByRole('button')).toHaveCount(3)
  const runningRing = counts.getByRole('button', { name: 'Running chats: 1' }).locator(':scope > span > span').first()
  await expect(runningRing).toHaveCSS('animation-name', 'spin')
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await expect(runningRing).toHaveCSS('animation-name', 'none')
  await expect(projectRow(page, 'project-2').getByRole('group', { name: 'Chat counts' })).toHaveCount(0)
  await expect(chats).toHaveCount(0)
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/project-list.png'), animations: 'disabled' })

  await project.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/project-status-counts.png') })

  await openProject(page, 'Jait').focus()
  await page.keyboard.press('Enter')
  await expect(openProject(page, 'Jait')).toBeFocused()
  await expect(openProject(page, 'Jait')).toHaveAttribute('aria-expanded', 'true')
  await expect(counts.getByRole('button')).toHaveCount(3)
  await expect(sidebar.getByText('/home/jakob/jait', { exact: true })).toBeVisible()
  await expect(sidebar.getByText('Local-first agent workspace')).toHaveCount(0)
  await expect(sidebar.getByRole('button', { name: 'New chat in Jait' })).toBeVisible()
  await expect(projectRow(page, 'project-2')).toBeVisible()
  await expect(sidebar.getByText('Personal chat 1', { exact: true })).toBeVisible()
  // A project lists its 10 newest chats until "Show older" is used.
  await expect(chats).toHaveCount(10)
  await expect(chats.filter({ hasText: 'Review chat sidebar navigation' })).toHaveAttribute('draggable', 'true')
  await expect(chats.filter({ hasText: 'Reconnect after an interrupted stream' }).getByLabel('Last reply failed')).toBeVisible()
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/project-chats.png'), animations: 'disabled' })

  const search = sidebar.getByRole('searchbox', { name: 'Search chats and projects' })
  await search.fill('release notes')
  await expect(chats).toHaveCount(1)
  await expect(chats.first()).toContainText('Prepare release notes')
  await search.clear()
  await expect(chats).toHaveCount(10)

  const chatHistory = sidebar.getByRole('region', { name: 'Chats in Jait' })
  const showOlder = chatHistory.getByRole('button', { name: 'Show older' })
  await showOlder.click()
  await expect(chats).toHaveCount(20)
  await expect(chats.nth(9)).toHaveAttribute('data-dnd-key', 'session:earlier-6')
  await expect(chats.nth(10)).toHaveAttribute('data-dnd-key', 'session:earlier-7')
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/project-chat-history.png'), animations: 'disabled' })
  for (const count of [30, 40, 45]) {
    await showOlder.click()
    await expect(chats).toHaveCount(count)
  }
  await expect(chats.last()).toContainText('Prepare release notes')
  await expect(sidebar.getByRole('button', { name: 'Show older' })).toHaveCount(0)
  await openProject(page, 'Project 2').click()
  await expect(openProject(page, 'Jait')).toHaveAttribute('aria-expanded', 'false')
  await expect(openProject(page, 'Project 2')).toHaveAttribute('aria-expanded', 'true')
  await expect(sidebar.getByRole('region', { name: 'Chats in Project 2' })).toBeVisible()
  await expect(projectRow(page, 'project-2')).toBeVisible()
  await expect(sidebar.getByRole('searchbox')).toHaveValue('')
  await expect(chats).toHaveCount(0)
})

for (const kind of ['Project', 'Personal'] as const) {
  test(`${kind} chat history keeps the mounted rows bounded when showing older chats`, async ({ page }) => {
    await page.setViewportSize({ width: 800, height: 640 })
    await page.goto('/src/e2e-fixtures/index.html?longHistory=1')
    await loadSidebar(page)

    const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
    if (kind === 'Project') await openProject(page).click()
    const history = kind === 'Project'
      ? sidebar.getByRole('region', { name: 'Chats in Project 1' })
      : sidebar.getByRole('region', { name: 'Chats', exact: true })
    const rows = history.locator(`[data-dnd-key^="session:${kind.toLowerCase()}-history-"]`)
    const showOlder = history.getByRole('button', { name: 'Show older', exact: true })

    const pageSize = kind === 'Project' ? 10 : 20
    await expect(rows).toHaveCount(pageSize)
    for (let count = pageSize; count < 100; count += pageSize) {
      await showOlder.scrollIntoViewIfNeeded()
      await showOlder.press('Enter')
      await expect(showOlder).toBeFocused()
    }
    await showOlder.scrollIntoViewIfNeeded()

    const olderChat = rows.filter({ hasText: `${kind} history chat 100` })
    await expect(olderChat).toBeInViewport()
    await expect.poll(() => rows.count()).toBeLessThanOrEqual(45)
    await olderChat.click()
    await expect(olderChat).toHaveAttribute('aria-current', 'page')

    await olderChat.hover()
    await page.mouse.wheel(0, -6000)
    const newestChat = history.locator(`[data-dnd-key="session:${kind.toLowerCase()}-history-1"]`)
    await expect(newestChat).toBeInViewport()

    const search = sidebar.getByRole('searchbox', { name: 'Search chats and projects' })
    await search.fill(`${kind} history chat 240`)
    const searchResult = rows.filter({ hasText: `${kind} history chat 240` })
    await expect(searchResult).toBeInViewport()
    await searchResult.click()
    await expect(searchResult).toHaveAttribute('aria-current', 'page')
  })
}

test('switching projects opens the next one in place with its chats in view', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 600 })
  await page.goto('/src/e2e-fixtures/index.html?switch=1')
  await loadSidebar(page)
  await page.getByRole('button', { name: 'Show more projects' }).click()
  await expect(projectRow(page, 'project-10')).toHaveCount(1)
  const chats = (projectId: string) => page.locator(`[data-dnd-key^="session:${projectId}-chat-"]`)
  // Positions relative to the projects list's visible area, which starts at 0.
  const inList = (element: Locator) => element.evaluate((node) => {
    let list = node.parentElement!
    while (getComputedStyle(list).overflowY !== 'auto') list = list.parentElement!
    const view = list.getBoundingClientRect()
    const box = node.getBoundingClientRect()
    return { top: box.top - view.top, bottom: box.bottom - view.top, height: list.clientHeight }
  })
  const scrollList = (element: Locator, rowTop: number) => element.evaluate((node, rowTop) => {
    let list = node.parentElement!
    while (getComputedStyle(list).overflowY !== 'auto') list = list.parentElement!
    list.scrollTop += node.getBoundingClientRect().top - list.getBoundingClientRect().top - rowTop
  }, rowTop)
  const expectInView = async (element: Locator) => {
    const box = await inList(element)
    expect(box.top).toBeGreaterThanOrEqual(-0.5)
    expect(box.bottom).toBeLessThanOrEqual(box.height + 0.5)
  }

  await openProject(page, 'Project 1').click()
  await expect(chats('project-1')).toHaveCount(10)

  // Project 1's chats run past the top of the list and Project 5 sits below
  // them. Opening Project 5 closes that list, which used to pull Project 5 up
  // out of view.
  await scrollList(projectRow(page, 'project-5'), 100)
  expect((await inList(projectRow(page, 'project-1'))).bottom).toBeLessThan(0)
  const clickedAt = (await inList(projectRow(page, 'project-5'))).top
  await openProject(page, 'Project 5').click()
  await expect(openProject(page, 'Project 5')).toHaveAttribute('aria-expanded', 'true')
  await expect(chats('project-1')).toHaveCount(0)
  await expect(chats('project-5')).toHaveCount(3)
  expect(Math.abs((await inList(projectRow(page, 'project-5'))).top - clickedAt)).toBeLessThan(1)
  for (const chat of await chats('project-5').all()) await expectInView(chat)
  await page.getByRole('complementary', { name: 'Projects and chats' }).screenshot({
    path: path.resolve(__dirname, '../../.jait/shots/project-switch-in-place.png'),
    animations: 'disabled',
  })

  // Another pane selecting a chat in Project 1 opens it above the scrolled
  // list. Its row and the selected chat come into view instead of opening
  // above the visible area.
  await scrollList(projectRow(page, 'project-10'), 0)
  expect((await inList(projectRow(page, 'project-1'))).bottom).toBeLessThan(0)
  await page.getByRole('button', { name: 'Focus the Project 1 pane' }).click()
  await expect(openProject(page, 'Project 1')).toHaveAttribute('aria-expanded', 'true')
  await expectInView(projectRow(page, 'project-1'))
  await expectInView(page.locator('[data-dnd-key="session:project-1-chat-4"]'))
  await page.getByRole('complementary', { name: 'Projects and chats' }).screenshot({
    path: path.resolve(__dirname, '../../.jait/shots/project-switch-from-pane.png'),
    animations: 'disabled',
  })

  // Back to Project 5 from the other pane: it stays where it was, below.
  await scrollList(projectRow(page, 'project-5'), 100)
  const shownAt = (await inList(projectRow(page, 'project-5'))).top
  await page.getByRole('button', { name: 'Focus the Project 5 pane' }).click()
  await expect(openProject(page, 'Project 5')).toHaveAttribute('aria-expanded', 'true')
  expect(Math.abs((await inList(projectRow(page, 'project-5'))).top - shownAt)).toBeLessThan(1)
  for (const chat of await chats('project-5').all()) await expectInView(chat)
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
    await expect.poll(() => chatIds('Personal chat')).toEqual(['Personal chat-1', 'Personal chat-2', 'Personal chat-3'])
    await drag(projectRow(page, 'project-2'), projectRow(page, 'project-1'), 'Project 2', false)
    await drag(chatRow('Personal chat-3'), chatRow('Personal chat-1'), 'Personal chat 3', false)
    await openProject(page).click()
    await expect.poll(() => chatIds('Project chat')).toEqual(['Project chat-1', 'Project chat-2', 'Project chat-3'])
    await drag(chatRow('Project chat-1'), chatRow('Project chat-3'), 'Project chat 1', true)
    await expect.poll(() => chatIds('Project chat')).toEqual(['Project chat-2', 'Project chat-3', 'Project chat-1'])

    await page.reload()
    await loadSidebar(page)
    await expect.poll(() => projectIds(page)).toEqual(['project-2', 'project-1', 'project-3', 'project-4', 'project-5'])
    await expect.poll(() => chatIds('Personal chat')).toEqual(['Personal chat-3', 'Personal chat-1', 'Personal chat-2'])
    await openProject(page).click()
    await expect.poll(() => chatIds('Project chat')).toEqual(['Project chat-2', 'Project chat-3', 'Project chat-1'])
  })
}

test.describe('mobile status filters', () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } })

  test('filters Recent by both search and status and gives mobile search a full row', async ({ page }) => {
    await page.goto('/src/e2e-fixtures/index.html?touch=1&recentRunning=1&unread=1')
    await loadSidebar(page)

    const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
    const search = sidebar.getByRole('searchbox', { name: 'Search chats and projects' })
    const filters = sidebar.getByRole('group', { name: 'Filter chats by status' })
    const recent = sidebar.getByRole('region', { name: 'Recent chats' })
    const recentRows = recent.getByRole('button').filter({ hasNotText: /^Recent$/ })
    await expect(recentRows).toHaveCount(8)
    const searchBounds = (await search.locator('..').boundingBox())!
    const sidebarBounds = (await sidebar.boundingBox())!
    const filterBounds = (await filters.boundingBox())!
    expect(searchBounds.width).toBeGreaterThan(sidebarBounds.width - 24)
    expect(searchBounds.y + searchBounds.height).toBeLessThan(filterBounds.y)
    await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/recent-chats-mobile-search.png'), animations: 'disabled' })

    await filters.getByRole('button', { name: 'Unread', exact: true }).tap()
    await expect(recentRows).toHaveText([/^Outside visible projects 2/, /^Release assistant/, /^Project chat 1/])
    await filters.getByRole('button', { name: 'Running', exact: true }).tap()
    await expect(recentRows).toHaveText([/^Release assistant/])
    await search.fill('Outside visible')
    await expect(recent).toHaveCount(0)
    await filters.getByRole('button', { name: 'All chats', exact: true }).tap()
    await expect(recentRows).toHaveText([/^Outside visible projects 2/])
    await expect(sidebar.getByText('No matching projects or chats.')).toHaveCount(0)
    await search.fill('release assistant')
    await expect(recentRows).toHaveText([/^Release assistant/])
    await search.clear()
    await expect(recentRows).toHaveCount(8)
  })

  test('centers each status icon and filters within an open project', async ({ page }) => {
    await page.goto('/src/e2e-fixtures/index.html?touch=1&unread=1')
    await loadSidebar(page)
    const chat = page.locator('[data-dnd-key="session:Project chat-1"]')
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
    await openProject(page).tap()
    await expect(chat).toBeVisible()
    await filters.getByRole('button', { name: 'Running', exact: true }).tap()
    await expect(chat).toHaveCount(0)
    await expect(page.getByText('No matching chats.')).toBeVisible()
    await filters.getByRole('button', { name: 'All chats' }).tap()
    await expect(chat).toBeVisible()

    await openProject(page).tap()
    const badge = projectRow(page, 'project-1').getByRole('button', { name: 'Unread chats: 1' })
    await badge.tap()
    await expect(badge).toHaveAttribute('aria-pressed', 'true')
    await expect(chat).toBeVisible()
    await expect(page.locator('[data-dnd-key="session:Project chat-2"]')).toHaveCount(0)
    await badge.tap()
    await expect(page.locator('[data-dnd-key="session:Project chat-2"]')).toBeVisible()
  })
})


test('orders running and unread forks by activity and drops read forks below running chats', async ({ page }) => {
  test.slow()
  await page.setViewportSize({ width: 800, height: 600 })
  await page.goto('/src/e2e-fixtures/index.html?runningFirst=1')
  await loadSidebar(page)
  const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
  const chats = (scope: string) => sidebar.locator(`[data-dnd-key^="session:${scope} chat-"]`)
  const parent = /Review the latest reply/
  const fork = /Run the browser checks/
  const other = /Verify the chat sidebar/
  const readOrder = [other, parent, fork]
  const priorityOrder = [parent, fork, other]
  const personalChats = chats('Personal')
  // The fork has the latest activity, so its branch leads the running group.
  await expect(personalChats).toHaveText(priorityOrder)
  await openProject(page, 'Jait').click()
  const projectChats = chats('Project')
  await expect(projectChats).toHaveText(priorityOrder)
  for (const rows of [personalChats, projectChats]) {
    await expect(rows.filter({ hasText: fork }).locator('.lucide-corner-down-right')).toBeVisible()
  }
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-before-finishing.png'), animations: 'disabled' })

  await page.getByRole('button', { name: 'Finish older run' }).click()
  await expect(projectChats).toHaveText(priorityOrder)
  const finishedProjectChat = projectChats.getByText('Run the browser checks')
  await expect(finishedProjectChat).toHaveClass(/font-bold/)
  const projectParent = projectChats.filter({ hasText: parent })
  await projectParent.getByRole('button', { name: 'Collapse subchats' }).click()
  await expect(finishedProjectChat).toHaveCount(0)
  await projectParent.getByRole('button', { name: 'Expand subchats' }).click()
  await expect(projectChats).toHaveText(priorityOrder)
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-finished-unread.png'), animations: 'disabled' })

  await finishedProjectChat.click()
  await page.getByRole('button', { name: 'View latest reply' }).click()
  await expect(finishedProjectChat).toHaveClass(/font-normal/)
  // Read chats fall below the still-running chat immediately.
  await expect(projectChats).toHaveText(readOrder)
  await projectChats.getByText('Verify the chat sidebar').click()
  await expect(projectChats).toHaveText(readOrder)
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-finished-read.png'), animations: 'disabled' })

  await openProject(page, 'Jait').click()
  await expect(personalChats).toHaveText(priorityOrder)
  const finishedPersonalChat = personalChats.getByText('Run the browser checks')
  await finishedPersonalChat.click()
  await personalChats.getByText('Review the latest reply').click()
  await expect(personalChats).toHaveText(priorityOrder)
  await finishedPersonalChat.click()
  await page.getByRole('button', { name: 'View latest reply' }).click()
  await expect(finishedPersonalChat).toHaveClass(/font-normal/)
  await expect(personalChats).toHaveText(readOrder)
  await personalChats.getByText('Review the latest reply').click()
  await expect(personalChats).toHaveText(readOrder)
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
  await expectChild('Personal chat-3', 'manual-fork')
  await openProject(page).click()
  await expectChild('Project chat-3', 'terminal-fork')
  await expectChild('terminal-fork', 'watcher-fork')

  for (const [id, label, hasArrow] of [
    ['Project chat-3', 'Rust migration', false],
    ['terminal-fork', 'Background terminal · Rust migration', true],
    ['watcher-fork', 'Build review', true],
  ] as const) {
    const row = chatRow(id)
    const grip = (await row.locator('.lucide-grip-vertical').locator('..').boundingBox())!
    const icon = (await row.locator('.lucide-message-square').boundingBox())!
    const title = (await row.getByText(label, { exact: true }).boundingBox())!
    const toggle = id === 'watcher-fork' ? null : (await row.getByRole('button', { name: 'Collapse subchats' }).boundingBox())!
    const next = toggle ?? icon
    const gap = title.x - icon.x - icon.width
    expect(next.x - grip.x - grip.width).toBeCloseTo(gap, 0)
    if (toggle) expect(icon.x - toggle.x - toggle.width).toBeCloseTo(gap, 0)
    if (hasArrow) {
      const arrow = (await row.locator('.lucide-corner-down-right').boundingBox())!
      expect(grip.x - arrow.x - arrow.width).toBeCloseTo(gap, 0)
    }
  }

  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/session-sidebar-subchats.png') })
  await openProject(page).click()
  await chatRow('manual-fork').click()
  await expect(chatRow('manual-fork')).toHaveAttribute('aria-current', 'page')
})


test('shows a fork in its own project independently of its original parent', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/src/e2e-fixtures/index.html?forks=1&crossProjectFork=1')
  await page.evaluate(() => document.documentElement.classList.add('dark'))
  await loadSidebar(page)
  const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
  const fork = sidebar.locator('[data-dnd-key="session:moved-fork"]')
  await openProject(page).click()
  await expect(sidebar.getByText('Rust migration', { exact: true })).toBeVisible()
  await expect(fork).toHaveCount(0)

  await openProject(page, 'Project 2').click()
  await expect(openProject(page)).toHaveAttribute('aria-expanded', 'false')
  await expect(openProject(page)).toBeInViewport()
  await expect(sidebar.getByText('Release notes', { exact: true })).toBeInViewport()
  await expect(sidebar.getByRole('region', { name: 'Chats in Project 2' }).locator('[data-dnd-key="session:moved-fork"]')).toBeInViewport()
  await expect(fork.locator('.lucide-corner-down-right')).toHaveCount(0)
  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/project-chats-inline.png'), animations: 'disabled' })
})

test('preserves nested subchat collapse state when navigating and reloading', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 1000 })
  await page.goto('/src/e2e-fixtures/index.html?forks=1')
  await loadSidebar(page)
  const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
  const chatRow = (id: string) => sidebar.locator(`[data-dnd-key="session:${id}"]`)
  const projectParent = chatRow('Project chat-3')
  const watcher = chatRow('terminal-fork')
  const grandchild = chatRow('watcher-fork')
  const collapse = (row: Locator) => row.getByRole('button', { name: 'Collapse subchats' })
  const expand = (row: Locator) => row.getByRole('button', { name: 'Expand subchats' })

  await openProject(page).click()
  await expect(grandchild).toBeVisible()
  const chatIcon = projectParent.locator('.lucide-message-square')
  const title = projectParent.locator('.text-compact-label')
  await expect(chatIcon).toBeVisible()
  expect((await collapse(projectParent).boundingBox())!.x).toBeLessThan((await chatIcon.boundingBox())!.x)
  expect((await chatIcon.boundingBox())!.x).toBeLessThan((await title.boundingBox())!.x)
  await collapse(watcher).click()
  await expect(grandchild).toHaveCount(0)
  await collapse(projectParent).click()
  await expect(watcher).toHaveCount(0)
  await expect(projectParent).not.toHaveAttribute('aria-current', 'page')
  await page.reload()
  await loadSidebar(page)
  await openProject(page).click()
  await expect(expand(projectParent)).toHaveAttribute('aria-expanded', 'false')
  await expand(projectParent).click()
  await expect(expand(watcher)).toBeVisible()
  await expect(grandchild).toHaveCount(0)

  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/session-sidebar-collapsed-subchats.png') })
  await openProject(page).click()
  await expect(chatRow('manual-fork')).toBeVisible()
  await openProject(page).click()
  await expand(watcher).click()
  await expect(grandchild).toBeVisible()
})


test('the mobile sidebar shows a blue open folder for an expanded project', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/src/e2e-fixtures/index.html?touch=1&status=1&preview=1')
  await page.evaluate(() => document.documentElement.classList.add('dark'))
  await loadSidebar(page)

  const jait = projectRow(page, 'project-1')
  const toggle = openProject(page, 'Jait')
  await expect(jait.locator('.lucide-folder')).toBeVisible()
  await toggle.click()
  await expect(toggle).toHaveAttribute('aria-expanded', 'true')
  await expect(jait.locator('.lucide-folder-open')).toHaveCSS('color', 'rgb(94, 153, 247)')
  await expect(projectRow(page, 'project-2').locator('.lucide-folder')).toBeVisible()
  await page.getByRole('complementary', { name: 'Projects and chats' }).screenshot({
    path: path.resolve(__dirname, '../../.jait/shots/mobile-expanded-project-folder.png'),
  })
  await toggle.click()
  await expect(jait.locator('.lucide-folder')).toBeVisible()
})

test('the mobile sidebar applies live events and catches up after being hidden', async ({ page }) => {
  const sockets: WebSocketRoute[] = []
  await page.routeWebSocket(url => url.searchParams.get('token')?.startsWith('fixture.') === true, socket => { sockets.push(socket) })
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/src/e2e-fixtures/index.html?touch=1&live=1')
  await loadSidebar(page)
  await expect.poll(() => sockets.length).toBe(1)
  await openProject(page).click()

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
  await openProject(page).click()
  await expect.poll(async () => (await projectIds(page))[0]).toBe('project-2')
  await openProject(page).click()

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
  await page.getByRole('complementary', { name: 'Projects and chats' }).screenshot({
    path: path.resolve(__dirname, '../../.jait/shots/sidebar-live-sync.png'),
  })
})

test('shows the latest chats and agent conversations above Projects', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 900 })
  await page.goto('/src/e2e-fixtures/index.html?recent=1')
  await loadSidebar(page)

  const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
  const recent = sidebar.getByRole('region', { name: 'Recent chats' })
  const projects = sidebar.getByRole('region', { name: 'Projects', exact: true })
  const releaseAssistant = recent.getByRole('button', { name: 'Release assistant', exact: true })
  // Header button plus every pooled chat (8), under the 10-row Recent cap.
  await expect(recent.getByRole('button')).toHaveCount(9)
  await expect(recent.getByText('Outside visible projects 2')).toBeVisible()
  await expect(releaseAssistant.getByRole('img', { name: /Codex · GPT 6.2 Sol/i })).toBeVisible()
  await expect(projectRow(page, 'project-12')).toHaveCount(0)
  expect((await recent.boundingBox())!.y).toBeLessThan((await projects.boundingBox())!.y)

  await releaseAssistant.focus()
  await releaseAssistant.press('Enter')
  await expect(recent.getByRole('button').nth(1)).toContainText('Release assistant')
  await expect(recent.getByRole('button', { name: 'Release assistant' })).toHaveAttribute('aria-current', 'page')

  await sidebar.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/recent-chats-sidebar.png') })
  await recent.getByRole('button', { name: 'Recent', exact: true }).click()
  await expect(releaseAssistant).toBeHidden()
  await expect(projects).toBeVisible()

  await page.setViewportSize({ width: 320, height: 844 })
  await recent.getByRole('button', { name: 'Recent', exact: true }).click()
  await expect(releaseAssistant).toBeVisible()
  expect(await sidebar.evaluate(element => element.scrollWidth)).toBeLessThanOrEqual(320)
})
