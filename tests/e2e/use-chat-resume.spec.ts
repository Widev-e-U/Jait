import { test, expect } from '@playwright/test'

test.describe('useChat stream resume lifecycle', () => {
  test('streams without synchronously reading or rewriting transcript startup snapshots', async ({ page }) => {
    await page.addInitScript(() => {
      const calls: string[] = []
      Reflect.set(window, '__startupTranscriptStorageCalls', calls)
      for (const method of ['getItem', 'setItem'] as const) {
        const original = Storage.prototype[method]
        Storage.prototype[method] = function (key: string, value?: string) {
          if (key.startsWith('jait:startup-chat:')) calls.push(method)
          return method === 'getItem'
            ? original.call(this, key)
            : original.call(this, key, value!)
        } as typeof original
      }
    })
    await page.goto('/use-chat-resume-repro.html')
    await expect(page.getByTestId('message-count')).toHaveText('2')
    await expect(page.getByTestId('loading')).toHaveText('true')
    // Cover the former 750 ms periodic transcript write.
    await page.waitForTimeout(1_000)
    expect(await page.evaluate(() => Reflect.get(window, '__startupTranscriptStorageCalls'))).toEqual([])
  })

  test('does not duplicate a user message when turn start arrives before POST headers', async ({ page }) => {
    await page.goto('/use-chat-resume-repro.html?early-start=1')
    await expect(page.getByTestId('stream-fetch-count')).toHaveText('1')
    await page.getByRole('button', { name: 'Send race prompt' }).click()
    await expect(page.getByTestId('race-send-state')).toHaveText('received')
    await expect(page.getByTestId('race-user-count')).toHaveText('1')
    await expect(page.getByTestId('race-send-result')).toHaveText('sent')
    await expect(page.getByTestId('race-send-state')).toHaveText('received')
    await expect(page.getByTestId('race-user-count')).toHaveText('1')
  })

  test('does not open duplicate resume streams on focus/pageshow/online while one is active', async ({ page }) => {
    await page.goto('/use-chat-resume-repro.html')

    await expect(page.getByRole('heading', { name: 'useChat Resume Repro' })).toBeVisible()
    await expect(page.getByTestId('stream-fetch-count')).toHaveText('1')
    await expect(page.getByTestId('loading')).toHaveText('true')
    await expect(page.getByTestId('history-loading')).toHaveText('false')
    await expect(page.getByTestId('message-count')).toHaveText('2')

    for (const eventName of ['focus', 'pageshow', 'online', 'visibilitychange'] as const) {
      await page.evaluate((name) => {
        if (name === 'visibilitychange') document.dispatchEvent(new Event(name))
        else if (name === 'pageshow') window.dispatchEvent(new PageTransitionEvent(name, { persisted: true }))
        else if (name === 'online') { window.dispatchEvent(new Event('offline')); window.dispatchEvent(new Event(name)) }
        else window.dispatchEvent(new Event(name))
      }, eventName)
      await page.waitForTimeout(100)
      await expect(page.getByTestId('stream-fetch-count'), `${eventName} should not restart the active stream`).toHaveText('1')
    }
  })

  test('retries a failed initial snapshot before opening the durable subscription', async ({ page }) => {
    await page.goto('/use-chat-resume-repro.html?stall-first=1')
    await expect(page.getByTestId('snapshot-fetch-count')).toHaveText('2')
    await expect(page.getByTestId('stream-fetch-count')).toHaveText('1')
    await expect(page.getByTestId('history-loading')).toHaveText('false')
    await expect(page.getByTestId('message-count')).toHaveText('2')
  })

  test('keeps exponential backoff across consecutive failed generations', async ({ page }) => {
    await page.goto('/use-chat-resume-repro.html?fail-first-two=1')

    await expect(page.getByTestId('stream-fetch-count')).toHaveText('3', { timeout: 3_000 })
    const fetchTimes = await page.evaluate(() => Reflect.get(window, '__resumeStreamFetchTimes') as number[])
    const firstDelay = fetchTimes[1] - fetchTimes[0]
    const secondDelay = fetchTimes[2] - fetchTimes[1]

    expect(firstDelay).toBeGreaterThanOrEqual(200)
    expect(firstDelay).toBeLessThan(450)
    expect(secondDelay).toBeGreaterThanOrEqual(450)
    expect(secondDelay).toBeLessThan(800)
  })

  test('uses the durable subscription after session creation while the legacy POST body stalls', async ({ page }) => {
    await page.goto('/use-chat-resume-repro.html?stall-initial-direct=1')

    await expect(page.getByTestId('direct-fetch-count')).toHaveText('1')
    await expect(page.getByTestId('stream-fetch-count')).toHaveText('1', { timeout: 5_000 })
    await expect(page.getByTestId('assistant-content')).toHaveText('latest content recovered without reload')
    await expect(page.getByTestId('loading')).toHaveText('false')
  })

  test('recovers a stale event subscription when the tab wakes', async ({ page }) => {
    test.setTimeout(60_000)
    await page.goto('/use-chat-resume-repro.html?stall-after-snapshot=1')

    await expect(page.getByTestId('stream-fetch-count')).toHaveText('1')
    await expect(page.getByTestId('history-loading')).toHaveText('false')
    await expect(page.getByTestId('message-count')).toHaveText('2')

    await page.evaluate(() => {
      const now = Date.now
      Date.now = () => now() + 60_000
      window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true }))
    })
    await expect(page.getByTestId('stream-fetch-count')).toHaveText('2')

    expect(await page.evaluate(() => Reflect.get(window, '__resumeStreamFetchCount'))).toBe(2)
    await expect(page.getByTestId('history-loading')).toHaveText('false')
    await expect(page.getByTestId('message-count')).toHaveText('2')
  })
})
