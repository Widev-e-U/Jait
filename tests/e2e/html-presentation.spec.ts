import { expect, test, type Page } from '@playwright/test'

async function openPresentation(page: Page, html: string) {
  await page.goto('/')
  await page.evaluate(async (content) => {
    const modulePath = '/src/lib/html-presentation.ts'
    const { openHtmlPresentation } = await import(/* @vite-ignore */ modulePath)
    const button = document.createElement('button')
    button.textContent = 'Open test presentation'
    button.style.cssText = 'position:fixed;top:0;left:0;z-index:2147483647'
    button.onclick = () => openHtmlPresentation('/project/slides.html', async () => content)
    document.body.append(button)
  }, html)
  const popupPromise = page.waitForEvent('popup')
  await page.getByRole('button', { name: 'Open test presentation' }).click()
  return popupPromise
}

test('opens an HTML presentation with inline styles, embedded images, and fragment links', async ({ page }) => {
  const popup = await openPresentation(page, `<!doctype html><html lang="en" class="deck"><head>
    <style>.deck h1 { color: #155e75 }</style></head><body>
    <a href="#agenda">Agenda</a><h1 id="agenda">Welcome</h1>
    <img alt="Accent" src="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='12' height='12'%3E%3Cpath fill='teal' d='M0 0h12v12H0z'/%3E%3C/svg%3E">
  </body></html>`)
  const frame = popup.frameLocator('iframe')
  await expect(frame.getByRole('heading', { name: 'Welcome' })).toHaveCSS('color', 'rgb(21, 94, 117)')
  await expect.poll(() => frame.getByRole('img', { name: 'Accent' }).evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(12)
  await frame.getByRole('link', { name: 'Agenda' }).click()
  await expect(frame.locator(':target')).toHaveText('Welcome')
  await expect(popup.getByRole('button', { name: 'Enable presentation scripts' })).toHaveCount(0)
})

test('blocks remote resources, redirects, and scripts in the default view', async ({ context, page }) => {
  const remoteRequests: string[] = []
  await context.route('https://presentation-assets.test/**', async (route) => {
    remoteRequests.push(route.request().url())
    await route.fulfill({ contentType: 'text/plain', body: 'Test fixture' })
  })
  const popup = await openPresentation(page, `<!doctype html><head>
    <meta http-equiv="REFRESH" content="0; url=https://presentation-assets.test/redirect">
    <link rel="preload" as="image" href="https://presentation-assets.test/preload.png">
    <style>body { background-image: url(https://presentation-assets.test/background.png) }</style></head><body>
    <h1>Slide 1</h1>
    <img src="https://presentation-assets.test/image.png" alt="Remote sample">
    <iframe src="https://presentation-assets.test/frame"></iframe>
    <a href="https://presentation-assets.test/link">External link</a>
    <script>document.querySelector('h1').textContent = 'Unexpected';</script>
  </body>`)
  const frame = popup.frameLocator('iframe')
  await expect(frame.getByRole('heading')).toHaveText('Slide 1')
  await expect(frame.getByText('External link')).not.toHaveAttribute('href')
  await expect(frame.locator('iframe, link, meta[http-equiv="REFRESH"]')).toHaveCount(0)
  await expect(frame.locator('body')).toBeVisible()
  await expect(popup.getByText('Scripts are off. Enabling scripts can contact external sites.')).toBeVisible()
  expect(remoteRequests).toEqual([])
})

test('runs inline scripts after consent and keeps app data and resource requests isolated', async ({ context, page }) => {
  const remoteRequests: string[] = []
  await context.route('https://presentation-assets.test/**', async (route) => {
    remoteRequests.push(route.request().url())
    await route.fulfill({ contentType: 'text/plain', body: 'Test fixture' })
  })
  const popup = await openPresentation(page, `
    <h1>Slide 1</h1>
    <button onclick="document.querySelector('h1').textContent='Slide 2'">Next</button>
    <script>
      fetch('https://presentation-assets.test/data').catch(() => { document.body.dataset.request = 'blocked' });
      try { parent.localStorage.getItem('token') } catch { document.body.dataset.isolated = 'yes' }
    </script>`)
  const frame = popup.frameLocator('iframe')
  await frame.getByRole('button', { name: 'Next' }).click()
  await expect(frame.getByRole('heading')).toHaveText('Slide 1')
  await popup.getByRole('button', { name: 'Enable presentation scripts' }).click()
  await frame.getByRole('button', { name: 'Next' }).click()
  await expect(frame.getByRole('heading')).toHaveText('Slide 2')
  await expect(frame.locator('body')).toHaveAttribute('data-isolated', 'yes')
  await expect(frame.locator('body')).toHaveAttribute('data-request', 'blocked')
  expect(await popup.evaluate(() => window.opener)).toBeNull()
  expect(remoteRequests).toEqual([])
})

test('blocks in-frame network navigation even after scripts are enabled', async ({ browserName, context, page }) => {
  test.skip(browserName !== 'chromium', 'CSP console reporting is verified in Chromium')
  const remoteRequests: string[] = []
  await context.route('https://presentation-assets.test/**', async (route) => {
    remoteRequests.push(route.request().url())
    await route.fulfill({ contentType: 'text/plain', body: 'Test fixture' })
  })
  const popup = await openPresentation(page, `
    <button onclick="location.assign('https://presentation-assets.test/details')">Open details</button>`)
  await popup.getByRole('button', { name: 'Enable presentation scripts' }).click()
  const blocked = popup.waitForEvent('console', {
    predicate: message => message.text().includes('presentation-assets.test') && message.text().includes("frame-src 'none'"),
    timeout: 5000,
  })
  await popup.frameLocator('iframe').getByRole('button', { name: 'Open details' }).click()
  await blocked
  expect(remoteRequests).toEqual([])
})

test('reports blocked popups without fetching the presentation', async ({ page }) => {
  await page.goto('/')
  const result = await page.evaluate(async () => {
    const modulePath = '/src/lib/html-presentation.ts'
    const { openHtmlPresentation } = await import(/* @vite-ignore */ modulePath)
    window.open = () => null
    let fetched = false
    try {
      await openHtmlPresentation('/slides.html', async () => { fetched = true; return '' })
    } catch (error) {
      return { fetched, message: String(error) }
    }
  })
  expect(result?.fetched).toBe(false)
  expect(result?.message).toContain('Allow pop-ups')
})
