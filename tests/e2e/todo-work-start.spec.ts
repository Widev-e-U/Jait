import { expect, test } from '@playwright/test'
import type { JaitTodo } from '@jait/shared'

const todoId = 'release-notes'
const threadId = 'release-notes-execution'
const attemptId = 'release-notes-attempt'
const repoId = 'documentation'

function assignedTodo(): JaitTodo {
  const now = new Date().toISOString()
  return {
    id: todoId,
    repoId,
    userId: 'owner',
    message: 'Draft the release notes',
    status: 'open',
    priority: 'high',
    dueDate: null,
    tags: '["docs"]',
    completedAt: null,
    completionHistory: '[]',
    sourceThreadId: null,
    sourceThreadTitle: null,
    createdAt: now,
    updatedAt: now,
    work: {
      assigneeId: 'writer',
      attemptId: null,
      leaseExpiresAt: null,
      threadId: null,
      reviewState: null,
      revision: 1,
    },
  }
}

test('starts supervised work on the assigned ticket and reviews the linked execution', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
  const todo = assignedTodo()
  const running: JaitTodo = {
    ...todo,
    status: 'in_progress',
    work: {
      assigneeId: 'writer',
      attemptId,
      leaseExpiresAt: new Date(Date.now() + 60 * 60 * 1000).toISOString(),
      threadId,
      reviewState: null,
      revision: 2,
    },
  }
  await page.route('**/api/repos', (route) => route.fulfill({ json: { repos: [{ id: repoId, name: 'Documentation', localPath: '/fixture/docs', defaultBranch: 'main' }] } }))
  await page.route(`**/api/repos/${repoId}/todos`, (route) => route.fulfill({ json: { todos: [todo], workActionsAvailable: true } }))
  await page.route('**/api/persona-agents', (route) => route.fulfill({ json: { agents: [{ id: 'writer', name: 'Release Writer', avatar: 'sprout' }] } }))
  await page.route(`**/api/jait-todos/${todoId}/start`, (route) => {
    expect(route.request().method()).toBe('POST')
    expect(route.request().postDataJSON()).toEqual({ revision: 1 })
    return route.fulfill({ json: { todo: running } })
  })
  await page.route(`**/api/jait-todos/${todoId}/work`, (route) => {
    expect(route.request().postDataJSON()).toEqual({ action: 'request_review', attemptId, threadId, revision: 2 })
    return route.fulfill({ json: { todo: { ...running, work: { ...running.work, revision: 3, reviewState: 'pending', attemptId: null } } } })
  })

  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/todo-work-start.tsx'))
  await page.getByRole('button', { name: 'Board view' }).click()
  await page.getByRole('button', { name: `Agent work for ${todo.message}` }).click()
  const dialog = page.getByRole('dialog', { name: 'Agent work' })
  await expect(dialog.getByText('Assigned to Release Writer')).toBeVisible()
  await dialog.getByRole('button', { name: 'Start supervised execution' }).click()
  await expect(dialog.getByRole('link', { name: 'Open execution thread' })).toHaveAttribute('href', `/threads?threadId=${threadId}`)
  await expect(dialog.getByRole('combobox', { name: 'Execution thread' })).toHaveText('Linked execution thread')

  const screenshot = process.env.JAIT_TODO_START_SCREENSHOT
  if (screenshot) await page.screenshot({ path: screenshot, animations: 'disabled' })

  await dialog.getByRole('button', { name: 'Request review' }).click()
  await expect(dialog.getByRole('button', { name: 'Approve' })).toBeVisible()
  await dialog.getByRole('button', { name: 'Close' }).click()
  const card = page.getByRole('region', { name: 'In progress' }).getByRole('article').filter({ hasText: todo.message })
  await expect(card.getByText('In review')).toBeVisible()
  await expect(card.getByRole('link', { name: 'Release Writer' })).toHaveAttribute('href', '/agents?agentTab=profile&agentId=writer')
})

test('a previous repository response cannot replace the selected Todo board', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
  const first = { id: repoId, name: 'Documentation', localPath: '/fixture/docs', defaultBranch: 'main' }
  const second = { id: 'editor', name: 'Editor', localPath: '/fixture/editor', defaultBranch: 'main' }
  const firstTodo = assignedTodo()
  const secondTodo = { ...firstTodo, repoId: second.id, id: 'keyboard', message: 'Check keyboard shortcuts' }
  let releaseFirstBoard = () => {}
  const waitForSwitch = new Promise<void>((resolve) => { releaseFirstBoard = resolve })
  await page.route('**/api/repos', (route) => route.fulfill({ json: { repos: [first, second] } }))
  await page.route(`**/api/repos/${first.id}/todos`, async (route) => {
    await waitForSwitch
    await route.fulfill({ json: { todos: [firstTodo], workActionsAvailable: true } })
  })
  await page.route(`**/api/repos/${second.id}/todos`, (route) => route.fulfill({ json: { todos: [secondTodo], workActionsAvailable: true } }))
  await page.route('**/api/persona-agents', (route) => route.fulfill({ json: { agents: [] } }))

  await page.goto('/src/e2e-fixtures/index.html')
  const firstRequest = page.waitForRequest(`**/api/repos/${first.id}/todos`)
  await page.evaluate(() => import('/src/e2e-fixtures/todo-work-start.tsx'))
  await firstRequest
  await page.getByRole('combobox').filter({ hasText: first.name }).click()
  await page.getByRole('option', { name: second.name }).click()
  await page.getByRole('button', { name: 'Board view' }).click()
  const currentWork = page.getByRole('button', { name: `Agent work for ${secondTodo.message}` })
  await expect(currentWork).toBeVisible()
  const firstResponse = page.waitForResponse(`**/api/repos/${first.id}/todos`)
  releaseFirstBoard()
  await (await firstResponse).finished()
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))))
  await expect(currentWork).toBeVisible()
  await expect(page.getByText(firstTodo.message)).toHaveCount(0)
})

test.describe('Todo board on touch screens', () => {
  test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })

  test('shows the current status and moves a card with the shared picker', async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
    const todo = assignedTodo()
    const updates: unknown[] = []
    await page.route('**/api/repos', route => route.fulfill({ json: { repos: [{ id: repoId, name: 'Documentation', localPath: '/fixture/docs', defaultBranch: 'main' }] } }))
    await page.route(`**/api/repos/${repoId}/todos`, route => route.fulfill({ json: { todos: [todo], workActionsAvailable: true } }))
    await page.route('**/api/persona-agents', route => route.fulfill({ json: { agents: [] } }))
    await page.route(`**/api/jait-todos/${todoId}`, route => {
      expect(route.request().method()).toBe('PATCH')
      updates.push(route.request().postDataJSON())
      return route.fulfill({ json: { todo: { ...todo, status: 'in_progress' } } })
    })
    await page.goto('/src/e2e-fixtures/index.html')
    await page.evaluate(() => import('/src/e2e-fixtures/todo-work-start.tsx'))
    await page.getByRole('button', { name: 'Board view' }).tap()
    const move = page.getByRole('combobox', { name: `Move ${todo.message}` })
    await expect(move).toHaveText('Open')
    await move.tap()
    const menu = page.getByRole('listbox')
    await expect(menu.getByRole('option', { selected: true })).toHaveText('Open')
    await menu.getByRole('option', { name: 'In progress', exact: true }).tap()
    await expect(page.getByRole('region', { name: 'In progress' }).getByText(todo.message)).toBeVisible()
    await expect(move).toBeEnabled()
    await expect(move).toHaveText('In progress')
    expect(updates).toEqual([{ status: 'in_progress' }])
  })
})
