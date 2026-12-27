import path from 'node:path'
import { expect, test } from '@playwright/test'

for (const width of [320, 390, 1280]) {
  test(`file change review follows the chat runtime mode at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 850 })
    await page.goto('/src/e2e-fixtures/queue-edit-workspace.html?file-review')
    const dock = page.locator('[data-chat-composer-dock]')
    const review = dock.getByRole('button', { name: /Files changed/ })
    const keep = dock.getByRole('button', { name: 'Keep all', exact: true })
    const undo = dock.getByRole('button', { name: 'Undo all', exact: true })
    await expect(review).toBeVisible()
    await expect(keep).toBeVisible()
    await expect(undo).toBeVisible()
    if (width === 1280) {
      await dock.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/file-review-supervised.png') })
    }

    await dock.getByRole('button', { name: 'Runtime: Supervised' }).click()
    await page.getByRole('menuitem', { name: /Full access/ }).click()
    await expect(review).toHaveCount(0)
    await expect(keep).toHaveCount(0)
    await expect(undo).toHaveCount(0)
    await expect(dock.getByRole('textbox')).toBeVisible()
    if (width === 1280) {
      await dock.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/file-review-full-access.png') })
    }

    await dock.getByRole('button', { name: 'Runtime: Full access' }).click()
    await page.getByRole('menuitem', { name: /Supervised/ }).click()
    await expect(review).toBeVisible()
    await expect(keep).toBeVisible()
    await expect(undo).toBeVisible()
  })
}

for (const width of [320, 390, 1280]) {
  test(`queued editing expands the card and restores the draft at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 850 })
    await page.route('**/api/**', route => route.fulfill({ json: { providers: [], models: [], skills: [], agents: [], projects: [], sessions: [] } }))
    await page.goto('/src/e2e-fixtures/queue-edit-workspace.html?long=1')
    await expect(page.getByRole('textbox')).toHaveText('Keep my unsent draft')
    const row = page.locator('[data-queue-id="queued-1"]')
    const edit = row.getByRole('button', { name: 'Edit message', exact: true })
    const scroll = page.locator('[data-conversation-scroll]')
    await scroll.evaluate(element => { element.scrollTop = element.scrollHeight })
    const before = await row.boundingBox()
    await edit.click()
    const editor = page.locator('[data-queue-editor]')
    await expect(editor.getByRole('textbox')).toBeVisible()
    await expect(page.getByRole('textbox')).toHaveCount(width < 768 ? 1 : 2)
    await expect(row.locator('[data-queue-editor]')).toBeVisible()
    await expect(editor.getByRole('textbox')).toBeFocused()
    await expect.poll(async () => {
      const editorBox = await editor.boundingBox()
      const scrollBox = await scroll.boundingBox()
      return editorBox!.y + editorBox!.height - (scrollBox!.y + scrollBox!.height)
    }).toBeLessThanOrEqual(1)
    if (width >= 768) await expect.poll(async () => (await row.boundingBox())!.y).toBeLessThan(before!.y - 10)
    if (width < 768) await expect(page.getByTestId('normal-composer-controls')).toHaveCount(0)
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/', `queue-edit-workspace-${width}.png`) })
    await editor.getByRole('button', { name: 'Cancel editing message' }).click()
    await expect(editor).toHaveCount(0)
    await expect(page.getByRole('textbox')).toHaveText('Keep my unsent draft')
    await edit.click()
    await editor.getByRole('textbox').fill('Changed queued message')
    await editor.getByRole('button', { name: 'Save changes', exact: true }).click()
    await expect(editor).toHaveCount(0)
    await expect(row).toContainText('Changed queued message')
    await expect(page.getByRole('textbox')).toHaveText('Keep my unsent draft')
    await edit.click()
    await page.getByRole('button', { name: 'Remove queued item externally' }).click()
    await expect(editor).toHaveCount(0)
    await expect(page.getByRole('textbox')).toHaveText('Keep my unsent draft')
  })
}


for (const retryMode of ['inline', 'footer']) {
  test(`provider 502 ${retryMode} error offers one retry and restores it after failure`, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 850 })
    await page.route('**/api/**', route => route.fulfill({ json: { providers: [], models: [], skills: [], agents: [], projects: [], sessions: [] } }))
    await page.goto(`/src/e2e-fixtures/queue-edit-workspace.html?retry=${retryMode}`)
    const retry = page.getByRole('button', { name: 'Retry', exact: true })
    await expect(retry).toHaveCount(1)
    await expect(retry).toBeEnabled()
    await retry.click()
    const calls = page.getByTestId('retry-calls')
    await expect(calls).toContainText('fixture-token')
    await expect(calls).toContainText('queue-edit-fixture')
    await expect.poll(async () => JSON.parse(await calls.innerText()).length).toBe(1)
    if (retryMode === 'inline') await expect(retry).toBeDisabled()
    else await expect(retry).toHaveCount(0)
    await page.getByRole('button', { name: 'Fail retry', exact: true }).click()
    await expect(retry).toBeEnabled()
    await retry.click()
    await expect.poll(async () => JSON.parse(await calls.innerText()).length).toBe(2)
    await page.getByRole('button', { name: 'Complete retry', exact: true }).click()
    await expect(page.getByText('Continued successfully', { exact: true })).toBeVisible()
    await expect(retry).toHaveCount(0)
    await expect(page.getByRole('textbox')).toHaveText('Keep my unsent draft')
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/', `provider-error-retry-${retryMode}.png`) })
  })
}

test('queued editor can add and reopen a workspace file reference', async ({ page }) => {
  await page.goto('/src/e2e-fixtures/queue-edit-workspace.html')
  const edit = page.locator('[data-queue-id="queued-1"]').getByRole('button', { name: 'Edit message', exact: true })
  await edit.click()
  const editor = page.locator('[data-queue-editor]')
  const textbox = editor.getByRole('textbox')
  await textbox.press('End')
  await page.keyboard.type(' @queue-example')
  await expect(page.getByRole('option', { name: /queue-example\.ts/ })).toBeVisible()
  await textbox.press('Enter')
  const reference = textbox.locator('[data-segment-type="file"][data-file-path="src/queue-example.ts"]')
  await expect(reference).toHaveCount(1)
  await editor.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(editor).toHaveCount(0)
  await edit.click()
  await expect(reference).toHaveCount(1)
  await expect(page.getByRole('textbox').filter({ hasText: 'Keep my unsent draft' })).toBeVisible()
})


test('the workspace message rail jumps to prompts, notices, and errors in virtualized history', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 850 })
  await page.goto('/src/e2e-fixtures/queue-edit-workspace.html?message-rail')
  const rail = page.getByRole('navigation', { name: 'Chat message navigation' })
  const transcript = page.locator('[data-conversation-scroll]')
  await expect(rail.getByRole('button')).toHaveCount(4)
  const firstPrompt = transcript.getByText('Review the deployment logs', { exact: true })
  await expect(firstPrompt).toHaveCount(0)

  const errorMarker = rail.getByRole('button', { name: 'Error: The provider lost its connection' })
  await errorMarker.click()
  await expect(transcript.locator('[data-chat-message-error]')).toBeInViewport({ ratio: 1 })
  await page.mouse.move(10, 10)
  await errorMarker.hover()
  await expect(page.getByRole('tooltip')).toHaveText('Error: The provider lost its connection')
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-message-rail-workspace.png') })

  await rail.getByRole('button', { name: 'System notice: Background log collection completed' }).click()
  await expect(transcript.getByText('Background log collection completed', { exact: true })).toBeInViewport({ ratio: 1 })
  await rail.getByRole('button', { name: 'Message 1: Review the deployment logs' }).click()
  await expect(firstPrompt).toBeInViewport({ ratio: 1 })
  await rail.getByRole('button', { name: 'Message 2: Summarize what happened' }).press('Enter')
  await expect(transcript.getByText('Summarize what happened', { exact: true })).toBeInViewport({ ratio: 1 })
})

test('the message rail opens unloaded prompts and fills the transcript while scrolling down', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 850 })
  const prompts = new Map([
    [0, 'Review the deployment logs'],
    [18, 'Check the database migration'],
    [50, 'Identify the slowest requests'],
    [75, 'Compare with the previous release'],
    [100, 'Verify the rollback plan'],
    [120, 'Summarize the deployment'],
  ])
  const messages = Array.from({ length: 122 }, (_, index) => ({
    id: `sample-chat-${index}`,
    role: prompts.has(index) ? 'user' : 'assistant',
    content: prompts.get(index) ?? (index === 121
      ? 'The deployment completed successfully.'
      : `Deployment observation ${index}`),
  }))
  const pageStarts: number[] = []
  await page.route(/\/api\/sessions\/sample-chat\/messages\?/, async route => {
    const params = new URL(route.request().url()).searchParams
    if (params.get('view') === 'prompt-index') {
      await route.fulfill({ json: { prompts: [...prompts].map(([index, preview]) => ({ id: messages[index].id, index, preview })) } })
      return
    }
    const start = Number(params.get('start'))
    const end = Math.min(start + Number(params.get('limit')), messages.length)
    pageStarts.push(start)
    await route.fulfill({ json: { start, end, total: messages.length, messages: messages.slice(start, end) } })
  })

  await page.goto('/src/e2e-fixtures/queue-edit-workspace.html?paged-history')
  const rail = page.getByRole('navigation', { name: 'Chat message navigation' })
  const transcript = page.locator('[data-conversation-scroll]')
  const firstLine = rail.getByRole('button', { name: 'Message 1: Review the deployment logs' })
  const firstPrompt = transcript.getByText('Review the deployment logs', { exact: true })
  await expect(rail.getByRole('button')).toHaveCount(prompts.size)
  await expect(firstPrompt).toHaveCount(0)
  expect(pageStarts).toEqual([])
  await firstLine.click()
  await expect(firstPrompt).toBeInViewport({ ratio: 1 })
  expect(pageStarts).toEqual([0])
  await rail.getByRole('button', { name: 'Message 3: Identify the slowest requests' }).hover()
  await expect(page.getByRole('tooltip')).toHaveText('Identify the slowest requests')
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-rail-unloaded-history.png') })

  const scrollDown = () => transcript.evaluate(element => { element.scrollTop = element.scrollHeight })
  for (const start of [30, 60, 90]) {
    await scrollDown()
    await expect.poll(() => pageStarts.includes(start)).toBe(true)
    // The following page must have grown the scroll range while preserving the old position.
    await expect.poll(() => transcript.evaluate(element => element.scrollHeight - element.scrollTop - element.clientHeight)).toBeGreaterThan(200)
  }
  await scrollDown()
  await expect.poll(() => pageStarts).toEqual([0, 30, 60, 90, 120])
  await expect(rail.getByRole('button')).toHaveCount(prompts.size)
  await scrollDown()
  await expect(transcript.getByText('The deployment completed successfully.')).toBeInViewport()

  await rail.getByRole('button', { name: 'Message 1: Review the deployment logs' }).click()
  await expect(firstPrompt).toBeInViewport({ ratio: 1 })
})


test('loads a saved tool result on demand and retries in the transcript', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  let requests = 0
  let releaseFailure = () => {}
  const pendingFailure = new Promise<void>(resolve => { releaseFailure = resolve })
  const output = 'Release report output: all verification checks passed.'
  await page.route('**/api/sessions/queue-edit-fixture/messages/report-message/tool-call?callId=read-report', async route => {
    if (++requests === 1) {
      await pendingFailure
      await route.fulfill({ status: 503 })
    } else {
      await route.fulfill({ json: { message: output } })
    }
  })

  await page.goto('/src/e2e-fixtures/queue-edit-workspace.html?deferred-tool')
  const tool = page.getByRole('button', { name: /Read:.*report\.txt/ })
  await expect(tool).toHaveAttribute('aria-expanded', 'false')
  expect(requests).toBe(0)
  await tool.press('Enter')
  await expect(page.getByRole('status').filter({ hasText: 'Loading tool output' })).toBeVisible()
  releaseFailure()
  await expect(page.getByRole('alert').filter({ hasText: 'Could not load tool output' })).toBeVisible()
  await page.getByRole('button', { name: 'Retry', exact: true }).press('Enter')
  await expect(page.getByText(output)).toBeVisible()
  await tool.press('Enter')
  await expect(page.getByText(output)).toBeHidden()
  await tool.press('Enter')
  await expect(page.getByText(output)).toBeVisible()
  expect(requests).toBe(2)
})
