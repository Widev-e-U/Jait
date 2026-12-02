import path from 'node:path'
import { expect, test } from '@playwright/test'

test('renders Google Antigravity grouped quota buckets in the Usage modal', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 844 })
  const now = new Date()
  const in3h43m = new Date(now.getTime() + (3 * 60 + 43) * 60_000).toISOString()
  const in6d22h = new Date(now.getTime() + (6 * 24 + 22) * 60 * 60_000).toISOString()

  await page.route('**/api/provider-usage/summary*', (route) => {
    return route.fulfill({
      json: {
        generatedAt: now.toISOString(),
        profiles: [
          {
            id: 'antigravity-acp-1',
            providerType: 'antigravity-acp',
            providerLabel: 'Google Antigravity',
            profileLabel: 'Privat',
            locationLabel: 'Gateway profile',
            error: null,
            quotas: [
              {
                accountId: 'antigravity-acp-1',
                providerType: 'antigravity-acp',
                rateLimitType: 'gemini-5h',
                status: 'allowed',
                utilization: 0.24,
                resetsAt: in3h43m,
                resetSource: 'provider-reported',
                isUsingOverage: false,
                updatedAt: now.toISOString(),
                planType: null,
                windowDurationMins: 300,
                credits: null,
                models: [],
                activityCost: null,
                label: '5-hour limit',
                groupName: 'Gemini Models',
                groupDescription: 'Models within this group: Gemini 4 Neon, Gemini 4 Carbon, Gemini 4 Hydrogen',
              },
              {
                accountId: 'antigravity-acp-1',
                providerType: 'antigravity-acp',
                rateLimitType: 'gemini-weekly',
                status: 'allowed',
                utilization: 0.07,
                resetsAt: in6d22h,
                resetSource: 'provider-reported',
                isUsingOverage: false,
                updatedAt: now.toISOString(),
                planType: null,
                windowDurationMins: 10_080,
                credits: null,
                models: [],
                activityCost: null,
                label: 'Weekly limit',
                groupName: 'Gemini Models',
                groupDescription: 'Models within this group: Gemini 4 Neon, Gemini 4 Carbon, Gemini 4 Hydrogen',
              },
              {
                accountId: 'antigravity-acp-1',
                providerType: 'antigravity-acp',
                rateLimitType: '3p-5h',
                status: 'allowed',
                utilization: 0,
                resetsAt: null,
                resetSource: null,
                isUsingOverage: false,
                updatedAt: now.toISOString(),
                planType: null,
                windowDurationMins: 300,
                credits: null,
                models: [],
                activityCost: null,
                label: '5-hour limit',
                groupName: 'Claude and GPT models',
                groupDescription: 'Models within this group: Claude Opus 5.5, Claude Sonnet 5.5',
              },
              {
                accountId: 'antigravity-acp-1',
                providerType: 'antigravity-acp',
                rateLimitType: '3p-weekly',
                status: 'allowed',
                utilization: 0,
                resetsAt: null,
                resetSource: null,
                isUsingOverage: false,
                updatedAt: now.toISOString(),
                planType: null,
                windowDurationMins: 10_080,
                credits: null,
                models: [],
                activityCost: null,
                label: 'Weekly limit',
                groupName: 'Claude and GPT models',
                groupDescription: 'Models within this group: Claude Opus 5.5, Claude Sonnet 5.5',
              },
            ],
          },
          {
            id: 'codex-1',
            providerType: 'codex',
            providerLabel: 'Codex',
            profileLabel: 'Personal',
            locationLabel: 'Gateway profile',
            error: null,
            quotas: [
              {
                accountId: 'codex-1',
                providerType: 'codex',
                rateLimitType: 'five_hour',
                status: 'allowed',
                utilization: 0.15,
                resetsAt: in3h43m,
                resetSource: 'provider-reported',
                isUsingOverage: false,
                updatedAt: now.toISOString(),
                planType: 'plus',
                windowDurationMins: 300,
                credits: null,
                models: [],
                activityCost: null,
              },
            ],
          },
        ],
      },
    })
  })

  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/usage-prefetch.tsx'))
  await page.getByRole('button', { name: 'Show usage' }).click()

  await expect(page.getByRole('heading', { name: 'Gemini Models' })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Claude and GPT models' })).toBeVisible()
  await expect(page.getByText('24% used', { exact: true })).toBeVisible()
  await expect(page.getByText('7% used', { exact: true })).toBeVisible()
  await expect(page.locator('svg title', { hasText: 'Antigravity' })).toHaveCount(1)

  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/antigravity-usage-modal.png') })
})

test('renders the Antigravity brand icon in project and chat rows', async ({ page }) => {
  await page.setViewportSize({ width: 420, height: 220 })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/antigravity-session-rows.tsx'))

  await expect(page.locator('svg title', { hasText: 'Antigravity' })).toHaveCount(3)
  await expect(page.locator('svg.lucide-network')).toHaveCount(0)

  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/antigravity-chat-rows.png') })
})
