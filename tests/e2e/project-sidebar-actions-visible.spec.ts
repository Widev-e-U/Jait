import { registerTestUser } from './helpers/agent-user'
import path from 'node:path'

import { expect, test, type Page } from '@playwright/test'



const API_URL = process.env.API_URL || 'http://localhost:8000'
const PROJECT_ROOT = process.env.PROJECT_ROOT || path.resolve(process.cwd(), '../..')

async function registerUser(request: Parameters<typeof test>[0]['request']) {
  const username = `e2e-sidebar-actions-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`
  const password = 'supersecret123'

  const response = await registerTestUser(request, API_URL, {
    data: { username, password },
  })
  expect(response.ok()).toBeTruthy()
  const payload = await response.json() as { access_token: string }
  return { token: payload.access_token, username, password }
}

async function createProjectAndSession(
  request: Parameters<typeof test>[0]['request'],
  token: string,
  title: string,
) {
  const headers = { Authorization: `Bearer ${token}` }

  const projectResponse = await request.post(`${API_URL}/api/projects`, {
    headers,
    data: { rootPath: PROJECT_ROOT, nodeId: 'gateway', title },
  })
  expect(projectResponse.ok()).toBeTruthy()
  const project = await projectResponse.json() as { id: string }

  const sessionResponse = await request.post(`${API_URL}/api/projects/${project.id}/sessions`, {
    headers,
    data: { name: 'sidebar actions visibility regression' },
  })
  expect(sessionResponse.ok()).toBeTruthy()
  const session = await sessionResponse.json() as { id: string }

  const selectResponse = await request.post(`${API_URL}/api/projects/select`, {
    headers: { ...headers, 'Content-Type': 'application/json' },
    data: { projectId: project.id, sessionId: session.id },
  })
  expect(selectResponse.ok()).toBeTruthy()

  return { projectId: project.id, sessionId: session.id }
}

async function loginInBrowser(
  page: Parameters<typeof test>[0]['page'],
  username: string,
  password: string,
) {
  const result = await page.evaluate(async ([gatewayUrl, nextUsername, nextPassword]) => {
    const response = await fetch(`${gatewayUrl}/api/auth/login`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      credentials: 'include',
      body: JSON.stringify({ username: nextUsername, password: nextPassword }),
    })
    const payload = await response.json().catch(() => ({}))
    if (!response.ok) {
      return { ok: false, status: response.status, payload }
    }
    const token = (payload as { access_token?: string }).access_token
    if (!token) return { ok: false, status: response.status, payload }
    window.localStorage.setItem('jait-auth-token', token)
    window.sessionStorage.setItem('jait-auth-token', token)
    window.localStorage.setItem('token', token)
    return { ok: true }
  }, [API_URL, username, password] as const)
  expect(result.ok).toBe(true)
  await page.reload({ waitUntil: 'domcontentloaded' })
}

function assertWithinBounds(
  childBox: { x: number; y: number; width: number; height: number },
  parentBox: { x: number; y: number; width: number; height: number },
) {
  expect(childBox.x).toBeGreaterThanOrEqual(parentBox.x - 1)
  expect(childBox.y).toBeGreaterThanOrEqual(parentBox.y - 1)
  expect(childBox.x + childBox.width).toBeLessThanOrEqual(parentBox.x + parentBox.width + 1)
  expect(childBox.y + childBox.height).toBeLessThanOrEqual(parentBox.y + parentBox.height + 1)
}

test.describe('project sidebar actions', () => {
  for (const entryPoint of ['sidebar plus', 'Open here', 'Open in new tab']) {
    test(`keeps a project draft opened with ${entryPoint} out of the sidebar until its first message`, async ({ page, request }, testInfo) => {
      test.skip(testInfo.project.name.startsWith('mobile'), 'desktop project sidebar')
      test.setTimeout(90_000)

      const projectTitle = 'Project chat creation'
      const { token, username, password } = await registerUser(request)
      const { projectId, sessionId } = await createProjectAndSession(request, token, projectTitle)
      await page.addInitScript((gatewayUrl) => {
        localStorage.setItem('jait-gateway-url', gatewayUrl)
        localStorage.setItem('jait.viewMode', 'developer')
        localStorage.setItem('showSessionsSidebar', 'true')
        localStorage.setItem('developerSidebarView', 'projects')
      }, API_URL)
      await page.goto('/', { waitUntil: 'domcontentloaded' })
      await loginInBrowser(page, username, password)

      let draftPage = page
      const sessionRow = (id: string) => draftPage.locator(`[data-dnd-key="session:${id}"]`)
      const activeRowClass = /cursor-default/
      await expect(page.getByRole('button', { name: 'Account menu' })).toBeVisible({ timeout: 30_000 })
      const openProject = (target: Page) => target.getByRole('button', { name: `Chats in ${projectTitle}`, exact: true }).click()
      await openProject(page)
      await expect(sessionRow(sessionId)).toHaveClass(activeRowClass)

      const getProjectSessionIds = async () => {
        const response = await request.get(`${API_URL}/api/projects/${projectId}`, {
          headers: { Authorization: `Bearer ${token}` },
        })
        expect(response.ok()).toBeTruthy()
        const project = await response.json() as { sessions: { id: string }[] }
        return project.sessions.map(session => session.id)
      }
      if (entryPoint === 'sidebar plus') {
        await page.getByRole('button', { name: `New chat in ${projectTitle}`, exact: true }).click()
      } else {
        await page.getByRole('button', { name: 'New chat', exact: true }).click()
        const action = page.getByRole('menuitem', { name: entryPoint, exact: true })
        if (entryPoint === 'Open in new tab') {
          const popup = page.waitForEvent('popup')
          await action.click()
          draftPage = await popup
          await expect(page.locator(`[data-dnd-key="session:${sessionId}"]`)).toHaveClass(activeRowClass)
          await openProject(draftPage)
        } else {
          await action.click()
        }
      }
      await expect(sessionRow(sessionId)).toBeVisible({ timeout: 30_000 })
      await expect(sessionRow(sessionId)).not.toHaveClass(activeRowClass)
      await expect(draftPage.getByRole('button', { name: `Choose project, current project: ${projectTitle}` })).toBeVisible()
      const composer = draftPage.getByRole('textbox', { name: 'Message', exact: true })
      const message = 'Hello from the project draft'
      await composer.fill(message)
      await expect(composer).toHaveText(message)
      expect(await getProjectSessionIds()).toEqual([sessionId])
      if (entryPoint === 'Open here') {
        await draftPage.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/new-chat-button-draft.png') })
      }

      const created = draftPage.waitForResponse(response =>
        new URL(response.url()).pathname === `/api/projects/${projectId}/sessions`
        && response.request().method() === 'POST',
      )
      await draftPage.getByRole('button', { name: 'Send message', exact: true }).click()
      const response = await created
      expect(response.status()).toBe(201)
      const { id } = await response.json() as { id: string }
      await expect(sessionRow(id)).toHaveClass(activeRowClass)
      const userMessage = draftPage.locator('[data-message-from="user"]').getByText(message, { exact: true })
      await expect(userMessage).toBeVisible()
      expect((await getProjectSessionIds()).sort()).toEqual([sessionId, id].sort())
    })
  }

  test('keeps project action buttons fully visible in the sidebar', async ({ page, request }, testInfo) => {
    test.setTimeout(90_000)
    test.skip(testInfo.project.name.startsWith('mobile'), 'desktop sidebar regression only')

    const projectTitle = 'Project action visibility regression guard'
    const { token, username, password } = await registerUser(request)
    await createProjectAndSession(request, token, projectTitle)

    await page.setViewportSize({ width: 1280, height: 900 })
    await page.context().addCookies([{ name: 'jait_token', value: token, url: API_URL, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(([gatewayUrl]) => {
      window.localStorage.setItem('jait-gateway-url', gatewayUrl)
    }, [API_URL] as const)

    await page.goto('/', { waitUntil: 'domcontentloaded' })
    await loginInBrowser(page, username, password)
    const toggleProjects = page.getByRole('button', { name: 'Projects & Chats', exact: true })
    await expect(toggleProjects).toBeVisible({ timeout: 15_000 })
    if (await toggleProjects.getAttribute('aria-pressed') !== 'true') await toggleProjects.click()

    const sidebar = page.locator('aside').filter({
      has: page.getByText(projectTitle, { exact: true }),
    })
    await expect(sidebar).toBeVisible()

    await sidebar.getByText(projectTitle, { exact: true }).first().click({ button: 'right' })
    const changeDirectoryAction = page.getByRole('menuitem', { name: 'Change directory' })
    const archiveProjectAction = page.getByRole('menuitem', { name: 'Archive project' })
    const viewport = page.viewportSize()
    expect(viewport).not.toBeNull()

    for (const action of [changeDirectoryAction, archiveProjectAction]) {
      await expect(action).toBeVisible()
      const actionBox = await action.boundingBox()
      expect(actionBox).not.toBeNull()
      assertWithinBounds(actionBox!, { x: 0, y: 0, width: viewport!.width, height: viewport!.height })
    }
  })
})


test('switches between Files and Source Control using sidebar icons', async ({ page, request }) => {
  test.setTimeout(60_000)
  const { token, username, password } = await registerUser(request)
  await createProjectAndSession(request, token, 'Editor icon navigation')
  await page.addInitScript(([gatewayUrl]) => {
    window.localStorage.setItem('jait-gateway-url', gatewayUrl)
    window.localStorage.setItem('jait.viewMode', 'developer')
  }, [API_URL] as const)
  await page.goto('/', { waitUntil: 'domcontentloaded' })
  await loginInBrowser(page, username, password)
  const files = page.getByRole('button', { name: 'Files', exact: true })
  const source = page.getByRole('button', { name: 'Source Control', exact: true })
  await expect(files).toBeVisible({ timeout: 15_000 })
  await expect(source).toBeVisible()
  await expect(source).toContainText('Source Control')
  await source.click()
  await expect(source).toHaveAttribute('aria-pressed', 'true')
  await expect(page.getByText(/^Source Control \(\d+\)$/)).toBeVisible()
  await files.click()
  await expect(files).toHaveAttribute('aria-pressed', 'true')
  await expect(source).toHaveAttribute('aria-pressed', 'false')
  await expect(page.getByText(/^Source Control \(\d+\)$/)).not.toBeVisible()
})

test('switching to Files replaces the projects and chats sidebar', async ({ page, request }) => {
  test.setTimeout(60_000)
  const { token, username, password } = await registerUser(request)
  await createProjectAndSession(request, token, 'Independent editor navigation')
  await page.addInitScript(([gatewayUrl]) => {
    window.localStorage.setItem('jait-gateway-url', gatewayUrl)
    window.localStorage.setItem('jait.viewMode', 'developer')
    window.localStorage.setItem('showSessionsSidebar', 'true')
    window.localStorage.setItem('developerSidebarView', 'projects')
  }, [API_URL] as const)
  await page.goto('/', { waitUntil: 'domcontentloaded' })
  await loginInBrowser(page, username, password)

  const projects = page.getByRole('button', { name: 'Projects & Chats', exact: true })
  const editor = page.getByRole('button', { name: 'Files', exact: true })
  await expect(projects).toHaveAttribute('aria-pressed', 'true')
  await expect(editor).toHaveAttribute('aria-pressed', 'false')

  await editor.click()
  await expect(editor).toHaveAttribute('aria-pressed', 'true')
  await expect(projects).toHaveAttribute('aria-pressed', 'false')
})
