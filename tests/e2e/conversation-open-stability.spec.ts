import path from 'node:path'
import { expect, test, type Page } from '@playwright/test'

test.use({ screenshot: 'off' })

const fixture = `/@fs${path.resolve(__dirname, 'fixtures/conversation-open-stability.html')}`

type Sample = {
  t: number
  lastBottom: number
  visible: boolean
  skeleton: boolean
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
      const scroll = document.querySelector<HTMLElement>('[data-conversation-scroll]')
      const skeleton = !!document.querySelector('[data-testid="conversation-positioning-skeleton"]')
      if (scroll) {
        const rows = scroll.querySelectorAll<HTMLElement>('[data-row]')
        const last = rows[rows.length - 1]
        const visible = getComputedStyle(scroll).visibility === 'visible'
        if (last) {
          samples.push({
            t: Math.round(performance.now() - start),
            lastBottom: Math.round(last.getBoundingClientRect().bottom - scroll.getBoundingClientRect().top),
            visible,
            skeleton,
            st: Math.round(scroll.scrollTop),
            sh: scroll.scrollHeight,
            n: rows.length,
            sizer: Math.round(last.parentElement?.parentElement?.getBoundingClientRect().height ?? 0),
          })
        }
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
  const shown = samples.filter((s) => s.visible && !s.skeleton)
  expect(shown.length).toBeGreaterThan(10)

  const finalBottom = shown[shown.length - 1]!.lastBottom
  const moved = shown.filter((s) => Math.abs(s.lastBottom - finalBottom) > 1)
  expect(moved, JSON.stringify(samples.slice(0, 80))).toEqual([])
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
