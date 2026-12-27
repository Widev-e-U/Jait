import { expect, test } from '@playwright/test'
import { readFile } from 'node:fs/promises'

const FIXTURE = '/src/e2e-fixtures/index.html'
const GIF = Buffer.from('R0lGODlhAQABAIAAAAAAAP///yH5BAAKAAAAIf8LTkVUU0NBUEUyLjADAQAAACwAAAAAAQABAAACAkQBACH5BAAKAAAALAAAAAABAAEAAAICVAEAOw==', 'base64')
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=', 'base64')

test('desktop screenshot loads with authentication and expands', async ({ page }) => {
  const authorization: (string | undefined)[] = []
  await page.route('**/api/browser/screenshot?**', async (route) => {
    const token = route.request().headers().authorization
    expect(new URL(route.request().url()).searchParams.get('sessionId')).toBe('screenshot-chat')
    authorization.push(token)
    await route.fulfill(token === 'Bearer screenshot-test-token'
      ? { status: 200, contentType: 'image/png', body: PNG }
      : { status: 401, contentType: 'application/json', body: '{"detail":"login_required"}' })
  })
  await page.goto(FIXTURE, { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/browser-screenshot.tsx'))
  const image = page.getByRole('img', { name: 'Browser screenshot' })
  await expect(image).toBeVisible()
  await expect.poll(() => image.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)
  expect(authorization).toEqual(['Bearer screenshot-test-token'])
  await expect(page.getByText('Screenshot unavailable.', { exact: false })).toHaveCount(0)
  await page.getByRole('button', { name: 'Expand browser screenshot' }).click()
  await expect(page.getByRole('dialog')).toBeVisible()
  await expect.poll(() => page.getByRole('dialog').getByRole('img').evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)
  expect(authorization).toHaveLength(1)
})

test('browser recording GIF plays and can stop in the tool card', async ({ page }) => {
  const sample = process.env.JAIT_BROWSER_GIF_SAMPLE
  const gif = sample ? await readFile(sample) : GIF
  await page.route('**/api/browser/screenshot?**', async route => {
    const request = route.request()
    const params = new URL(request.url()).searchParams
    expect(params.get('sessionId')).toBe('screenshot-chat')
    expect(params.get('path')).toBe('/project/.jait/artifacts/browser-test.gif')
    expect(request.headers().authorization).toBe('Bearer screenshot-test-token')
    await route.fulfill({ contentType: 'image/gif', body: gif })
  })
  await page.goto(`${FIXTURE}?gif`, { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/browser-screenshot.tsx'))
  const image = page.getByRole('img', { name: 'Browser GIF' })
  await expect(image).toHaveCount(0)
  await page.getByRole('button', { name: 'Play GIF' }).click()
  await expect.poll(() => image.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)
  const screenshot = process.env.JAIT_BROWSER_GIF_SCREENSHOT
  if (screenshot) {
    await page.waitForTimeout(650) // Capture the demo after its menu enters.
    await page.screenshot({ path: screenshot })
  }
  await page.getByRole('button', { name: 'Stop GIF' }).click()
  await expect(image).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Play GIF' })).toBeVisible()
})

test('web screenshots use the existing login cookie', async ({ page, context, baseURL }) => {
  await context.addCookies([{ name: 'jait_token', value: 'cookie-test-token', url: baseURL! }])
  await page.route('**/api/browser/screenshot?**', async (route) => {
    expect(route.request().headers().authorization).toBeUndefined()
    const headers = await route.request().allHeaders()
    await route.fulfill(headers.cookie?.includes('jait_token=cookie-test-token')
      ? { status: 200, contentType: 'image/png', body: PNG }
      : { status: 401, body: 'login_required' })
  })
  await page.goto(`${FIXTURE}?web`, { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/browser-screenshot.tsx'))
  await expect.poll(() => page.getByRole('img', { name: 'Browser screenshot' }).evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)
})

test('missing screenshots still show unavailable', async ({ page }) => {
  await page.route('**/api/browser/screenshot?**', (route) => route.fulfill({ status: 404, body: 'not found' }))
  await page.goto(FIXTURE, { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/browser-screenshot.tsx'))
  await expect(page.getByText('Screenshot unavailable.', { exact: false })).toBeVisible()
})

test('blob URLs are released and remote screenshots wait for consent', async ({ page }) => {
  await page.addInitScript(() => {
    const revoke = URL.revokeObjectURL.bind(URL)
    ;(window as any).revokedImages = []
    URL.revokeObjectURL = (url) => { (window as any).revokedImages.push(url); revoke(url) }
  })
  await page.route('**/api/browser/screenshot?**', (route) => route.fulfill({ status: 200, contentType: 'image/png', body: PNG }))
  const externalRequests: string[] = []
  await page.route('https://external.test/image.png', async (route) => {
    const request = route.request()
    externalRequests.push(request.url())
    const headers = await request.allHeaders()
    expect(headers.authorization).toBeUndefined()
    expect(headers.referer).toBeUndefined()
    await route.fulfill({ status: 200, contentType: 'image/png', body: PNG })
  })
  await page.goto(FIXTURE, { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/browser-screenshot.tsx'))
  const image = page.getByRole('img', { name: 'Browser screenshot' })
  await expect(image).toHaveAttribute('src', /^blob:/)
  const first = await image.getAttribute('src')
  await page.getByRole('button', { name: 'Change screenshot' }).click()
  await expect.poll(() => image.getAttribute('src')).not.toBe(first)
  await expect(image).toHaveAttribute('src', /^blob:/)
  const second = await image.getAttribute('src')
  await expect.poll(() => page.evaluate(() => (window as any).revokedImages)).toContain(first)
  await page.getByRole('button', { name: 'External screenshot' }).click()
  const consent = page.getByRole('button', { name: 'Load image from external.test' })
  await expect(consent).toBeVisible()
  await expect(image).toHaveCount(0)
  expect(externalRequests).toEqual([])
  await consent.click()
  await expect(image).toHaveAttribute('src', 'https://external.test/image.png')
  await expect.poll(() => image.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)
  expect(externalRequests).toEqual(['https://external.test/image.png'])
  await expect.poll(() => page.evaluate(() => (window as any).revokedImages)).toContain(second)
  await page.getByRole('button', { name: 'Change screenshot' }).click()
  await expect(image).toHaveAttribute('src', /^blob:/)
  const third = await image.getAttribute('src')
  await page.getByRole('button', { name: 'External screenshot' }).click()
  await expect(consent).toBeVisible()
  await expect(image).toHaveCount(0)
  expect(externalRequests).toHaveLength(1)
  await expect.poll(() => page.evaluate(() => (window as any).revokedImages)).toContain(third)
  await page.getByRole('button', { name: 'Change screenshot' }).click()
  await expect(image).toHaveAttribute('src', /^blob:/)
  const last = await image.getAttribute('src')
  await page.getByRole('button', { name: 'Unmount screenshot' }).click()
  await expect.poll(() => page.evaluate(() => (window as any).revokedImages)).toContain(last)
})

test('screenshots and project GIFs embedded in markdown use authenticated images and links', async ({ page }) => {
  let servedGif = false
  await page.route('**/api/browser/screenshot?**', async (route) => {
    const request = route.request()
    expect(request.headers().authorization).toBe('Bearer screenshot-test-token')
    const params = new URL(request.url()).searchParams
    expect(params.get('sessionId')).toBe('screenshot-chat')
    if (params.get('path') === '.jait/artifacts/interaction.gif') {
      servedGif = true
      await route.fulfill({ contentType: 'image/gif', body: GIF })
      return
    }
    await route.fulfill({ status: 200, contentType: 'image/png', body: PNG })
  })
  await page.goto(`${FIXTURE}?markdown`, { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/browser-screenshot.tsx'))
  for (const name of ['Markdown screenshot', 'Legacy screenshot', 'Interaction']) {
    const image = page.getByRole('img', { name })
    await expect.poll(() => image.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)
    await expect(image.locator('..')).toHaveAttribute('href', /^blob:/)
  }
  expect(servedGif).toBe(true)
})

test('markdown contacts only the image host the user chooses', async ({ page }) => {
  const requested: string[] = []
  await page.route(/https?:\/\/(external|reference)\.test\//, async (route) => {
    const request = route.request()
    requested.push(request.url())
    const headers = await request.allHeaders()
    expect(headers.authorization).toBeUndefined()
    expect(headers.referer).toBeUndefined()
    await route.fulfill({ contentType: 'image/png', body: PNG })
  })
  await page.goto(`${FIXTURE}?remoteMarkdown`, { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/browser-screenshot.tsx'))

  const button = page.getByRole('button', { name: 'Load image from external.test' })
  const otherButton = page.getByRole('button', { name: 'Load image from reference.test' })
  await expect(button).toBeVisible()
  await expect(otherButton).toBeVisible()
  await expect(page.getByRole('img')).toHaveCount(0)
  expect(requested).toEqual([])

  await button.click()
  const image = page.getByRole('img', { name: 'Architecture diagram' })
  await expect.poll(() => image.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)
  await expect(otherButton).toBeVisible()
  expect(requested).toEqual(['https://external.test/sample.png'])

  await page.getByRole('button', { name: 'Update image URL' }).focus()
  await page.keyboard.press('Enter')
  await expect(button).toBeVisible()
  await expect(image).toHaveCount(0)
  await button.click()
  await expect.poll(() => image.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)
  expect(requested).toEqual(['https://external.test/sample.png', 'https://external.test/updated.png'])
})
