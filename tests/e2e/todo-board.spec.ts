import { test, expect } from '@playwright/test'
import { registerTestUser } from './helpers/agent-user'

const API_URL = process.env.API_URL || 'http://127.0.0.1:8100'

test('board moves persist through the repository Todo API', async ({ page, request }) => {
  test.setTimeout(90_000)
  const registration = await registerTestUser(request, API_URL, {
    data: { username: `todo-board-${Date.now()}`, password: 'todo-board-test-password' },
  })
  expect(registration.ok()).toBeTruthy()
  const { access_token: token } = await registration.json()
  const headers = { Authorization: `Bearer ${token}` }
  const repository = await request.post(`${API_URL}/api/repos`, {
    headers,
    data: { name: 'Board test', localPath: process.cwd(), defaultBranch: 'main' },
  })
  expect(repository.ok()).toBeTruthy()
  const { repo } = await repository.json()
  const todosUrl = `${API_URL}/api/repos/${repo.id}/todos`
  for (const data of [
    { message: 'Draft the release notes', priority: 'high', tags: ['docs'] },
    { message: 'Review the migration checklist', status: 'in_progress' },
    { message: 'Verify the repository setup', status: 'done' },
  ]) {
    expect((await request.post(todosUrl, { headers, data })).ok()).toBeTruthy()
  }

  await page.context().addCookies([{ name: 'jait_token', value: token, url: API_URL, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ token, api }) => {
    localStorage.setItem('jait-auth-token', token)
    sessionStorage.setItem('jait-auth-token', token)
    localStorage.setItem('token', token)
    localStorage.setItem('jait-gateway-url', api)
  }, { token, api: API_URL })
  await page.goto('/todo', { waitUntil: 'domcontentloaded' })
  const skip = page.getByRole('button', { name: 'Skip for now', exact: true })
  const board = page.getByRole('button', { name: 'Board view' })
  await expect(skip.or(board).first()).toBeVisible({ timeout: 45_000 })
  if (await skip.isVisible()) await skip.click()
  await board.click()

  const open = page.getByRole('region', { name: 'Open', exact: true })
  const inProgress = page.getByRole('region', { name: 'In progress', exact: true })
  const done = page.getByRole('region', { name: 'Done', exact: true })
  const title = 'Draft the release notes'
  await expect(open.getByText('High priority')).toBeVisible()
  const move = page.getByRole('combobox', { name: `Move ${title}` })
  await move.click()
  await page.getByRole('option', { name: 'In progress', exact: true }).click()
  await expect(inProgress.getByText(title)).toBeVisible()
  await expect(move).toBeEnabled()
  await inProgress.getByRole('article').filter({ hasText: title }).locator('[draggable="true"]').dragTo(done.getByRole('heading'))
  await expect(done.getByText(title)).toBeVisible()
  await expect(move).toBeEnabled()

  await page.reload()
  await board.click()
  await expect(done.getByText(title)).toBeVisible()
  const response = await request.get(todosUrl, { headers })
  expect(response.ok()).toBeTruthy()
  const { todos } = await response.json()
  const completed = todos.find((todo: { message: string }) => todo.message === title)
  expect(completed.status).toBe('done')
  expect(JSON.parse(completed.completionHistory)).toEqual([
    { completedAt: completed.completedAt, previousStatus: 'in_progress' },
  ])

  // Reopen via the same keyboard- and touch-accessible control used on mobile.
  await move.click()
  await page.getByRole('option', { name: 'Open', exact: true }).click()
  await expect(open.getByText(title)).toBeVisible()
  await expect(move).toBeEnabled()
})
