import path from 'node:path'
import { expect, test } from '@playwright/test'

const shotsDir = path.resolve(__dirname, '../../.jait/shots')

const sampleFlow = {
  provider: 'jait',
  model: 'muse-glimmer-1.5-30b',
  usageSummary: {
    durationMs: 8016,
    promptTokens: 21805,
    completionTokens: 1013,
    totalTokens: 22818,
    tokenUsageEstimated: false,
    requestCount: 2,
  },
  rounds: [
    {
      round: 1,
      createdAt: '2026-12-23T12:36:28.623Z',
      model: 'muse-glimmer-1.5-30b',
      messages: [
        { role: 'system', content: 'You are Jait.' },
        { role: 'user', content: 'is the token speed really over 200/s???' },
      ],
      metrics: {
        requestCount: 1,
        durationMs: 4973,
        promptTokens: 9885,
        completionTokens: 767,
        totalTokens: 10652,
        tokensPerSecond: 154.2,
        contextUsage: {
          system: 3270,
          history: 2060,
          toolResults: 0,
          tools: 5414,
          total: 10744,
          limit: 128000,
          ratio: 0.0839375,
        },
      },
    },
    {
      round: 2,
      createdAt: '2026-12-23T12:36:34.205Z',
      model: 'muse-glimmer-1.5-30b',
      messages: [
        { role: 'system', content: 'You are Jait.' },
        { role: 'user', content: 'is the token speed really over 200/s???' },
        { role: 'assistant', content: 'Checking metrics.' },
      ],
      metrics: {
        requestCount: 1,
        durationMs: 3043,
        promptTokens: 11920,
        completionTokens: 246,
        totalTokens: 12166,
        tokensPerSecond: 80.8,
        contextUsage: {
          system: 3270,
          history: 2998,
          toolResults: 867,
          tools: 6089,
          total: 13224,
          limit: 128000,
          ratio: 0.1033125,
        },
      },
    },
  ],
}

test('lazy-loaded trace dialog shows visible loading state and then renders trace rows and real average speed without clicking Raw', async ({ page }) => {
  let resolveFetch!: () => void
  const fetchGate = new Promise<void>((resolve) => { resolveFetch = resolve })

  await page.route('**/api/sessions/sess-trace/messages/1/context-flow', async (route) => {
    await fetchGate
    await route.fulfill({ json: { contextFlow: sampleFlow } })
  })

  await page.goto('/src/e2e-fixtures/context-flow-dialog.html?mode=lazy&dark')
  const msg = page.locator('[data-message-from="assistant"]').first()
  await msg.hover()
  await page.getByRole('button', { name: 'View LLM context' }).click()

  const dialog = page.getByRole('dialog', { name: 'LLM Context Flow' })
  await expect(dialog).toBeVisible()
  // Must render the visible loading indicator instead of an empty modal or a bare response stub.
  await expect(dialog.locator('[data-load-state="pending"]')).toBeVisible()
  await expect(dialog.locator('[data-load-state="pending"]')).toContainText('Loading context trace…')
  await expect(dialog.getByText('assistant response')).toHaveCount(0)

  if (process.env.JAIT_CAPTURE_TRACE_SHOTS === '1') {
    await page.screenshot({ path: path.join(shotsDir, 'trace-modal-loading-fixed.png'), animations: 'disabled' })
  }

  resolveFetch()

  // Must render the full trace and true total-completion / total-duration average speed without switching tabs.
  await expect(dialog.getByText('Round 1', { exact: true })).toBeVisible()
  await expect(dialog.getByText('Round 2', { exact: true })).toBeVisible()
  await expect(dialog.getByText('126.4 tok/s')).toBeVisible()

  if (process.env.JAIT_CAPTURE_TRACE_SHOTS === '1') {
    await page.screenshot({ path: path.join(shotsDir, 'trace-modal-fixed.png'), animations: 'disabled' })
  }
})

test('truncated multi-round trace displays full-turn average speed and total round count from usageSummary', async ({ page }) => {
  await page.goto('/src/e2e-fixtures/context-flow-dialog.html?mode=truncated&dark')
  const msg = page.locator('[data-message-from="assistant"]').first()
  await msg.hover()
  await page.getByRole('button', { name: 'View LLM context' }).click()

  const dialog = page.getByRole('dialog', { name: 'LLM Context Flow' })
  await expect(dialog).toBeVisible()
  await expect(dialog.getByText('85.1 tok/s')).toBeVisible()
  await expect(dialog.getByText('13 rounds', { exact: true })).toBeVisible()
})

test('session performance dialog loads real persisted token and average speed metrics when message contextFlows are stripped', async ({ page }) => {
  await page.route('**/api/sessions/sess-trace/messages?view=metrics', async (route) => {
    await route.fulfill({
      json: {
        metrics: {
          completionTokens: 9272,
          promptTokens: 406057,
          totalDurationMs: 84023,
          tokensPerSecond: 110.35073729812075,
          textWritten: 15080,
          assistantTurns: 3,
          tokenUsageEstimated: false,
        },
      },
    })
  })

  await page.goto('/src/e2e-fixtures/context-flow-dialog.html?mode=lazy&dark')
  await page.getByRole('button', { name: /34%/ }).click()

  const dialog = page.getByRole('dialog', { name: 'Context Window Breakdown' })
  await expect(dialog).toBeVisible()
  await expect(dialog.getByText('110.4 tok/s')).toBeVisible()
  await expect(dialog.getByText('9.3k out')).toBeVisible()
  await expect(dialog.getByText('84.0s')).toBeVisible()

  if (process.env.JAIT_CAPTURE_TRACE_SHOTS === '1') {
    await page.screenshot({ path: path.join(shotsDir, 'session-metrics-fixed.png'), animations: 'disabled' })
  }
})
