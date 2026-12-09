import { mkdir } from 'node:fs/promises'
import { resolve } from 'node:path'
import { expect, test } from '@playwright/test'
import { registerAgentTestUser } from './helpers/agent-user'

const api = process.env.API_URL || 'http://127.0.0.1:8100'

test('enrolls a passkey, signs back into the same Jait account, and removes the passkey', async ({ page, request, browserName, baseURL }) => {
  test.setTimeout(90_000)
  test.skip(browserName !== 'chromium', 'Uses Chromium’s virtual WebAuthn authenticator')
  const capabilities = await request.get(`${api}/api/auth/methods`)
  test.skip(!capabilities.ok() || !(await capabilities.json()).passkeys, 'Requires JAIT_AUTH_ORIGIN matching the E2E frontend origin')
  const shots = process.env.JAIT_SIGN_IN_SCREENSHOTS ? resolve(__dirname, '../../.jait/shots') : undefined
  if (shots) await mkdir(shots, { recursive: true })

  const username = `passkey-workstation-${Date.now()}`
  const password = 'passkey-workstation-test-password'
  const token = await registerAgentTestUser(request, api, username, password)
  const account = await request.get(`${api}/api/auth/me`, { headers: { Authorization: `Bearer ${token}` } })
  const { id } = await account.json()

  const authenticator = await page.context().newCDPSession(page)
  await authenticator.send('WebAuthn.enable')
  await authenticator.send('WebAuthn.addVirtualAuthenticator', { options: {
    protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true,
    isUserVerified: true, automaticPresenceSimulation: true,
  } })

  await page.goto('/')
  const passkeyLogin = page.getByRole('button', { name: 'Sign in with a passkey' })
  await expect(passkeyLogin).toBeVisible({ timeout: 45_000 })
  if ((await capabilities.json()).oidc) await expect(page.getByRole('button', { name: /^Continue with / })).toBeVisible()
  if (shots) await page.screenshot({ path: resolve(shots, 'sign-in-methods-login.png') })
  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 800 })
    const bounds = await passkeyLogin.boundingBox()
    expect(bounds?.x).toBeGreaterThanOrEqual(0)
    expect((bounds?.x ?? 0) + (bounds?.width ?? 0)).toBeLessThanOrEqual(width)
  }
  await page.setViewportSize({ width: 1100, height: 800 })

  await page.context().addCookies([{ name: 'jait_token', value: token, url: baseURL!, httpOnly: true, sameSite: 'Lax' }])
  await page.goto('/settings?tab=general')
  const methods = page.getByRole('heading', { name: 'Sign-in methods' }).locator('..')
  await expect(methods.getByRole('button', { name: 'Add passkey' })).toBeDisabled({ timeout: 40_000 })
  await methods.getByLabel('Confirm your password to make changes').fill(password)
  await methods.getByLabel('Passkey name').fill('Workstation')
  await methods.getByRole('button', { name: 'Add passkey' }).click()
  const remove = methods.getByRole('button', { name: 'Remove Workstation' })
  await expect(remove).toBeVisible()
  if (shots) await methods.screenshot({ path: resolve(shots, 'sign-in-methods-settings.png') })

  await page.context().clearCookies({ name: 'jait_token' })
  await page.goto('/')
  await passkeyLogin.click()
  await expect(passkeyLogin).toBeHidden()
  const verified = await page.request.get('/api/auth/me')
  expect(verified.ok()).toBeTruthy()
  expect(await verified.json()).toEqual({ id, username })

  await page.goto('/settings?tab=general')
  await methods.getByLabel('Confirm your password to make changes').fill(password)
  await remove.click()
  await expect(remove).toBeHidden()
  const list = await page.request.get('/api/auth/account-methods')
  expect(await list.json()).toMatchObject({ passkeys: [] })
})

test('shows an icon-only provider button beside passkey sign-in', async ({ page }) => {
  const shots = process.env.JAIT_SIGN_IN_SCREENSHOTS ? resolve(__dirname, '../../.jait/shots') : undefined
  if (shots) await mkdir(shots, { recursive: true })
  await page.route('**/health', route => route.fulfill({ json: { status: 'ok', hasUsers: true } }))
  const providers = [
    { label: 'Google', icon: 'google', width: 1280, colorScheme: 'light' },
    { label: 'Microsoft Entra ID', icon: 'microsoft', width: 390, colorScheme: 'light' },
    { label: 'GitHub', icon: 'github', width: 390, colorScheme: 'dark' },
    { label: 'Custom identity provider with a long display name', icon: null, width: 320, colorScheme: 'dark' },
  ] as const
  let provider: typeof providers[number] = providers[0]
  await page.route('**/api/auth/methods', route => route.fulfill({ json: {
    passkeys: true, oidc: { label: provider.label, icon: provider.icon },
  } }))

  for (const sample of providers) {
    provider = sample
    await page.emulateMedia({ colorScheme: sample.colorScheme })
    await page.setViewportSize({ width: sample.width, height: 800 })
    await page.goto('/')
    const button = page.getByRole('button', { name: `Continue with ${sample.label}` })
    const passkey = page.getByRole('button', { name: 'Sign in with a passkey' })
    await expect(button).toBeVisible()
    await expect(button).toHaveText('')
    await expect(passkey).toBeVisible()
    if (sample.icon) {
      const image = button.locator('img[alt=""]')
      await expect(image).toHaveAttribute('src', `/service-icons/${sample.icon}.svg`)
      await expect.poll(() => image.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)
      if (shots) await page.screenshot({ path: resolve(shots, `login-compact-provider-${sample.icon}.png`) })
    } else {
      await expect(button.locator('svg[aria-hidden="true"]')).toBeVisible()
      await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
    }
    await expect(button).toBeInViewport()
    const providerBounds = (await button.boundingBox())!
    const passkeyBounds = (await passkey.boundingBox())!
    expect(providerBounds.x).toBeGreaterThan(passkeyBounds.x + passkeyBounds.width)
    expect(providerBounds.y).toBeCloseTo(passkeyBounds.y)
    expect(providerBounds.height).toBeCloseTo(passkeyBounds.height)
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(sample.width)
  }

  await page.route('**/api/auth/oidc/start', route => route.fulfill({ json: { url: '/oidc-test-redirect' } }))
  await page.route('**/oidc-test-redirect', route => route.fulfill({ body: 'Test identity provider' }))
  const button = page.getByRole('button', { name: `Continue with ${provider.label}` })
  await button.focus()
  await page.keyboard.press('Enter')
  await expect(page).toHaveURL(/\/oidc-test-redirect$/)
})
