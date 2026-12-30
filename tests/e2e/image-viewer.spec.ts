import { expect, test } from '@playwright/test'

async function openViewer(page: import('@playwright/test').Page) {
  await page.goto('/src/e2e-fixtures/index.html', { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/image-viewer.tsx'))
  await page.getByRole('button', { name: 'Expand image capture.svg' }).click()
  await expect(page.getByRole('dialog')).toBeVisible()
  await expect.poll(() => page.getByRole('dialog').getByRole('img').evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(1600)
  await page.getByRole('dialog').evaluate(async (el) => { await Promise.all(el.getAnimations().map(a => a.finished)) })
}

test('wheel zooms at the cursor, middle mouse pans, limits and reset work', async ({ page }, info) => {
  test.skip(info.project.name === 'mobile-chrome', 'Mouse gestures are covered on desktop')
  await openViewer(page)
  const area = page.getByRole('region', { name: 'Image viewport' })
  const img = page.getByRole('dialog').getByRole('img')
  const original = (await img.boundingBox())!
  const bounds = (await area.boundingBox())!
  const x = bounds.x + bounds.width / 2 + 60
  const y = bounds.y + bounds.height / 2 + 40
  await page.mouse.move(x, y)
  await page.mouse.wheel(0, -230)
  await expect.poll(async () => (await img.boundingBox())!.width).toBeGreaterThan(original.width * 1.9)
  const zoomed = (await img.boundingBox())!
  // The point under the cursor stays in the same place after zooming.
  expect((x - zoomed.x) / zoomed.width).toBeCloseTo((x - original.x) / original.width, 2)
  const before = await img.getAttribute('style')
  await page.mouse.down({ button: 'middle' })
  await page.mouse.move(x + 50, y + 30, { steps: 5 })
  await page.mouse.up({ button: 'middle' })
  await expect(img).not.toHaveAttribute('style', before!)
  await expect(page.getByRole('dialog')).toBeVisible()
  await page.getByRole('button', { name: 'Reset zoom' }).click()
  await expect(page.getByLabel('Image zoom')).toHaveText('100%')
  await expect.poll(async () => (await img.boundingBox())!.width).toBeCloseTo(original.width, 0)
  for (let i = 0; i < 10; i++) await area.dispatchEvent('wheel', { deltaY: -300 })
  await expect(page.getByLabel('Image zoom')).toHaveText('1600%')
  await page.getByRole('button', { name: 'Reset zoom' }).click()
  await page.getByRole('button', { name: 'Close', exact: true }).click()
  await page.getByRole('button', { name: 'Expand image capture.svg' }).click()
  await expect(page.getByLabel('Image zoom')).toHaveText('100%')
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toHaveCount(0)
})

test('mobile pinch zooms and a single finger pans without scrolling the page', async ({ page, context }, info) => {
  test.skip(info.project.name !== 'mobile-chrome', 'Uses a real mobile touch context')
  await openViewer(page)
  const dialog = page.getByRole('dialog', { name: 'capture.svg' })
  const area = dialog.getByRole('region', { name: 'Image viewport' })
  const img = dialog.getByRole('img')
  const zoomLevel = dialog.getByLabel('Image zoom')
  const close = dialog.getByRole('button', { name: 'Close', exact: true })
  const rowCenter = (await close.boundingBox())!
  for (const control of [dialog.getByRole('button', { name: 'Zoom out' }), zoomLevel, dialog.getByRole('button', { name: 'Zoom in' }), dialog.getByRole('button', { name: 'Reset zoom' })]) {
    const box = (await control.boundingBox())!
    expect(Math.abs(box.y + box.height / 2 - (rowCenter.y + rowCenter.height / 2))).toBeLessThan(1)
  }
  expect(await dialog.evaluate(element => parseFloat(getComputedStyle(element).borderTopLeftRadius))).toBeGreaterThan(0)
  const bounds = (await area.boundingBox())!
  const x = bounds.x + bounds.width / 2
  const y = bounds.y + bounds.height / 2
  const original = (await img.boundingBox())!
  const cdp = await context.newCDPSession(page)
  const touch = (id: number, x: number, y: number) => ({ id, x, y })
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [touch(1, x - 40, y), touch(2, x + 40, y)] })
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [touch(1, x - 90, y), touch(2, x + 90, y)] })
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
  await expect.poll(async () => (await img.boundingBox())!.width).toBeGreaterThan(original.width * 2)
  const before = await img.getAttribute('style')
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [touch(1, x, y)] })
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [touch(1, x + 35, y + 40)] })
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
  await expect(img).not.toHaveAttribute('style', before!)
  expect(await page.evaluate(() => window.scrollY)).toBe(0)
  await page.getByRole('button', { name: 'Reset zoom' }).tap()
  await expect(page.getByLabel('Image zoom')).toHaveText('100%')
  await page.getByRole('button', { name: 'Close', exact: true }).tap()
  await expect(page.getByRole('dialog')).toHaveCount(0)
})

test('a saved Markdown image zooms inside the conversation and keeps its place', async ({ page }, info) => {
  const touch = info.project.name === 'mobile-chrome'
  await page.setViewportSize(touch ? { width: 320, height: 640 } : { width: 1280, height: 800 })
  let requests = 0
  await page.route('**/api/browser/screenshot?**', route => {
    const params = new URL(route.request().url()).searchParams
    expect(params.get('sessionId')).toBe('image-chat')
    expect(params.get('path')).toBe('.jait/shots/mobile-preview.png')
    requests++
    return route.fulfill({ contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="390" height="844"><rect width="100%" height="100%" fill="teal"/></svg>' })
  })
  await page.goto('/src/e2e-fixtures/index.html?imagePreview&reloaded')
  await page.evaluate(() => import('/src/e2e-fixtures/chat-column-alignment.tsx'))
  const trigger = page.getByRole('button', { name: 'Expand image Mobile draft' })
  await expect(trigger).toBeEnabled()
  await trigger.scrollIntoViewIfNeeded()
  const transcript = page.locator('[data-conversation-scroll]')
  const before = await transcript.evaluate(node => node.scrollTop)
  if (touch) await trigger.tap()
  else await trigger.click()
  const dialog = page.getByRole('dialog', { name: 'Mobile draft' })
  const image = dialog.getByRole('img')
  await expect(image).toHaveJSProperty('naturalHeight', 844)
  const viewport = dialog.getByRole('region', { name: 'Image viewport' })
  await dialog.evaluate(async el => { await Promise.all(el.getAnimations().map(a => a.finished)) })
  if (touch) await dialog.getByRole('button', { name: 'Zoom in' }).tap()
  else {
    await viewport.hover()
    await page.mouse.wheel(0, -180)
  }
  await expect(dialog.getByLabel('Image zoom')).not.toHaveText('100%')
  const style = await image.getAttribute('style')
  await viewport.press('ArrowDown')
  await expect(image).not.toHaveAttribute('style', style!)
  await viewport.press('0')
  await expect(dialog.getByLabel('Image zoom')).toHaveText('100%')
  if (touch) {
    await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
    expect(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true)
    await expect(dialog.getByRole('button', { name: 'Close', exact: true })).toBeInViewport()
    await page.evaluate(() => { document.documentElement.style.fontSize = '' })
  }
  await dialog.getByRole('button', { name: 'Close', exact: true }).click()
  await expect(trigger).toBeFocused()
  expect(await transcript.evaluate(node => node.scrollTop)).toBeCloseTo(before, 0)
  expect(requests).toBe(1)
})
