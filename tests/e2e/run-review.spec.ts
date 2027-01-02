import path from 'node:path'
import { expect, test, type Page } from '@playwright/test'

async function openReview(page: Page) {
  await page.getByRole('button', { name: 'Chat actions' }).click()
  await page.getByRole('menuitem', { name: 'Review run' }).click()
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await expect(page.getByRole('tab', { name: 'Overview' })).toHaveAttribute('aria-selected', 'true')
}

for (const width of [1100, 390]) test(`review evidence and export at ${width}px`, async ({ page }) => {
  await page.setViewportSize({ width, height: 940 })
  await page.route('**/api/**', route => route.fulfill({ json: {} }))
  await page.route('**/api/sessions/sample/review', route => route.fulfill({ json: {
    state: 'interrupted', requests: [2200, 1740].map((tokens, i) => ({
      at: 1735689600000 + i * 12000, model: 'local', backend: 'ollama', tokens, compactedBytes: i * 3200,
      composition: { bytes: { instructions: 1300, dynamic: 350, schemas: 1260, user: 142, assistant: 517, results: 2030 }, largestResults: [['jait.terminal', 2030]] },
    })),
  } }))
  await page.goto('/src/e2e-fixtures/run-review.html')
  await openReview(page)
  await page.getByRole('tab', { name: 'Context' }).click()
  await expect(page.getByText(/1,740 estimated tokens/)).toBeVisible()
  await page.getByRole('tab', { name: 'Evidence' }).click()
  await page.getByRole('combobox').last().click()
  const menu = page.getByRole('listbox')
  await expect(menu).toBeInViewport({ ratio: 1 })
  await expect(menu.getByRole('option', { selected: true })).toHaveText('Unassessed')
  if (width === 390) await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/review-choices-390.png'), animations: 'disabled' })
  await page.getByRole('option', { name: 'Contradicts', exact: true }).click()
  await page.getByText(/jait.terminal · Failed/).click()
  await expect(page.getByText(/Empty date fixture failed/)).toBeVisible()
  const pane = page.getByRole('complementary', { name: 'Run review' })
  expect(await pane.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true)
  await page.screenshot({path: path.resolve(__dirname, `../../.jait/shots/run-review-${width}.png`)})
  const download = page.waitForEvent('download')
  await page.getByRole('button', { name: 'Export report' }).click()
  const file = path.resolve(__dirname, `../../.jait/artifacts/run-review-${width}.json`)
  await (await download).saveAs(file)
  const picker = page.getByLabel('Choose report to verify')
  await picker.setInputFiles(file)
  await expect(page.getByText(/Consistent with manifest/)).toBeVisible()
  if (width === 1100) {
    await page.getByText(/Consistent with manifest/).scrollIntoViewIfNeeded()
    await page.screenshot({path: path.resolve(__dirname, '../../.jait/shots/review-verified.png')})
  }
  await picker.setInputFiles({ name: 'invalid.json', mimeType: 'application/json', buffer: Buffer.from('{}') })
  await expect(page.getByText(/Verification failed/)).toBeVisible()
  await page.reload()
  await openReview(page)
  await page.getByRole('tab', { name: 'Evidence' }).click()
  await expect(page.getByRole('combobox').last()).toHaveText('Contradicts')
  await page.keyboard.press('Escape')
  await expect(page.getByRole('complementary', { name: 'Run review' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Chat actions' })).toBeFocused()
  await page.evaluate(() => {
    const key = 'jait.review.jait.question.chat.sample.m2'
    sessionStorage.setItem(key, JSON.stringify({ digest: 'previous evidence', links: [['test1', 'Supports']] }))
  })
  await openReview(page)
  await page.getByRole('tab', { name: 'Evidence' }).click()
  await expect(page.getByText(/answer or evidence changed/)).toBeVisible()
  await expect(page.getByRole('combobox').last()).toHaveText('Unassessed')
})

for (const worker of [false, true]) test(`side question never steers its ${worker ? 'worker' : 'chat'} and reopens after reload`, async ({ page }) => {
  await page.setViewportSize({ width: worker ? 320 : 1150, height: 720 })
  const source = worker ? { threadId: 'sample' } : { parentSessionId: 'sample' }
  const branch = { id: 'branch', metadata: JSON.stringify({ branch: { kind: 'question', toolFree: true, ...source } }), status: 'active', lastActiveAt: new Date().toISOString() }
  await page.route('**/api/**', route => route.fulfill({ json: {} }))
  await page.route(worker ? '**/api/threads/sample/review' : '**/api/sessions/sample/review', route => route.fulfill({ json: { state: 'started', requests: [] } }))
  await page.route(worker ? '**/api/threads/sample/question' : '**/api/sessions/sample/fork?kind=side', route => route.fulfill({ json: branch }))
  await page.route('**/api/sessions/branch', route => route.fulfill({ json: branch }))
  const posts: { content: string; sessionId: string; mode: string }[] = []
  const answer = 'The import stopped at an empty date. The original task is still running.'
  await page.route('**/api/chat', route => {
    posts.push(route.request().postDataJSON())
    return route.fulfill({ contentType: 'text/event-stream', body: '' })
  })
  await page.route('**/api/sessions/branch/messages*', route => {
    const messages = posts.length ? [
      { id: 'm1', role: 'user', content: posts[0].content },
      { id: 'm2', role: 'assistant', content: answer },
    ] : []
    return route.fulfill({ json: { messages, seq: messages.length, total: messages.length, streaming: false, hasMore: false } })
  })
  await page.goto('/src/e2e-fixtures/run-review.html' + (worker ? '?worker' : ''))
  const composer = page.locator('[contenteditable=true]').first()
  await expect(page.getByText('Review run')).toHaveCount(0)
  await expect(page.getByText('Review progress')).toHaveCount(0)
  await composer.fill('/btw What happened?')
  await composer.press('Enter')
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await expect(page.getByText('Parent received message')).toHaveCount(0)
  await expect(page.getByLabel('Secondary chat panel')).toBeVisible({timeout:15000})
  await expect.poll(() => posts).toEqual([expect.objectContaining({ sessionId: 'branch', content: 'What happened?', mode: 'ask' })])
  await expect(composer).toHaveText('')
  const panel = page.getByLabel('Secondary chat panel')
  expect(await panel.evaluate(el => el.clientHeight)).toBeGreaterThan(300)
  if (worker) {
    await expect(composer).toBeHidden()
    await page.getByRole('button', { name: 'Back to thread' }).click()
  } else {
    await composer.fill('Still working here')
    await panel.locator('[contenteditable=true]').press('Escape')
    await expect(composer).toHaveText('Still working here')
  }
  await expect(composer).toBeFocused()
  await page.reload()
  await page.getByRole('button', { name: worker ? 'Thread actions' : 'Chat actions' }).click()
  await page.getByRole('menuitem', { name: 'Resume question' }).click()
  await expect(page.getByLabel('Secondary chat panel').getByText(answer)).toBeVisible()
  await page.screenshot({path: path.resolve(__dirname, `../../.jait/shots/review-${worker ? 'worker' : 'side'}-resumed.png`)})
  expect(posts).toHaveLength(1)
})

test('a narrow workspace opens a blank side chat with large text and keeps the original draft', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 720 })
  await page.route('**/api/**', route => route.fulfill({ json: {} }))
  await page.route('**/api/sessions/sample/fork?kind=side', route => route.fulfill({ json: {
    id: 'branch', metadata: JSON.stringify({ branch: { kind: 'question', parentSessionId: 'sample', toolFree: true } }),
  } }))
  await page.route('**/api/sessions/branch/messages*', route => route.fulfill({ json: { messages: [], total: 0, seq: 0 } }))
  await page.goto('/src/e2e-fixtures/run-review.html')
  await page.addStyleTag({ content: '#root { width: 320px }' })
  const composer = page.locator('[contenteditable=true]').first()
  await composer.fill('Draft for the main task')
  const actions = page.getByRole('button', { name: 'Chat actions' })
  await actions.press('Enter')
  await page.getByRole('menuitem', { name: /Ask a side question/ }).press('Enter')
  await page.addStyleTag({ content: 'html { font-size: 200% !important }' })
  await expect(composer).toBeHidden()
  const panel = page.getByLabel('Secondary chat panel')
  await expect(panel.locator('[contenteditable=true]')).toBeVisible()
  expect(await panel.evaluate(el => el.clientHeight)).toBeGreaterThan(300)
  const hint = await panel.getByText('Ask Jait…', { exact: true }).boundingBox()
  const attach = await panel.getByRole('button', { name: 'Attach files' }).boundingBox()
  expect(hint!.y + hint!.height).toBeLessThanOrEqual(attach!.y)
  await page.screenshot({path: path.resolve(__dirname, '../../.jait/shots/review-narrow-large.png')})
  await page.getByRole('button', { name: 'Back to chat' }).click()
  await expect(actions).toBeFocused()
  await expect(composer).toHaveText('Draft for the main task')
})

test('review progress retries failed history and restores keyboard focus', async ({ page }) => {
  let calls = 0
  await page.route('**/api/**', route => route.fulfill({ json: {} }))
  await page.route('**/api/threads/sample/review', route => route.fulfill(++calls === 1
    ? { status: 500, json: { error: 'unavailable' } }
    : { json: { state: 'interrupted', requests: [] } }))
  await page.goto('/src/e2e-fixtures/run-review.html?worker&interrupted')
  const progress = page.getByRole('button', { name: 'Review progress' })
  await progress.press('Enter')
  await expect(page.getByRole('alert')).toContainText('Could not load run history')
  await page.getByRole('button', { name: 'Retry' }).click()
  await expect(page.getByText('Recovery checkpoint · interrupted')).toBeVisible()
  await page.getByRole('tab', { name: 'Overview' }).press('Escape')
  await expect(progress).toBeFocused()
})

test('send options submit a side question without replacing a newer draft', async ({ page }) => {
  await page.route('**/api/**', route => route.fulfill({ json: {} }))
  await page.route('**/api/sessions/sample/fork?kind=side', route => route.fulfill({ json: {
    id: 'branch', metadata: JSON.stringify({ branch: { kind: 'question', parentSessionId: 'sample', toolFree: true } }),
  } }))
  await page.route('**/api/sessions/branch/messages*', route => route.fulfill({ json: { messages: [], total: 0, seq: 0 } }))
  let accept!: () => void
  const gate = new Promise<void>(resolve => { accept = resolve })
  await page.route('**/api/chat', async route => {
    await gate
    await route.fulfill({ contentType: 'text/event-stream', body: '' })
  })
  await page.goto('/src/e2e-fixtures/run-review.html')
  const composer = page.locator('[contenteditable=true]').first()
  await composer.fill('What failed?')
  const request = page.waitForRequest('**/api/chat')
  await page.getByRole('button', { name: 'More send options' }).click()
  await page.getByRole('menuitem', { name: /Ask a side question/ }).click()
  expect((await request).postDataJSON()).toMatchObject({ sessionId: 'branch', content: 'What failed?', mode: 'ask' })
  await composer.fill('Next step')
  const response = page.waitForResponse('**/api/chat')
  accept()
  await response
  await page.getByRole('button', { name: 'Close side question' }).click()
  await expect(composer).toHaveText('Next step')
  await expect(page.getByText('Parent received message')).toHaveCount(0)
})

test('a gateway without isolation leaves the draft intact and sends nothing', async ({ page }) => {
  const posts: string[] = []
  await page.route('**/api/**', route => {
    const url = new URL(route.request().url())
    if (route.request().method() === 'POST' && url.pathname !== '/api/auth/refresh') posts.push(url.pathname)
    return route.fulfill({ json: {} })
  })
  await page.route('**/api/sessions/sample/fork?kind=side', route => route.fulfill({ json: {
    id: 'legacy', metadata: JSON.stringify({ branch: { kind: 'question', parentSessionId: 'sample' } }),
  } }))
  await page.goto('/src/e2e-fixtures/run-review.html')
  const composer = page.locator('[contenteditable=true]').first()
  await composer.fill('/btw Is this safe?')
  await composer.press('Enter')
  await expect(page.getByRole('alert')).toContainText('Could not open this question')
  await page.keyboard.press('Escape')
  await expect(composer).toHaveText('/btw Is this safe?')
  await expect(page.getByText('Parent received message')).toHaveCount(0)
  expect(posts).toEqual([])
})

test('assessment export uses redacted evidence and verifies offline', async ({ page }) => {
  const evidence = [{ id: 'sample', summary: 'Expiry date recorded', target: 'asset-1' }]
  const report = { format: 'jait-security-report-v1', redacted: true, run: { id: 'r', evidence },
    findings: [{ id: 'one', evidenceIds: ['sample'] }] }
  await page.route('**/api/**', route => route.fulfill({ json: [] }))
  await page.route('**/api/security/workbench', route => route.fulfill({ json: {
    runs: [{ id: 'r', input: { profile: 'tls' }, status: 'completed', findingIds: ['one'],
      scope: { expiresAt: '2025-01-02' }, coverageGaps: [], startedAt: '2025-01-01',
      evidence: [{ ...evidence[0], target: 'private.example.test' }] }], findings: [],
  } }))
  await page.route('**/api/security/checks/r/report', route => route.fulfill({ json: report }))
  await page.goto('/src/e2e-fixtures/run-review.html?assessment')
  const download = page.waitForEvent('download')
  await page.getByRole('button', { name: 'Export with manifest' }).click()
  const file = path.resolve(__dirname, '../../.jait/artifacts/review-assessment.json')
  await (await download).saveAs(file)
  const { readFile } = await import('node:fs/promises')
  const bundle = JSON.parse(await readFile(file, 'utf8'))
  expect(bundle.entries).toEqual([report, ...evidence])
  await page.context().setOffline(true)
  const picker = page.getByLabel('Choose report to verify')
  await picker.setInputFiles(file)
  await expect(page.getByText(/Consistent with manifest/)).toBeVisible()
  bundle.entries[1].summary = 'Changed'
  await picker.setInputFiles({ name: 'altered.json', mimeType: 'application/json', buffer: Buffer.from(JSON.stringify(bundle)) })
  await expect(page.getByText(/Verification failed/)).toBeVisible()
})

test('changed evidence prompts a fresh decision', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 520 })
  let reviewRequired = true
  await page.route('**/api/**', route => route.fulfill({ json: [] }))
  await page.route('**/api/security/workbench', route => route.fulfill({ json: {
    runs: [], findings: [{ id: 'one', title: 'Certificate expiry', target: 'example.test', severity: 'medium',
      ruleId: 'expiry', remediation: 'Review the certificate renewal date.', confidence: 'high', disposition: 'accepted-risk',
      evidenceIds: ['sample'], status: 'observed', reviewRequired }],
  } }))
  await page.route('**/api/security/findings/one/decision', route => {
    expect(route.request().postDataJSON().disposition).toBe('accepted-risk')
    reviewRequired = false
    return route.fulfill({ json: {} })
  })
  await page.goto('/src/e2e-fixtures/run-review.html?assessment')
  await page.getByRole('tab', { name: 'Findings (1)' }).click()
  await expect(page.getByText(/Evidence changed/)).toBeVisible()
  await page.screenshot({path: path.resolve(__dirname, '../../.jait/shots/review-assessment.png')})
  await page.getByRole('button', {name:'Accept risk'}).click()
  await expect(page.getByText(/Evidence changed/)).toHaveCount(0)
})
