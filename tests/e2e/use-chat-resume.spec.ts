import { test, expect } from '@playwright/test'
import path from 'node:path'

test.describe('useChat stream resume lifecycle', () => {
  for (const delivery of ['live', 'replay', 'snapshot']) {
    test(`keeps a delivered steer out of a late queue snapshot (${delivery})`, async ({ page }) => {
      await page.setViewportSize({ width: 393, height: 750 })
      await page.goto(`/use-chat-resume-repro.html?steering-queue=${delivery}`)
      const preview = page.getByTestId('steering-preview')
      await expect.poll(() => page.evaluate(() => Reflect.get(window, '__resumeStreamFetchCount'))).toBe(1)
      const steeringRow = preview.getByText('Steers at next step', { exact: true })
      const delivered = preview.getByText('Steered into running turn', { exact: true })
      const steer = preview.getByText('Berücksichtige den Betonzaun bei der Einfahrt.', { exact: true })
      await expect(preview.getByText('Ich prüfe die Zufahrt zur Waschbox.')).toBeVisible()
      await page.getByRole('button', { name: 'Receive queue snapshot' }).click()
      if (delivery !== 'snapshot') {
        await expect(steeringRow).toBeVisible()
        await expect(delivered).toHaveCount(0)
      } else {
        await expect(delivered).toHaveCount(1)
        await expect(steer).toHaveCount(1)
        await expect(steeringRow).toHaveCount(0)
      }

      await page.getByRole('button', { name: 'Deliver steer' }).click()
      await expect(preview.getByText('Ich zeichne die Einfahrt bei den Zapfsäulen ein.')).toBeVisible()
      await page.getByRole('button', { name: 'Receive queue snapshot' }).click()
      await expect(delivered).toHaveCount(1)
      await expect(steer).toHaveCount(1)
      await expect(steeringRow).toHaveCount(0)
      await expect(preview.getByText('Vergleiche danach die Ladeplätze.', { exact: true })).toBeVisible()
      if (delivery === 'live') {
        await preview.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/steering-single-mobile.png') })
      }
    })
  }

  test('reopens a streaming chat and continues the partial answer', async ({ page }) => {
    await page.setViewportSize({ width: 393, height: 750 })
    await page.goto('/use-chat-resume-repro.html?steering-queue=rejoin')
    const preview = page.getByTestId('steering-preview')
    const partial = preview.getByText('Ich prüfe die Zufahrt zur Waschbox.')
    const connectionCount = () => page.evaluate(() => Reflect.get(window, '__resumeStreamFetchCount'))
    await expect.poll(connectionCount).toBe(1)
    await expect(partial).toBeVisible()

    await page.getByRole('button', { name: 'Leave chat' }).click()
    await expect(partial).toHaveCount(0)
    await page.getByRole('button', { name: 'Reopen chat' }).click()
    await expect.poll(connectionCount).toBe(2)
    await expect.poll(() => page.evaluate(() => Reflect.get(window, '__resumeLastEventId'))).toBe('5')
    await expect(partial).toHaveCount(1)
    await expect(partial).toBeVisible()

    await page.getByRole('button', { name: 'Deliver steer' }).click()
    await expect(preview.getByText('Ich zeichne die Einfahrt bei den Zapfsäulen ein.')).toBeVisible()
    await expect(partial).toHaveCount(1)
    await expect(preview.getByText('lageplan.png', { exact: true })).toBeVisible()
    await expect(preview.getByText('Steered into running turn', { exact: true })).toHaveCount(1)
    await preview.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-rejoin-steering.png') })
  })

  test('keeps the active stream running when a send is queued', async ({ page }) => {
    await page.goto('/use-chat-resume-repro.html?steering-queue=rejoin')
    const preview = page.getByTestId('steering-preview')
    await expect.poll(() => page.evaluate(() => Reflect.get(window, '__resumeStreamFetchCount'))).toBe(1)
    await expect(preview).toHaveAttribute('aria-busy', 'true')

    await page.getByRole('button', { name: 'Queue follow-up' }).click()
    await expect(preview.getByText('Vergleiche danach die Ladeplätze.', { exact: true })).toBeVisible()
    await expect(preview).toHaveAttribute('aria-busy', 'true')
    await page.getByRole('button', { name: 'Deliver steer' }).click()
    await expect(preview.getByText('Ich zeichne die Einfahrt bei den Zapfsäulen ein.')).toBeVisible()
  })

  for (const failure of ['503', 'disconnect']) {
    test(`retries a send across gateway restart (${failure}) with the same message ID`, async ({ page }) => {
      await page.goto(`/use-chat-resume-repro.html?restart-send=${failure}`)
      await expect(page.getByTestId('stream-fetch-count')).toHaveText('1')
      await page.getByRole('button', { name: 'Send race prompt' }).click()
      await expect(page.getByTestId('race-send-result')).toHaveText('sent', { timeout: 3000 })
      await expect(page.getByTestId('race-send-state')).toHaveText('received')
      await expect(page.getByTestId('race-user-count')).toHaveText('1')
      const posts = await page.evaluate(() => Reflect.get(window, '__resumePosts') as string[])
      expect(posts).toHaveLength(2)
      expect(posts[1]).toBe(posts[0])
    })
  }

  test('recovers a completed turn when gateway restart interrupts the first subscription', async ({ page }) => {
    await page.goto('/use-chat-resume-repro.html?finish-offline=1')
    await expect(page.getByTestId('loading')).toHaveText('true')
    await expect(page.getByTestId('loading')).toHaveText('false', { timeout: 3000 })
    await expect(page.getByTestId('assistant-content')).toHaveText('finished')
  })

  test('an idle heartbeat repairs a missed completion on an open stream', async ({ page }) => {
    await page.goto('/use-chat-resume-repro.html?idle-heartbeat=1')
    await expect(page.getByTestId('stream-fetch-count')).toHaveText('1')
    await expect(page.getByTestId('loading')).toHaveText('true')
    await page.evaluate(() => Reflect.get(window, '__idleHeartbeat')())
    await expect(page.getByTestId('loading')).toHaveText('false', { timeout: 3000 })
    await expect(page.getByTestId('assistant-content')).toHaveText('finished')
  })

  test('recovers the saved answer after losing the send acknowledgement', async ({ page }) => {
    await page.goto('/use-chat-resume-repro.html?restart-send=lost-ack')
    await expect(page.getByTestId('stream-fetch-count')).toHaveText('1')
    await page.getByRole('button', { name: 'Send race prompt' }).click()
    await expect(page.getByTestId('race-send-result')).toHaveText('sent')
    await expect(page.getByTestId('loading')).toHaveText('false')
    await expect(page.getByTestId('assistant-content')).toHaveText('finished')
    await expect(page.getByTestId('race-user-count')).toHaveText('1')
  })

  for (const failure of ['cancel', 'rejected']) {
    test(`clears sending without retrying after ${failure}`, async ({ page }) => {
      await page.goto(`/use-chat-resume-repro.html?restart-send=${failure}`)
      await expect(page.getByTestId('stream-fetch-count')).toHaveText('1')
      await page.getByRole('button', { name: 'Send race prompt' }).click()
      if (failure === 'cancel') await page.getByRole('button', { name: 'Stop sending' }).click()
      await expect(page.getByTestId('race-send-result')).toHaveText('retry')
      await expect(page.getByTestId('race-send-state')).toHaveText('')
      await expect(page.getByTestId('loading')).toHaveText('false')
      expect(await page.evaluate(() => Reflect.get(window, '__resumePosts'))).toHaveLength(1)
    })
  }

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

  for (const [echo, count] of [['upload', '1'], ['other', '2']] as const) {
    test(`matches live prompts by client ID (${echo})`, async ({ page }) => {
      await page.goto(`/use-chat-resume-repro.html?early-start=1&echo=${echo}`)
      await expect(page.getByTestId('stream-fetch-count')).toHaveText('1')
      await page.getByRole('button', { name: 'Send race prompt' }).click()
      await expect(page.getByTestId('race-send-result')).toHaveText('sent')
      await expect(page.getByTestId('race-user-count')).toHaveText(count, { timeout: 2000 })
    })
  }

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

    // Two failed opens, a successful reconnect, then a fresh snapshot subscription.
    await expect(page.getByTestId('stream-fetch-count')).toHaveText('4', { timeout: 3_000 })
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
