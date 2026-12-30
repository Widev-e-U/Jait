import path from 'node:path'
import { expect, test, type Page } from '@playwright/test'
import { loadFrontend } from './helpers/load-frontend'

async function openFixture(page: Page, width = 1280, queue = false) {
  await page.setViewportSize({ width, height: 900 })
  const composer = page.getByTestId('composer').getByRole('textbox')
  await loadFrontend(page, async () => {
    await page.goto(queue ? '/src/e2e-fixtures/index.html?queue=1' : '/src/e2e-fixtures/index.html', { waitUntil: 'domcontentloaded' })
    await page.evaluate(() => import('/src/e2e-fixtures/message-attachment-regressions.tsx'))
  }, composer)
}

for (const action of ['click', 'enter', 'queue'] as const) {
  test(`submitted attachments clear before composer remount (${action})`, async ({ page }) => {
    await openFixture(page, 1280, action === 'queue')
    const composer = page.getByTestId('composer')
    await composer.locator('input[type="file"]').setInputFiles([
      { name: 'upload.txt', mimeType: 'text/plain', buffer: Buffer.from('fixture upload') },
      { name: 'upload.png', mimeType: 'image/png', buffer: Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jF9sAAAAASUVORK5CYII=', 'base64') },
    ])
    await expect(composer.getByRole('button', { name: 'Remove upload.txt' })).toBeVisible()
    await expect(composer.getByRole('textbox').locator('[data-segment-type="attachment"]')).toHaveCount(1)
    await expect(composer.getByRole('textbox').locator('[data-segment-type="image"]')).toHaveCount(1)
    if (action === 'enter') await composer.getByRole('textbox').press('Enter')
    else await composer.getByRole('button', { name: action === 'queue' ? 'Add to queue (Enter)' : 'Send message', exact: true }).click()
    await expect(page.getByTestId('sent').getByText('upload.txt', { exact: true })).toBeVisible()
    await expect(composer.getByRole('textbox').locator('[data-segment-type="attachment"]')).toHaveCount(0)
    await expect(composer.getByRole('textbox').locator('[data-segment-type="image"]')).toHaveCount(0)
    await page.getByRole('button', { name: 'Remount composer' }).click()
    await expect(composer.getByRole('textbox').locator('[data-segment-type="attachment"]')).toHaveCount(0)
    await expect(composer.getByRole('textbox')).toHaveText('')
    await expect(composer.getByRole('button', { name: action === 'queue' ? 'Sending' : 'Send message', exact: true })).toBeDisabled()
  })
}

test('long pasted text becomes an inline composer chip that sends with the message', async ({ page }) => {
  await openFixture(page)
  const composer = page.getByTestId('composer')
  const editor = composer.getByRole('textbox')
  const pasted = Array.from({ length: 12 }, (_, index) => `line ${index + 1}: ${'x'.repeat(1000)}`).join('\n')
  await editor.evaluate((element, text) => {
    const data = new DataTransfer()
    data.setData('text/plain', text)
    element.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
  }, pasted)
  const chip = editor.locator('[data-segment-type="attachment"]')
  await expect(chip).toHaveCount(1)
  await expect(chip).toContainText('Pasted text #1.txt')
  await expect(editor).not.toContainText('line 2:')
  await expect(composer.locator('[data-attachment-list]')).toHaveCount(0)
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/', 'composer-inline-pasted-text.png') })
  await composer.getByRole('button', { name: 'Send message', exact: true }).click()
  await expect(page.getByTestId('sent').getByText('Pasted text #1.txt', { exact: true })).toBeVisible()
  await expect(editor.locator('[data-segment-type="attachment"]')).toHaveCount(0)
})

test('image viewport and portal controls never start message editing', async ({ page }) => {
  await openFixture(page)
  const sent = page.getByTestId('sent')
  await sent.getByRole('button', { name: 'View image 1: first.png' }).first().click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toBeVisible()
  await dialog.getByRole('region', { name: 'Image viewport' }).click()
  await expect(sent.getByRole('button', { name: 'Cancel editing message' })).toHaveCount(0)
  await dialog.getByRole('button', { name: 'Zoom in', exact: true }).click()
  await expect(sent.getByRole('button', { name: 'Cancel editing message' })).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
  await sent.getByText('Before ', { exact: true }).click()
  await expect(sent.getByRole('button', { name: 'Cancel editing message' })).toBeVisible()
})

test.describe('inline image references on touchscreens', () => {
  test.use({ hasTouch: true })

  test('fit the label and still open the image', async ({ page }) => {
    await openFixture(page, 390)
    const sent = page.getByTestId('sent')
    const reference = sent.getByRole('button', { name: 'View image reference 1: first.png', exact: true })
    const label = reference.getByText('[1]', { exact: true })
    await expect(label).toBeVisible()
    const buttonWidth = (await reference.boundingBox())!.width
    const labelWidth = (await label.boundingBox())!.width
    expect(buttonWidth - labelWidth).toBeLessThanOrEqual(8)
    await sent.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/', 'mobile-inline-image-reference.png') })
    await reference.tap()
    await expect(page.getByRole('dialog')).toBeVisible()
  })
})

for (const width of [390, 1280]) {
  test(`user message controls fit the compact bubble at ${width}px`, async ({ page }) => {
    await openFixture(page, width)
    const sent = page.getByTestId('sent')
    const bubble = sent.locator('[data-message-from="user"]').last()
    await bubble.hover()
    const controls = sent.getByRole('button', { name: width < 768 ? 'Message actions' : 'Edit message', exact: true })
    await expect(controls).toBeVisible()
    const bubbleBox = (await bubble.boundingBox())!
    const controlsBox = (await controls.boundingBox())!
    if (width < 768) {
      const textRight = await bubble.evaluate(element => {
        const style = getComputedStyle(element)
        return element.getBoundingClientRect().right - parseFloat(style.borderRightWidth) - parseFloat(style.paddingRight)
      })
      expect(controlsBox.x).toBeGreaterThanOrEqual(textRight)
      expect(bubbleBox.x + bubbleBox.width - controlsBox.x - controlsBox.width).toBeCloseTo(0, 1)
      expect(bubbleBox.y + bubbleBox.height - controlsBox.y - controlsBox.height).toBeCloseTo(2.67, 1)
    } else {
      const textBox = (await sent.getByText('Before ', { exact: true }).boundingBox())!
      expect(controlsBox.y).toBeLessThan(textBox.y + textBox.height)
      expect(controlsBox.y + controlsBox.height).toBeLessThan(bubbleBox.y + bubbleBox.height)
    }
    if (width < 768) {
      await controls.click()
      await page.getByRole('menuitem', { name: 'Edit message', exact: true }).click()
    } else await controls.click()
    await expect(sent.getByRole('button', { name: 'Cancel editing message' })).toBeVisible()
  })

  test(`user image gallery sits above an evenly padded bubble at ${width}px`, async ({ page }) => {
    await openFixture(page, width)
    const sent = page.getByTestId('sent')
    const bubble = sent.locator('[data-message-from="user"]').last()
    const padding = await bubble.evaluate(el => {
      const style = getComputedStyle(el)
      return { top: style.paddingTop, bottom: style.paddingBottom }
    })
    expect(padding.bottom).toBe(padding.top)
    const gallery = sent.locator('[data-user-message-images]')
    await expect(gallery).toBeVisible()
    expect((await gallery.boundingBox())!.y + (await gallery.boundingBox())!.height).toBeLessThanOrEqual((await bubble.boundingBox())!.y)
    await expect(gallery.locator('[data-image-number]')).toHaveText(['[1]', '[2]'])
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/', `user-image-gallery-${width}.png`) })
  })

  test(`queued editing preserves inline image positions and explicit removals at ${width}px`, async ({ page }) => {
    await openFixture(page, width)
    const queue = page.getByTestId('queue')
    await queue.getByRole('button', { name: 'Edit message', exact: true }).click()
    const editing = page.locator('[data-queue-editor]')
    const editor = editing.locator('[contenteditable="true"]')
    await expect(editor).toBeVisible()
    await expect(editor.locator('[data-image-name]')).toHaveText(['first.png', 'second.png'])
    await expect(editor.locator('[data-image-number]')).toHaveCount(0)
    await editor.getByRole('button', { name: 'Remove first.png' }).click()
    await editing.getByRole('button', { name: 'Remove notes.txt' }).click()
    await editor.press('End')
    await page.keyboard.type(' changed')
    await editing.getByRole('button', { name: 'Save changes', exact: true }).click()
    await expect(editor).toHaveCount(0)
    const saved = JSON.parse((await page.getByTestId('queue-state').textContent())!)[0]
    expect(saved.attachments.map((item: { name: string }) => item.name)).toEqual(['second.png'])
    expect(saved.displaySegments.map((item: { type: string }) => item.type)).toEqual(['text', 'image', 'text'])
    expect(saved.displaySegments[2].text).toContain('changed')
    await queue.getByRole('button', { name: 'Edit message', exact: true }).click()
    await expect(editing.locator('[contenteditable="true"] [data-image-name]')).toHaveText(['second.png'])
    await editing.getByRole('button', { name: 'Cancel editing message' }).click()
    await expect(editor).toHaveCount(0)
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/', `queued-message-edit-${width}.png`) })
  })
}

for (const action of ['click', 'enter'] as const) {
  for (const success of [true, false]) {
    test(`sent message draft stays visible while saving (${action}, ${success ? 'success' : 'rejection'})`, async ({ page }) => {
      await openFixture(page)
      const sent = page.getByTestId('sent')
      await sent.getByText('Before ', { exact: true }).click()
      const editor = sent.getByRole('textbox')
      await expect(editor).toBeVisible()
      await editor.press('End')
      await page.keyboard.type(' edited')
      const draft = await editor.textContent()
      if (action === 'enter') await editor.press('Enter')
      else await sent.getByRole('button', { name: 'Send message', exact: true }).click()
      await expect(page.getByRole('button', { name: 'Complete edit' })).toBeVisible()
      // The edit request is held pending: text and attachments must remain on screen.
      await expect(editor).toHaveText(draft!)
      await expect(sent.getByRole('button', { name: 'Remove notes.txt' })).toBeVisible()
      await page.getByRole('button', { name: success ? 'Complete edit' : 'Reject edit' }).click()
      if (success) {
        await expect(editor).toHaveCount(0)
        await expect(sent).toContainText('edited')
      } else {
        await expect(editor).toHaveText(draft!)
        await expect(sent.getByRole('button', { name: 'Send message', exact: true })).toBeEnabled()
      }
    })
  }
}


test('steered messages render saved chat and file references', async ({ page }) => {
  await loadFrontend(page, async () => {
    await page.goto('/src/e2e-fixtures/index.html?steering=1', { waitUntil: 'domcontentloaded' })
    await page.evaluate(() => import('/src/e2e-fixtures/message-attachment-regressions.tsx'))
  }, page.getByTestId('steered'))
  const steer = page.getByTestId('steered')
  await expect(steer.getByText('Steered into running turn')).toBeVisible()
  await expect(steer.getByText('Planning chat', { exact: true })).toBeVisible()
  await expect(steer.getByText('notes.md', { exact: true })).toBeVisible()
  await expect(steer.locator('[data-image-number]')).toHaveText('[1]')
  await expect(steer.getByRole('img', { name: 'first.png' })).toHaveCount(1)
  const preview = steer.getByRole('button', { name: 'Expand image first.png' })
  await expect(preview).toBeEnabled()
  await expect(steer.getByText('second.png', { exact: true })).toBeVisible()
  await expect(steer.getByRole('button', { name: /second.png/ })).toHaveCount(0)
  await preview.click()
  const viewer = page.getByRole('dialog', { name: 'first.png' })
  await expect(viewer.getByRole('img')).toHaveAttribute('src', /^data:image\/png;base64,/)
  await page.keyboard.press('Escape')
  await expect(preview).toBeFocused()
  await steer.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/steered-message-references.png') })
})
