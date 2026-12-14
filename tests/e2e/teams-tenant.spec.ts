import { expect, test } from '@playwright/test'

test('shows organizations under their account and starts the selected tenant login', async ({ page }) => {
  const accountId = '8:orgid:11111111-1111-1111-1111-111111111111'
  const tenantId = '22222222-2222-4222-8222-222222222222'
  await page.route('**/api/messenger/bridge-status', route => route.fulfill({ json: {
    bridges: [{ platform: 'teams', label: 'Microsoft Teams', state: 'connected', checkedAt: new Date().toISOString(),
      accounts: [{ id: accountId, name: 'Account', signInEmail: 'sam@example.com', state: 'expired', tenants: [
        { id: tenantId, name: 'Example organization', connected: false, state: 'expired' },
      ] }],
    }],
  } }))
  const requests: (string | null)[] = []
  await page.route('**/api/messenger/bridge-reauth/teams', route => {
    if (route.request().method() === 'POST') requests.push(route.request().postData())
    return route.fulfill({ json: { phase: 'starting', message: 'Starting', liveViewUrl: null } })
  })
  await page.goto('/src/e2e-fixtures/teams-tenant.html')
  const list = page.getByRole('list', { name: 'Organizations for Account' })
  await expect(list).toContainText('Example organization')
  await expect(list).toContainText('Auth timed out')
  await list.getByRole('button', { name: 'Sign in again' }).click()
  await expect(page.getByRole('dialog')).toContainText('Sign in to Example organization')
  await expect.poll(() => requests[0] && JSON.parse(requests[0])).toEqual({ accountId, tenantId, signInEmail: 'sam@example.com' })
  await page.keyboard.press('Escape')
  await page.getByRole('list', { name: 'Teams accounts' }).getByRole('button', { name: 'Sign in again' }).first().click()
  await expect.poll(() => requests[1] && JSON.parse(requests[1])).toEqual({ signInEmail: 'sam@example.com' })
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Add Teams account' }).click()
  await expect.poll(() => requests[2]).toBeNull()
})

test('offers Microsoft passkey sign-in and remembers only an account reference', async ({ page }) => {
  const startedAt = '2026-12-01T12:00:00.000Z'
  const id = '11111111-1111-4111-8111-111111111111'
  await page.route('**/api/messenger/bridge-status', route => route.fulfill({ json: {
    bridges: [{ platform: 'teams', label: 'Microsoft Teams', state: 'expired', checkedAt: startedAt }],
  } }))
  await page.route('**/api/messenger/bridge-reauth/teams', route => route.fulfill({ json: {
    phase: 'waiting_login', startedAt, liveViewUrl: '/sample-signin', message: '',
  } }))
  await page.route('**/sample-signin', route => route.fulfill({ contentType: 'text/html', body: `
    <body style="background:#eff3f8;display:grid;place-items:center;font:16px system-ui;color:#35415a">
      <section style="padding:40px;background:white;width:55%">Sample Microsoft sign-in<h2>Sign in</h2>
      <p style="border-bottom:1px solid #999;padding-bottom:8px">Email address</p><p style="color:#155abe">Sign-in options</p></section>` }))
  await page.route('**/api/secrets**', route => {
    if (route.request().method() === 'POST') {
      expect(route.request().postDataJSON()).toEqual({ type: 'microsoft-passkey-reference', key: expect.any(String), label: 'Work', value: 'sam@example.com' })
      return route.fulfill({ json: { secret: { id, label: 'Work' } } })
    }
    return route.fulfill({ json: { secrets: [] } })
  })
  await page.route('**/api/messenger/bridge-reauth/teams/passkey', route => {
    expect(route.request().postDataJSON()).toEqual({ startedAt, referenceId: id })
    return route.fulfill({ json: { status: 'options' } })
  })
  await page.goto('/src/e2e-fixtures/teams-tenant.html')
  await page.getByRole('button', { name: 'Add Teams account' }).click()
  await expect(page.getByRole('button', { name: 'Use a passkey' })).toBeVisible()
  await page.getByText('Remember account').click()
  await page.getByLabel('Account label').fill('Work')
  await page.getByLabel('Microsoft email').fill('sam@example.com')
  await page.getByText('Save account').click()
  await page.getByRole('button', { name: 'Work', exact: true }).click()
  await expect(page.getByRole('dialog')).toContainText('Choose Face, fingerprint, PIN or security key')
  if (process.env.TEAMS_PASSKEY_SCREENSHOT) await page.screenshot({ path: process.env.TEAMS_PASSKEY_SCREENSHOT })
  await page.getByLabel('Forget Work').click()
  await expect(page.getByRole('dialog')).toContainText('Account forgotten')
})
