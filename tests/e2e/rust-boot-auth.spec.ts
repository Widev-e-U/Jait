import { expect, test } from '@playwright/test'

// Run alone with node tests/e2e/scripts/run-rust-gateway-smoke.mjs rust-boot-auth.spec.ts
// The first registration on the runner's empty database creates its owner.
test('Rust serves the frontend and authenticates a fresh owner', async ({ page, request, baseURL }) => {
  test.setTimeout(180_000)
  test.skip(!process.env.JAIT_RUST_SMOKE_PROJECT_ROOT, 'Requires the isolated Rust smoke runner')
  expect(baseURL).toMatch(/^http:\/\/127\.0\.0\.1:\d+$/)
  expect(baseURL).toBe(process.env.API_URL)
  await page.route('**/*', route => new URL(route.request().url()).origin === baseURL ? route.continue() : route.abort())
  expect((await request.get('/api/auth/me')).status()).toBe(401)

  const username = 'rust-boot-owner'
  const password = 'isolated-owner-password'
  const registration = await request.post('/api/auth/register', { data: { username, password } })
  expect(registration.ok()).toBeTruthy()
  const rejected = await request.post('/api/auth/login', { data: { username, password: 'wrong-password' } })
  expect(rejected.status()).toBe(401)

  const response = await page.goto('/')
  expect(response?.status()).toBe(200)
  await expect(page.locator('#login-username')).toBeVisible({ timeout: 45_000 })
  await page.locator('#login-username').fill(username)
  await page.locator('#login-password').fill(password)
  const login = page.waitForResponse(response => response.url() === `${baseURL}/api/auth/login` && response.request().method() === 'POST')
  await page.getByRole('button', { name: 'Login', exact: true }).click()
  const signedIn = await login
  expect(signedIn.ok()).toBeTruthy()
  const { access_token } = await signedIn.json()
  expect(access_token).toBeTruthy()
  const identity = await page.request.get('/api/auth/me', { headers: { Authorization: `Bearer ${access_token}` } })
  expect(identity.status()).toBe(200)
  expect(await identity.json()).toMatchObject({ username })
  // The first-project dialog appears on some entry paths after login and can
  // mount after the signed-in workspace renders; dismiss it whenever it
  // shows until the workspace is usable (same pattern as
  // rust-gateway-smoke.spec.ts).
  await expect(async () => {
    await page.getByRole('button', { name: 'Skip for now', exact: true }).click({ timeout: 1000 }).catch(() => {})
    await expect(page.getByRole('button', { name: 'New chat', exact: true })).toBeVisible({ timeout: 1000 })
  }).toPass({ timeout: 60_000 })
})
