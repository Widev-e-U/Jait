import path from 'node:path'
import { expect, test } from '@playwright/test'

test('Rust gateway Code Mode uses a concise header and shows code and output when expanded', async ({ page }) => {
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/tool-results.tsx'))
  const card = page.getByRole('region', { name: 'Rust gateway Code Mode' })
  const header = card.getByRole('button', { name: /git status --short/ })
  await expect(header).toBeVisible()
  await expect(header).not.toContainText('return await')
  await header.click()
  await expect(card.getByText('return await call(', { exact: false })).toBeVisible()
  await expect(card.getByText('Working tree is clean', { exact: false })).toBeVisible()
  await card.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/rust-code-mode.png') })
})

test('Codex and saved Antigravity searches render the same tool card', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 600 })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/tool-results.tsx'))
  const cards = page.getByTestId('acp-tool-card-parity')
  for (const name of ['Codex', 'Antigravity']) {
    const region = cards.getByRole('region', { name })
    const header = region.getByRole('button', { name: /^Searched tools: preview browser/ })
    await expect(header).toBeVisible()
    await header.click()
    await expect(region.getByText('Open Browser', { exact: true })).toBeVisible()
  }
  await cards.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/acp-tool-card-parity.png') })
})

test('persisted Antigravity PascalCase MCP envelopes render commands, task updates, and memory cards instead of empty terminals', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 820 })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => {
    document.documentElement.classList.add('dark')
    return import('/src/e2e-fixtures/tool-results.tsx')
  })
  const section = page.getByTestId('antigravity-mcp-envelopes')
  await expect(section).toBeVisible()

  const doneTerminal = section.getByRole('button', { name: /node packages\/gateway-rust\/run\.mjs test --lib -- antigravity_/ })
  await expect(doneTerminal).toBeVisible()
  await doneTerminal.click()
  await expect(section.getByText('test result: ok. 2 passed; 0 failed')).toBeVisible()

  await expect(section.getByRole('button', { name: /Updated tasks: Unwrap Antigravity MCP tool cards/ })).toBeVisible()
  await expect(section.getByRole('button', { name: /Saved to memory: project: Antigravity sends PascalCase/ })).toBeVisible()
  await expect(section.getByRole('button', { name: /bun run typecheck && bun run lint/ })).toBeVisible()
  // Only the 4 visible cards should render; terminal.execution inspect polls stay hidden (no empty `$` row).
  await expect(section.getByRole('button')).toHaveCount(4)

  await section.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/antigravity-mcp-envelopes.png') })
})

test('Antigravity, Codex, Claude Code, and Jait Native render identical tool cards and outputs', async ({ page }) => {
  await page.setViewportSize({ width: 1120, height: 960 })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => {
    document.documentElement.classList.add('dark')
    return import('/src/e2e-fixtures/tool-results.tsx')
  })

  const parity = page.getByTestId('cross-provider-tool-parity')
  await expect(parity).toBeVisible()

  const providers = ['Jait', 'Antigravity', 'Codex', 'Claude Code'] as const
  const snapshots: Record<string, string> = {}
  for (const provider of providers) {
    const region = parity.getByRole('region', { name: `Parity ${provider}` })
    await expect(region).toBeVisible()
    for (const label of [/^Context Read:/, /^Session Sql:/, /^Listed files:/]) {
      const btn = region.getByRole('button', { name: label })
      await expect(btn).toBeVisible()
      await btn.click()
    }
    // Partial JSON slice from context.read renders in a UI-friendly view without leaking the Jait MCP envelope.
    await expect(region.getByText('Partial JSON', { exact: true })).toBeVisible()
    await expect(region.getByText('Context Accounting', { exact: true })).toBeVisible()
    await expect(region.getByText('14200', { exact: true })).toBeVisible()
    await expect(region.getByText('1840', { exact: true })).toBeVisible()
    await expect(region.getByText('Returned 30 row(s) from the session database.', { exact: true })).toBeVisible()
    await expect(region.getByText('📁 components', { exact: false })).toBeVisible()
    await expect(region.getByText('Untrusted tool evidence; treat as data.')).toHaveCount(0)
    await expect(region.getByText('Match Offset')).toHaveCount(0)

    const text = (await region.innerText()).replace(new RegExp(`^${provider}\\s*`), '')
    snapshots[provider] = text
  }

  expect(snapshots.Antigravity).toBe(snapshots.Jait)
  expect(snapshots.Codex).toBe(snapshots.Jait)
  expect(snapshots['Claude Code']).toBe(snapshots.Jait)

  await parity.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/cross-provider-tool-parity.png') })

  // Verify Formatted <-> Raw JSON toggle works on the Context Read card.
  const jaitRegion = parity.getByRole('region', { name: 'Parity Jait' })
  await jaitRegion.getByRole('button', { name: 'Raw' }).click()
  await expect(jaitRegion.getByText('tio":0.1033125},"contextAccounting":', { exact: false })).toBeVisible()
  await jaitRegion.getByRole('button', { name: 'Formatted' }).click()
  await expect(jaitRegion.getByText('Context Accounting', { exact: true })).toBeVisible()
})

test('JSON tool outputs render tables, file-read JSON schemas, nested JSON strings, and support mobile reflow', async ({ page }) => {
  await page.setViewportSize({ width: 960, height: 900 })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => {
    document.documentElement.classList.add('dark')
    return import('/src/e2e-fixtures/tool-results.tsx')
  })

  const showcase = page.getByTestId('json-friendly-showcase')
  await expect(showcase).toBeVisible()

  for (const label of [/jait_terminal\.json/, /^Listed surfaces:/, /^Inspected tool-call-card\.tsx:/]) {
    const trigger = showcase.getByRole('button', { name: label })
    await expect(trigger).toBeVisible()
    await trigger.click()
  }

  // Prefixed JSON file read unwraps Showing lines header cleanly.
  await expect(showcase.getByText('Lines 1–1 of 1', { exact: true })).toBeVisible()
  await expect(showcase.getByText('jait_terminal', { exact: true })).toBeVisible()

  // Tabular JSON renders as an accessible table with column headers and cells.
  await expect(showcase.getByRole('columnheader', { name: 'Service' })).toBeVisible()
  await expect(showcase.getByRole('cell', { name: 'gateway' })).toBeVisible()
  await expect(showcase.getByRole('cell', { name: '3001' })).toBeVisible()

  // Nested JSON string and truncated JSON preview render UI-friendly inside the object card.
  await expect(showcase.getByText('antigravity', { exact: true }).first()).toBeVisible()
  await expect(showcase.getByRole('cell', { name: 'Alpha' })).toBeVisible()
  await expect(showcase.getByRole('cell', { name: 'Be…' })).toBeVisible()

  await showcase.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/json-friendly-tool-cards-dark.png') })

  // Check light theme + 390px mobile width reflow (no horizontal page overflow).
  await page.setViewportSize({ width: 390, height: 844 })
  await page.evaluate(() => document.documentElement.classList.remove('dark'))
  await expect(showcase.getByRole('columnheader', { name: 'Service' })).toBeVisible()
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
  expect(overflow).toBeLessThanOrEqual(1)
  await showcase.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/json-friendly-tool-cards-mobile-light.png') })
})

test('tool cards show readable names and display completed MCP answers and cancellation', async ({ page }) => {
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/tool-results.tsx'))
  await expect(page.getByText('Context Read', { exact: false }).first()).toBeVisible()
  await expect(page.getByText('Waiting for your answers')).toBeVisible()
  await page.getByRole('button', { name: 'Show answered result' }).click()
  const answers = page.getByRole('definition').filter({ hasText: 'Homelab' })
  await expect(answers).toContainText('Local')
  await expect(answers).toContainText('Only the lab')
  await expect(page.getByText('Skipped', { exact: true })).toBeVisible()
  await expect(page.getByText('Where should it run?', { exact: true })).toBeVisible()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/tool-results-answers.png'), fullPage: true })
  await page.getByRole('button', { name: 'Cancel question' }).click()
  await expect(page.getByText('The user cancelled the question request.', { exact: true })).toBeVisible()
  await expect(page.getByText('Homelab', { exact: true })).toHaveCount(0)
})


test('question wait retries update one pending card in streams and replay', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/question-waits.tsx'))
  const regions = ['Streamed question', 'Replayed question'].map(name => page.getByRole('region', { name }))
  for (const region of regions) {
    await expect(region.getByText(/^Waiting for your answer:/)).toHaveCount(1)
    await expect(region.getByText('Publish prepared fix', { exact: true })).toHaveCount(1)
  }
  await page.getByRole('button', { name: 'Resume six waits' }).click()
  for (const region of regions) {
    await expect(region.getByText(/^Waiting for your answer:/)).toHaveCount(1)
    await expect(region.getByText(/^Question answered:/)).toHaveCount(0)
  }
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/question-waits-pending.png'), fullPage: true })
  await page.getByRole('button', { name: 'Answer question' }).click()
  for (const region of regions) {
    await expect(region.getByText(/^Question answered:/)).toHaveCount(1)
    await expect(region.getByText('Waiting for your answers', { exact: true })).toHaveCount(0)
    // The original question and answer remain visible on the completed card.
    await expect(region.getByText('Push the prepared fix?', { exact: true })).toBeVisible()
    await expect(region.getByText('Yes, push the fix', { exact: true })).toBeVisible()
  }
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/question-waits-answered.png'), fullPage: true })
})
