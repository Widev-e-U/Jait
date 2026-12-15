import { registerTestUser } from './helpers/agent-user'
import { mkdir } from 'node:fs/promises'
import { test, expect } from '@playwright/test'

const API_URL = process.env.API_URL || 'http://localhost:8000'
const FRONTEND_URL = process.env.FRONTEND_URL || 'http://localhost:3000'
const CONFIGURED_PROJECT_ROOT = process.env.PROJECT_ROOT

async function registerUser(request: Parameters<typeof test>[0]['request']) {
  const username = `e2e-ui-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`
  const password = 'supersecret123'

  const response = await registerTestUser(request, API_URL, {
    data: { username, password },
  })
  expect(response.ok()).toBeTruthy()
  const payload = await response.json() as { access_token: string }
  return { token: payload.access_token, username, password }
}

async function createSession(
  request: Parameters<typeof test>[0]['request'],
  token: string,
  name: string,
  projectRoot: string,
) {
  const headers = { Authorization: `Bearer ${token}` }
  const projectResponse = await request.post(`${API_URL}/api/projects`, {
    headers,
    data: { rootPath: projectRoot, nodeId: 'gateway', title: name },
  })
  expect(projectResponse.ok()).toBeTruthy()
  const project = await projectResponse.json() as { id: string }

  const sessionName = `${name} session`
  const sessionResponse = await request.post(`${API_URL}/api/projects/${project.id}/sessions`, {
    headers,
    data: { name: sessionName },
  })
  expect(sessionResponse.ok()).toBeTruthy()
  const session = await sessionResponse.json() as { id: string }

  const selectResponse = await request.post(`${API_URL}/api/projects/select`, {
    headers,
    data: { projectId: project.id, sessionId: session.id },
  })
  expect(selectResponse.ok()).toBeTruthy()
  return { projectId: project.id, sessionId: session.id, sessionName }
}

test.describe('WS UI reactions for project tools', () => {
  test('editor and architecture commands still work after removing the preview panel', async ({ page, request }, testInfo) => {
    test.setTimeout(90000)
    test.skip(testInfo.project.name.startsWith('mobile'), 'desktop toolbar assertions only')

    const projectRoot = CONFIGURED_PROJECT_ROOT || testInfo.outputPath('project')
    await mkdir(projectRoot, { recursive: true })
    const { token } = await registerUser(request)
    const { projectId, sessionId } = await createSession(request, token, 'ws-ui-e2e', projectRoot)

    const legacyPreview = { open: true, target: FRONTEND_URL, projectRoot }
    const saveLegacyState = await request.patch(`${API_URL}/api/projects/${projectId}/state`, {
      headers: { Authorization: `Bearer ${token}` },
      data: {
        'project.ui': { panel: null, tabs: null, terminal: null, layout: null, preview: legacyPreview },
      },
    })
    expect(saveLegacyState.ok()).toBeTruthy()

    await page.context().addCookies([{ name: 'jait_token', value: token, url: API_URL, httpOnly: true, sameSite: 'Lax' }])
    await page.addInitScript(([gatewayUrl, authToken]) => {
      window.localStorage.setItem('jait-gateway-url', gatewayUrl)
      window.localStorage.setItem('jait-auth-token', authToken)
      const testWindow = window as typeof window & { __e2eUiWsSessionId?: string; __e2eUiWsSocket?: WebSocket }
      const BrowserWebSocket = window.WebSocket
      window.WebSocket = class extends BrowserWebSocket {
        constructor(url: string | URL, protocols?: string | string[]) {
          if (protocols === undefined) super(url)
          else super(url, protocols)
          this.addEventListener('message', (event) => {
            try {
              const message = JSON.parse(String(event.data)) as {
                type?: string
                sessionId?: string
                payload?: { subscribed?: boolean }
              }
              if (message.type === 'session.created' && message.payload?.subscribed && message.sessionId) {
                testWindow.__e2eUiWsSessionId = message.sessionId
                testWindow.__e2eUiWsSocket = this
              }
            } catch {}
          })
        }

      }
    }, [API_URL, token])

    await page.goto(`/?projectId=${encodeURIComponent(projectId)}&sessionId=${encodeURIComponent(sessionId)}`)
    // The URL and persisted selection identify the chat. Wait for its actual
    // WebSocket subscription before executing tools, independent of sidebar state.
    await page.waitForFunction((expectedSessionId) => (
      (window as typeof window & { __e2eUiWsSessionId?: string }).__e2eUiWsSessionId === expectedSessionId
    ), sessionId)

    const approveAll = await request.post(`${API_URL}/api/consent/pending/${sessionId}/approve-all`, {
      data: {},
    })
    expect(approveAll.ok()).toBeTruthy()

    const openProject = await request.post(`${API_URL}/api/tools/execute`, {
      data: {
        tool: 'project.editor.open',
        input: {},
        sessionId,
        projectRoot,
      },
    })
    expect(openProject.ok()).toBeTruthy()
    const projectBody = await openProject.json() as { ok: boolean }
    expect(projectBody.ok).toBe(true)

    await expect(page.getByRole('button', { name: 'Hide editor', exact: true })).toBeVisible({ timeout: 20_000 })

    await page.evaluate(({ sessionId, target, projectRoot }) => {
      const testWindow = window as typeof window & { __e2eUiWsSocket?: WebSocket }
      if (!testWindow.__e2eUiWsSocket) throw new Error('Chat WebSocket is unavailable')
      const command = (name: string, data: Record<string, unknown>) => {
        testWindow.__e2eUiWsSocket?.dispatchEvent(new MessageEvent('message', {
          data: JSON.stringify({ type: 'ui.command', sessionId, payload: { command: name, data } }),
        }))
      }
      command('dev-preview.open', { target, projectRoot })
      command('floorplan.update', { projectRoot, phase: 'ready' })
    }, { sessionId, target: FRONTEND_URL, projectRoot })

    const architecture = page.getByRole('region', { name: 'Architecture', exact: true })
    await expect(architecture.getByRole('tab', { name: 'Floor plan' })).toBeVisible({ timeout: 20_000 })

    await expect(page.getByRole('button', { name: /^(Preview|Open preview|Close preview)$/i })).toHaveCount(0)
    await expect(page.locator(`iframe[title="${FRONTEND_URL}"]`)).toHaveCount(0)
  })
})
