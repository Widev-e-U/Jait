import path from 'node:path'
import { expect, test, type Locator, type Page } from '@playwright/test'

const shots = path.resolve(__dirname, '../../.jait/shots')

async function openFixture(page: Page) {
  await page.setViewportSize({ width: 1100, height: 780 })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/composer-drag-highlight.tsx'))
  await expect(page.getByTestId('fixture-composer-frame').getByRole('textbox')).toBeVisible()
}

function frameHighlight(frame: Locator) {
  return frame.evaluate(element => {
    const style = getComputedStyle(element)
    return {
      borderColor: style.borderTopColor,
      boxShadow: style.boxShadow,
      dragOver: element.querySelector('[data-drag-over]') !== null,
    }
  })
}

// A file drag entering the composer. React reads the same events the browser sends.
async function dragEnterComposer(page: Page) {
  await page.getByTestId('chat-composer').evaluate(composer => {
    const dataTransfer = new DataTransfer()
    dataTransfer.setData('text/jait-file', JSON.stringify({ path: 'apps/web/src/App.tsx', name: 'App.tsx' }))
    dataTransfer.setData('text/plain', 'App.tsx')
    const init = { bubbles: true, cancelable: true, dataTransfer }
    composer.dispatchEvent(new DragEvent('dragenter', init))
    composer.dispatchEvent(new DragEvent('dragover', init))
  })
}

async function dragLeaveComposer(page: Page) {
  await page.getByTestId('chat-composer').evaluate(composer => {
    composer.dispatchEvent(new DragEvent('dragleave', { bubbles: true, cancelable: true, dataTransfer: new DataTransfer() }))
  })
}

test('dragging a file over the composer shows the focus border', async ({ page }) => {
  await openFixture(page)
  const frame = page.getByTestId('fixture-composer-frame')
  const composer = page.getByTestId('chat-composer')

  const resting = await frameHighlight(frame)

  // The reference look: the border the composer shows while it has focus.
  await composer.getByRole('textbox').click()
  await expect.poll(async () => (await frameHighlight(frame)).borderColor).not.toBe(resting.borderColor)
  const focused = await frameHighlight(frame)
  expect(focused.borderColor).not.toBe(resting.borderColor)

  // Drop focus again so the only source of the border is the drag.
  await page.mouse.click(8, 8)
  await expect.poll(async () => (await frameHighlight(frame)).borderColor).toBe(resting.borderColor)

  await dragEnterComposer(page)
  await expect.poll(async () => (await frameHighlight(frame)).dragOver).toBe(true)
  const dragOver = await frameHighlight(frame)
  expect(dragOver.borderColor).toBe(focused.borderColor)
  expect(dragOver.boxShadow).toBe(focused.boxShadow)

  await page.screenshot({ path: path.join(shots, 'composer-drag-over.png') })

  await dragLeaveComposer(page)
  await expect.poll(async () => (await frameHighlight(frame)).dragOver).toBe(false)
  await expect.poll(async () => (await frameHighlight(frame)).borderColor).toBe(resting.borderColor)
})

test('cancelling a drag over the composer clears the border again', async ({ page }) => {
  await openFixture(page)
  const frame = page.getByTestId('fixture-composer-frame')
  const resting = await frameHighlight(frame)

  await dragEnterComposer(page)
  await expect.poll(async () => (await frameHighlight(frame)).dragOver).toBe(true)

  // Escape ends the drag without a dragleave on the composer.
  await page.evaluate(() => window.dispatchEvent(new DragEvent('dragend', { bubbles: true })))
  await expect.poll(async () => (await frameHighlight(frame)).dragOver).toBe(false)
  expect((await frameHighlight(frame)).borderColor).toBe(resting.borderColor)
})
