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
  await page.getByRole('button', { name: 'Expand browser GIF' }).click()
  await expect(page.getByRole('dialog', { name: 'Browser GIF' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toHaveCount(0)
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

test('Markdown previews reuse authenticated screenshots and GIFs in the viewer', async ({ page, context }) => {
  const paths: string[] = []
  const downloads: string[] = []
  await page.route('**/api/project/download?**', route => {
    downloads.push(route.request().url())
    return route.fulfill({ contentType: 'image/png', body: PNG })
  })
  await page.route('**/api/browser/screenshot?**', route => {
    const request = route.request()
    expect(request.headers().authorization).toBe('Bearer screenshot-test-token')
    const params = new URL(request.url()).searchParams
    expect(params.get('sessionId')).toBe('screenshot-chat')
    const path = params.get('path')!
    paths.push(path)
    return route.fulfill(path.endsWith('.gif')
      ? { contentType: 'image/gif', body: GIF }
      : { contentType: 'image/png', body: PNG })
  })
  await page.goto(`${FIXTURE}?markdown`, { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/browser-screenshot.tsx'))
  for (const name of ['Markdown screenshot', 'Legacy screenshot', 'Interaction', 'Linked preview']) {
    const trigger = page.getByRole('button', { name: `Expand image ${name}` })
    await expect(trigger).toBeEnabled()
    const image = trigger.getByRole('img', { name })
    const src = await image.getAttribute('src')
    expect(src).toMatch(/^blob:/)
    if (name === 'Legacy screenshot') await trigger.press('Enter')
    else await image.click()
    const dialog = page.getByRole('dialog', { name })
    await expect(dialog.getByRole('img', { name })).toHaveAttribute('src', src!)
    await expect(dialog.getByLabel('Image zoom')).toHaveText('100%')
    await dialog.getByRole('button', { name: 'Zoom in' }).click()
    await expect(dialog.getByLabel('Image zoom')).toHaveText('150%')
    await page.keyboard.press('Escape')
    await expect(dialog).toHaveCount(0)
    await expect(trigger).toBeFocused()
  }
  expect(context.pages()).toHaveLength(1)
  expect(downloads).toEqual([])
  await expect(page.getByRole('link', { name: 'Download linked.png' })).toBeVisible()
  expect(paths.sort()).toEqual([
    '/project/.jait/shots/browser-test.png', '/project/.jait/shots/markdown.png',
    '.jait/artifacts/interaction.gif', '.jait/shots/legacy.png', '.jait/shots/linked.png',
  ].sort())
})

test('failed Markdown images leave no active viewer controls', async ({ page }) => {
  await page.route('**/api/browser/screenshot?**', route =>
    route.request().url().includes('markdown.png')
      ? route.fulfill({ contentType: 'image/png', body: 'broken image data' })
      : route.fulfill({ status: 404, body: 'missing' }))
  await page.goto(`${FIXTURE}?markdown`, { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/browser-screenshot.tsx'))
  await expect(page.getByText('image unavailable', { exact: true })).toHaveCount(4)
  await expect(page.getByRole('button', { name: /^Expand image/ })).toHaveCount(0)
  await expect(page.getByRole('dialog')).toHaveCount(0)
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
  await image.click()
  const dialog = page.getByRole('dialog', { name: 'Architecture diagram' })
  const expanded = dialog.getByRole('img')
  await expect(expanded).toHaveAttribute('src', 'https://external.test/sample.png')
  await dialog.getByRole('button', { name: 'Zoom in' }).click()
  await expect(expanded).toHaveCSS('transform', 'matrix(1.5, 0, 0, 1.5, 0, 0)')
  // Simulate the last chunk arriving while the reader has the dialog open.
  await page.getByText('Finish reply', { exact: true }).dispatchEvent('click')
  await expect(page.getByText('Reply complete.', { exact: true })).toBeAttached()
  await expect(dialog.getByLabel('Image zoom')).toHaveText('150%')
  await dialog.getByRole('button', { name: 'Close', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  await expect(image).toHaveCSS('transform', 'none')
  await image.click()
  await expect(dialog.getByLabel('Image zoom')).toHaveText('100%')
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
  await expect(otherButton).toBeVisible()
  await expect(page.getByRole('link', { name: 'Open link' })).toHaveAttribute('href', 'https://reference.test/docs')
  await expect(page.locator('a button')).toHaveCount(0)
  expect(requested).toEqual(['https://external.test/sample.png'])

  await page.getByRole('button', { name: 'Update image URL' }).focus()
  await page.keyboard.press('Enter')
  await expect(button).toBeVisible()
  await expect(image).toHaveCount(0)
  await button.click()
  await expect.poll(() => image.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)
  expect(requested).toEqual(['https://external.test/sample.png', 'https://external.test/updated.png'])
})
