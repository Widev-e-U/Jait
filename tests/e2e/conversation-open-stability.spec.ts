import path from 'node:path'
import { expect, test, type Page } from '@playwright/test'

test.use({ screenshot: 'off' })

const fixture = `/@fs${path.resolve(__dirname, 'fixtures/conversation-open-stability.html')}`

type Sample = {
  t: number
  lastBottom: number | null
  chat: string
  animated: boolean
  visible: boolean
  st: number
  sh: number
  n: number
  sizer: number
}

async function installSampler(page: Page) {
  await page.addInitScript(() => {
    const samples: Sample[] = []
    ;(window as unknown as { __samples: Sample[] }).__samples = samples
    const start = performance.now()
    const sample = () => {
      const chat = document.querySelector<HTMLElement>('[data-open-chat]')
      const viewport = chat?.querySelector<HTMLElement>('[data-conversation-viewport]')
      if (chat && viewport) {
        const scroll = viewport.querySelector<HTMLElement>('[data-conversation-scroll]')
        const rows = scroll?.querySelectorAll<HTMLElement>('[data-row]')
        const last = rows?.item(rows.length - 1)
        samples.push({
          t: Math.round(performance.now() - start),
          chat: chat.dataset.openChat!,
          animated: viewport.getAnimations({ subtree: true }).some(animation => animation.playState === 'running'),
          lastBottom: last && scroll ? Math.round(last.getBoundingClientRect().bottom - scroll.getBoundingClientRect().top) : null,
          visible: Boolean(last && getComputedStyle(last).visibility === 'visible'),
          st: Math.round(scroll?.scrollTop ?? 0),
          sh: scroll?.scrollHeight ?? 0,
          n: rows?.length ?? 0,
          sizer: Math.round(last?.parentElement?.parentElement?.getBoundingClientRect().height ?? 0),
        })
      }
      requestAnimationFrame(sample)
    }
    requestAnimationFrame(sample)
  })
}

async function assertStableOpen(page: Page, query: string, expectBackfill: boolean) {
  await installSampler(page)
  await page.goto(`${fixture}${query}`)
  await page.locator('[data-row]').first().waitFor()
  await page.waitForTimeout(1500)

  const totalMessages = Number(await page.locator('[data-total-messages]').getAttribute('data-total-messages'))
  if (expectBackfill) {
    expect(totalMessages).toBeGreaterThan(5)
  } else {
    expect(totalMessages).toBeGreaterThanOrEqual(5)
  }

  const samples = await page.evaluate(() => (window as unknown as { __samples: Sample[] }).__samples)
  assertStableFrames(samples)
}

function assertStableFrames(samples: Sample[]) {
  const firstVisible = samples.findIndex(sample => sample.visible)
  expect(firstVisible).toBeGreaterThan(0)
  const shown = samples.slice(firstVisible)
  expect(shown.length).toBeGreaterThan(10)
  expect(samples.some(sample => sample.animated), 'The viewport animates while opening').toBe(false)

  const finalBottom = shown.at(-1)!.lastBottom!
  const unstable = shown.filter(sample => !sample.visible || sample.lastBottom === null || Math.abs(sample.lastBottom - finalBottom) > 1)
  expect(unstable, JSON.stringify(shown.slice(0, 15))).toEqual([])
}

/**
 * Opening a chat must show the transcript where it belongs — flush with the
 * newest message — and keep it there. Every frame after the transcript becomes
 * visible, the newest message's edge has to stay put while rows finish
 * measuring, grow asynchronously, or lazy-load an older batch above them.
 */
test('opening a chat with tall async-growing messages stays still after reveal', async ({ page }) => {
  test.setTimeout(90_000)
  await assertStableOpen(page, '?mode=tall', false)
})

test('opening a chat with a short initial window backfills before reveal without jumping', async ({ page }) => {
  test.setTimeout(90_000)
  await assertStableOpen(page, '?mode=short', true)
})

test('opening a chat near the top threshold backfills older messages without moving the newest message', async ({ page }) => {
  test.setTimeout(90_000)
  await assertStableOpen(page, '?mode=near-top', true)
})


test('switching chats on a narrow screen shows the new history without an animated intermediate frame', async ({ page }) => {
  await page.setViewportSize({ width: 393, height: 851 })
  await installSampler(page)
  await page.goto(`${fixture}?mode=short`)
  await expect(page.locator('[data-row="m-39"]')).toBeVisible()
  await page.getByRole('button', { name: 'Open another chat' }).click()
  await expect(page.locator('[data-row="another-m-39"]')).toBeVisible()
  await page.waitForTimeout(500)

  const samples = await page.evaluate(() => (window as unknown as { __samples: Sample[] }).__samples)
  assertStableFrames(samples.filter(sample => sample.chat === 'another'))
})
