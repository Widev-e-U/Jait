import path from 'node:path'
import { expect, test, type Locator } from '@playwright/test'

for (const browser of [false, true]) {
  test(`desktop message rail shares the transcript height${browser ? ' with the browser panel floating above it' : ''}`, async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 1000 })
    await page.route('**/api/preview/session/viewport-fixture', route => route.fulfill({ json: { session: null } }))
    const fixture = path.resolve(__dirname, 'fixtures/conversation-stream-completion.html')
    await page.goto(`/@fs${fixture}?minimap${browser ? '&browser' : ''}`)
    const scroll = page.locator('[data-conversation-scroll]')
    const messageRail = page.getByRole('navigation', { name: 'Chat message navigation' })
    await expect(scroll).toBeVisible()
    await expect(messageRail).toBeVisible()
    const assertLayout = async () => {
      await expect.poll(() => scroll.evaluate(el => el.clientHeight)).toBeGreaterThan(350)
      const viewport = (await scroll.boundingBox())!
      const rail = (await messageRail.boundingBox())!
      expect(Math.abs(rail.y - viewport.y)).toBeLessThan(1)
      expect(Math.abs(rail.height - viewport.height)).toBeLessThan(1)
      expect(Math.abs(rail.x + rail.width - viewport.x - viewport.width)).toBeLessThan(1)
      if (browser) {
        const panel = (await page.getByRole('region', { name: 'Chat browser' }).boundingBox())!
        // The panel floats above the transcript, so it may not claim a row in
        // the column: both start at the top and the panel overlaps the chat
        // instead of pushing it down.
        expect(viewport.y).toBeLessThanOrEqual(panel.y + 1)
        expect(panel.y + panel.height).toBeGreaterThan(viewport.y + 80)
      }
    }
    await assertLayout()
    for (const action of ['Start reply', 'Grow reply', 'Finish reply']) {
      await page.getByRole('button', { name: action, exact: true }).click()
      await assertLayout()
    }
    // Allow ResizeObserver and virtualizer updates to settle; the rail must
    // never steal the transcript's height again on their next layout pass.
    const heights = await scroll.evaluate(async el => {
      const values: number[] = []
      for (let frame = 0; frame < 12; frame++) {
        await new Promise<void>(resolve => requestAnimationFrame(() => resolve()))
        values.push(el.clientHeight)
      }
      return values
    })
    expect(Math.min(...heights)).toBeGreaterThan(350)
  })
}

test('message rail follows the live transcript to the bottom', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 1000 })
  const fixture = path.resolve(__dirname, 'fixtures/conversation-stream-completion.html')
  await page.goto(`/@fs${fixture}?minimap`)

  const transcript = page.locator('[data-conversation-scroll]')
  const rail = page.getByRole('navigation', { name: 'Chat message navigation' }).locator('.chat-message-rail-scroll')
  const distanceFromBottom = (locator: Locator) => locator.evaluate(el => el.scrollHeight - el.clientHeight - el.scrollTop)
  await expect.poll(() => rail.evaluate(el => el.scrollHeight - el.clientHeight)).toBeGreaterThan(100)
  await expect.poll(() => distanceFromBottom(rail)).toBeLessThan(2)

  await page.getByRole('button', { name: 'Start reply' }).click()
  await expect(rail.getByRole('button', { name: /Current prompt/ })).toBeInViewport({ ratio: 1 })
  await rail.evaluate(el => { el.scrollTop = 0 })
  await expect.poll(() => distanceFromBottom(rail)).toBeGreaterThan(100)
  const growReply = page.getByRole('button', { name: 'Grow reply' })
  await growReply.click()
  await expect.poll(() => distanceFromBottom(transcript)).toBeLessThan(2)
  await expect.poll(() => distanceFromBottom(rail)).toBeLessThan(2)

  await transcript.hover()
  await page.mouse.wheel(0, -450)
  await expect.poll(() => distanceFromBottom(transcript)).toBeGreaterThan(300)
  await rail.evaluate(el => { el.scrollTop = 0 })
  const transcriptHeight = await transcript.evaluate(el => el.scrollHeight)
  await growReply.click()
  await expect.poll(() => transcript.evaluate(el => el.scrollHeight)).toBeGreaterThan(transcriptHeight + 500)
  expect(await rail.evaluate(el => el.scrollTop)).toBe(0)

  await transcript.hover()
  await page.mouse.wheel(0, 5_000)
  await expect.poll(() => distanceFromBottom(transcript)).toBeLessThan(2)
  await expect.poll(() => distanceFromBottom(rail)).toBeLessThan(2)
})

for (const [scenario, query] of [
  ['follow-up prompt', ''],
  ['first prompt', 'firstSend'],
  ['prompt sent as the transcript remounts', 'remountOnSend'],
]) {
  test(`${scenario} aligns at the top as soon as it is sent`, async ({ page }) => {
    const fixture = path.resolve(__dirname, 'fixtures/conversation-stream-completion.html')
    await page.goto(`/@fs${fixture}?${query}`)
    const scroll = page.locator('[data-conversation-scroll]')
    await expect(scroll).toBeVisible()
    const firstVisibleOffset = await page.evaluate(() => new Promise<number>(resolve => {
      const button = document.querySelector('button')!
      const sample = () => {
        const viewport = document.querySelector('[data-conversation-scroll]')
        const prompt = viewport?.querySelector('[data-conv-key$="local-prompt"]')
        if (viewport && prompt && getComputedStyle(viewport).visibility === 'visible') {
          resolve(prompt.getBoundingClientRect().top - viewport.getBoundingClientRect().top)
        } else {
          requestAnimationFrame(sample)
        }
      }
      button.click()
      requestAnimationFrame(sample)
    }))
    expect(Math.abs(firstVisibleOffset)).toBeLessThan(2)
  })
}
