import path from 'node:path'
import { expect, test } from '@playwright/test'

test.use({ screenshot: 'off' })

const fixture = `/@fs${path.resolve(__dirname, 'fixtures/conversation-edit-scroll.html')}`

test('repeated downward wheel gestures stay still at the bottom', async ({ page }) => {
  await page.goto(fixture)
  const scroll = page.locator('[data-conversation-scroll]')
  const distance = () => scroll.evaluate(el => el.scrollHeight - el.clientHeight - el.scrollTop)
  await expect.poll(distance).toBeLessThan(1)
  await expect(scroll).toHaveCSS('visibility', 'visible')
  // contain stops scroll chaining but still permits the native boundary bounce.
  await expect(scroll).toHaveCSS('overscroll-behavior-y', 'none')
  await scroll.hover()
  const initialTop = await scroll.evaluate(el => el.scrollTop)
  for (let i = 0; i < 8; i++) {
    await page.mouse.wheel(0, 120)
    expect(await scroll.evaluate(el => el.scrollTop)).toBeCloseTo(initialTop, 0)
  }
  await page.mouse.wheel(0, -240)
  await expect.poll(distance).toBeGreaterThan(100)
  const readingTop = await scroll.evaluate(el => el.scrollTop)
  const height = await scroll.evaluate(el => el.scrollHeight)
  await page.getByRole('button', { name: 'Grow latest reply' }).click()
  await expect.poll(() => scroll.evaluate(el => el.scrollHeight)).toBeGreaterThan(height + 100)
  expect(await scroll.evaluate(el => el.scrollTop)).toBeCloseTo(readingTop, 0)
  await expect.poll(distance).toBeGreaterThan(200)
})

test('returning from bottom overscroll keeps following new output', async ({ page }) => {
  await page.goto(fixture)
  const scroll = page.locator('[data-conversation-scroll]')
  const distance = () => scroll.evaluate(el => el.scrollHeight - el.clientHeight - el.scrollTop)
  await expect(scroll).toHaveCSS('visibility', 'visible')
  await expect.poll(distance).toBeLessThan(1)
  await scroll.evaluate(el => {
    // Safari can report scrollTop beyond the maximum during elastic scrolling.
    // Reproduce the rebound without relying on platform-specific browser UI.
    el.dispatchEvent(new WheelEvent('wheel', { deltaY: 120, bubbles: true }))
    const max = el.scrollHeight - el.clientHeight
    Object.defineProperty(el, 'scrollTop', { configurable: true, get: () => max + 8 })
    el.dispatchEvent(new Event('scroll'))
    delete (el as Partial<HTMLElement>).scrollTop
    el.dispatchEvent(new Event('scroll'))
  })
  const height = await scroll.evaluate(el => el.scrollHeight)
  await page.getByRole('button', { name: 'Grow latest reply' }).click()
  await expect.poll(() => scroll.evaluate(el => el.scrollHeight)).toBeGreaterThan(height + 100)
  await expect.poll(distance).toBeLessThan(1)
})

test('an idle chat stays at the latest message when the composer takes more space', async ({ page }) => {
  await page.goto(`${fixture}?idle`)
  const scroll = page.locator('[data-conversation-scroll]')
  await expect(scroll).toHaveCSS('visibility', 'visible')
  const results = await scroll.evaluate(async el => {
    const container = el.closest<HTMLElement>('[data-test-transcript-host]')!
    const latest = [...el.querySelectorAll<HTMLElement>('[data-index]')].at(-1)!
    const distance = () => el.scrollHeight - el.clientHeight - el.scrollTop
    const bottomInset = () => el.getBoundingClientRect().bottom - latest.getBoundingClientRect().bottom
    // Wait for initial reveal settle frames to finish so the chat is genuinely idle.
    for (let frame = 0; frame < 10; frame++) {
      await new Promise<void>(resolve => requestAnimationFrame(() => resolve()))
    }
    const before = { height: el.clientHeight, inset: bottomInset() }
    container.style.height = `${container.clientHeight - 32}px`
    const frames = []
    // Sample what is rendered instead of waiting for the 500 ms fallback to fix it.
    for (let frame = 0; frame < 8; frame++) {
      await new Promise<void>(resolve => requestAnimationFrame(() => resolve()))
      frames.push({ distance: distance(), inset: bottomInset() })
    }
    return { before, afterHeight: el.clientHeight, frames }
  })
  expect(results.before.height - results.afterHeight).toBe(32)
  for (const frame of results.frames.slice(1)) {
    expect(frame.distance).toBeLessThan(1)
    expect(frame.inset).toBeCloseTo(results.before.inset, 0)
  }
})

for (const viewport of [{ name: 'mobile', width: 390, height: 844 }, { name: 'desktop', width: 1280, height: 800 }]) {
  test(`a late-growing latest reply keeps one bottom gap on ${viewport.name}`, async ({ page }) => {
    await page.setViewportSize({ width: viewport.width, height: viewport.height })
    if (process.env.JAIT_CPU_THROTTLE) {
      const cdp = await page.context().newCDPSession(page)
      await cdp.send('Emulation.setCPUThrottlingRate', { rate: Number(process.env.JAIT_CPU_THROTTLE) })
    }
    await page.goto(`${fixture}?idle`)
    const scroll = page.locator('[data-conversation-scroll]')
    await expect(scroll).toHaveCSS('visibility', 'visible')
    const result = await scroll.evaluate(async el => {
      const nextFrame = () => new Promise<void>(resolve => requestAnimationFrame(() => resolve()))
      const latestContent = () => [...el.querySelectorAll<HTMLElement>('[data-index]')].at(-1)!.firstElementChild as HTMLElement
      // Gap between the reply's own content and the bottom of the transcript viewport.
      const gap = () => el.getBoundingClientRect().bottom - latestContent().getBoundingClientRect().bottom
      for (let frame = 0; frame < 10; frame++) await nextFrame()
      const before = gap()
      const frames: number[] = []
      // A tool card or reasoning block finishing after the reply is shown: the
      // DOM grows before the virtualizer folds the new height into its total.
      for (const growth of [230, 540, -360]) {
        const content = latestContent()
        content.style.height = `${content.offsetHeight + growth}px`
        for (let frame = 0; frame < 12; frame++) {
          await nextFrame()
          frames.push(gap())
        }
      }
      // Streaming growth: the row keeps growing while the previous growth's
      // bottom settle is still chasing the end.
      for (let step = 0; step < 16; step++) {
        const content = latestContent()
        content.style.height = `${content.offsetHeight + 37}px`
        await nextFrame()
        frames.push(gap())
        await new Promise<void>(resolve => setTimeout(resolve, 0))
        frames.push(gap())
      }
      for (let frame = 0; frame < 12; frame++) {
        await nextFrame()
        frames.push(gap())
      }
      return { before, frames }
    })
    const expectedGap = viewport.name === 'desktop' ? 12 : 4
    expect(result.before).toBeCloseTo(expectedGap, 0)
    for (const [index, gap] of result.frames.entries()) {
      expect(gap, `bottom gap at sample ${index + 1}`).toBeCloseTo(result.before, 0)
    }
  })
}

test('idle chat stays pinned when row heights change without changing total height', async ({ page }) => {
  await page.goto(`${fixture}?idle`)
  const scroll = page.locator('[data-conversation-scroll]')
  await expect(scroll).toHaveCSS('visibility', 'visible')
  const result = await scroll.evaluate(async el => {
    const rows = [...el.querySelectorAll<HTMLElement>('[data-index]')]
    const first = rows[0]!.firstElementChild as HTMLElement
    const latest = rows.at(-1)!
    const latestContent = latest.firstElementChild as HTMLElement
    const nextFrame = () => new Promise<void>(resolve => requestAnimationFrame(() => resolve()))
    const latestBottom = () => latest.getBoundingClientRect().bottom
    const distance = () => el.scrollHeight - el.clientHeight - el.scrollTop
    for (let frame = 0; frame < 4; frame++) await nextFrame()
    const before = { height: el.scrollHeight, bottom: latestBottom(), distance: distance() }
    first.style.height = `${first.offsetHeight - 40}px`
    latestContent.style.height = `${latestContent.offsetHeight + 40}px`
    const frames = []
    for (let frame = 0; frame < 8; frame++) {
      await nextFrame()
      frames.push({ height: el.scrollHeight, bottom: latestBottom(), distance: distance() })
    }
    return { before, frames }
  })
  expect(result.before.distance).toBeLessThan(1)
  for (const frame of result.frames.slice(2)) {
    expect(frame.height).toBe(result.before.height)
    expect(frame.distance).toBeLessThan(1)
    expect(frame.bottom).toBeCloseTo(result.before.bottom, 0)
  }
})
