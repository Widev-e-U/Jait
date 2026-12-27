import { mkdir } from 'node:fs/promises'
import path from 'node:path'
import { expect, test } from '@playwright/test'

const requestId = 'c3bdd5eb-0d7a-4a14-99de-04d55fec700a'
const approvalUrl = '/node-pairing?requestId=' + requestId
const requestUrl = '**/api/nodes/pairing/' + requestId
const request = {
  requestId,
  id: 'fixture-node',
  name: 'Studio laptop',
  platform: 'Linux',
  status: 'pending',
  capabilities: ['terminal', 'filesystem'],
  projectPath: '/home/example/workspace/jait-node-example',
}

test('approval shows device access and sends the selected grants with the terminal code', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  const decisions: unknown[] = []
  await page.route(requestUrl, async route => {
    if (route.request().method() === 'GET') {
      await route.fulfill({ json: request })
      return
    }
    const decision = route.request().postDataJSON()
    decisions.push(decision)
    if (decision.confirmationCode !== '01234567') {
      await route.fulfill({ status: 403, json: { error: 'PAIRING_CODE_MISMATCH' } })
      return
    }
    await route.fulfill({ json: { status: 'approved' } })
  })

  await page.goto(approvalUrl)
  await expect(page.getByRole('heading', { name: 'Approve a terminal node' })).toBeVisible()
  await expect(page.getByText('Studio laptop')).toBeVisible()
  await expect(page.getByText(request.projectPath)).toBeVisible()
  await expect(page.getByText(/Start terminal chats using your account/)).toBeVisible()
  await expect(page.getByRole('switch')).toHaveCount(2)
  await expect(page.getByRole('switch', { name: 'Terminal' })).not.toBeChecked()
  const filesystem = page.getByRole('switch', { name: 'Filesystem' })
  await expect(filesystem).not.toBeChecked()
  await filesystem.focus()
  await page.keyboard.press('Space')
  await expect(filesystem).toBeChecked()
  await expect(page.getByRole('button', { name: 'Approve node' })).toBeDisabled()

  await page.setViewportSize({ width: 320, height: 844 })
  await expect.poll(() => page.getByRole('main').evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true)
  await page.setViewportSize({ width: 900, height: 960 })
  if (process.env.JAIT_CAPTURE_NODE_PAIRING === '1') {
    const shots = path.resolve(__dirname, '../../.jait/shots')
    await mkdir(shots, { recursive: true })
    await page.screenshot({ path: path.join(shots, 'node-pairing-fixture.png'), animations: 'disabled' })
  }

  const code = page.getByLabel('Terminal confirmation code')
  await code.fill('11111111')
  await page.getByRole('button', { name: 'Approve node' }).click()
  await expect(page.getByRole('alert')).toContainText('The terminal confirmation code did not match')
  await expect(filesystem).toBeChecked()

  await code.fill('01234567')
  await page.getByRole('button', { name: 'Approve node' }).click()
  await expect(page.getByRole('heading', { name: 'Node approved' })).toBeVisible()
  await expect(page.getByRole('status')).toContainText('Return to the terminal on Studio laptop')
  expect(decisions).toEqual([
    { approve: true, permissions: ['filesystem'], confirmationCode: '11111111' },
    { approve: true, permissions: ['filesystem'], confirmationCode: '01234567' },
  ])
})

test('a signed-out owner returns from OIDC to the same approval request', async ({ page }) => {
  let signedIn = false
  await page.route(requestUrl, route => signedIn
    ? route.fulfill({ json: request })
    : route.fulfill({ status: 401, json: { detail: 'login_required' } }))
  await page.route('**/api/auth/methods', route => route.fulfill({ json: { oidc: { label: 'Example SSO' } } }))
  await page.route('**/api/auth/oidc/start', route => route.fulfill({
    json: { url: new URL('/api/auth/oidc/callback?fixture=1', route.request().url()).href },
  }))
  await page.route('**/api/auth/oidc/callback?fixture=1', route => {
    signedIn = true
    return route.fulfill({ status: 303, headers: { Location: '/' } })
  })

  await page.goto(approvalUrl)
  await expect(page.getByText('Studio laptop')).toHaveCount(0)
  await page.getByRole('button', { name: 'Continue with Example SSO' }).click()
  await expect(page).toHaveURL(new RegExp('/node-pairing\\?requestId=' + requestId + '$'))
  await expect(page.getByText('Studio laptop')).toBeVisible()
  await expect(page.getByRole('switch', { name: 'Filesystem' })).not.toBeChecked()
  expect(await page.evaluate(() => sessionStorage.getItem('jait:node-pairing-sign-in'))).toBeNull()
})

test('expired setup requests show how to start a fresh request', async ({ page }) => {
  await page.route(requestUrl, route => route.fulfill({ status: 404, json: { error: 'Request expired' } }))
  await page.goto(approvalUrl)
  await expect(page.getByRole('alert')).toContainText('Run Jait on the device to get a new link')
  await expect(page.getByRole('button', { name: 'Approve node' })).toHaveCount(0)
})
