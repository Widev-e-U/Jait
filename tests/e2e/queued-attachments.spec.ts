import path from 'node:path'
import { expect, test } from '@playwright/test'

for (const width of [390, 1280]) {
  test(`attachment chips fit composer, queue and transcript at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    await page.goto('/src/e2e-fixtures/index.html', { waitUntil: 'domcontentloaded' })
    await page.evaluate(() => import('/src/e2e-fixtures/queued-attachments.tsx'))
    for (const surface of ['composer', 'queue', 'sent']) {
      const scope = page.getByTestId(surface)
      if (surface === 'composer') {
        // Images and files both sit inline in the editor, with no separate attachment bar.
        await expect(scope.getByRole('textbox').getByRole('img', { name: 'photo.png' })).toBeVisible()
        await expect(scope.getByRole('textbox').locator('[data-segment-type="attachment"]')).toHaveCount(1)
        await expect(scope.locator('[data-attachment-list]')).toHaveCount(0)
        await expect(scope.locator('[download]')).toHaveCount(0)
        const trigger = scope.getByRole('button', { name: 'Expand image photo.png' })
        if (width === 390) await trigger.click()
        else await trigger.press('Enter')
        const dialog = page.getByRole('dialog', { name: 'photo.png' })
        await expect(dialog.getByRole('img')).toBeVisible()
        await dialog.getByRole('button', { name: 'Close', exact: true }).click()
        await expect(trigger).toBeFocused()
        await expect(scope.getByRole('textbox')).toContainText('Review the attachments')
        await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/', `composer-inline-attachments-${width}.png`) })
      } else {
        await expect(scope.getByRole('button', { name: surface === 'sent' ? 'View image 1: photo.png' : 'Expand image photo.png' })).toBeVisible()
        await expect(scope.locator('[data-attachment-list]')).toHaveCount(1)
        await expect(scope.locator('[download]')).toHaveCount(1)
      }
    }
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
    const queue = page.getByTestId('queue')
    await queue.getByRole('button', { name: 'Edit message', exact: true }).click()
    const editing = page.locator('[data-queue-editor]')
    const editor = editing.locator('[contenteditable="true"]')
    await editor.evaluate(element => {
      const text = Array.from(element.childNodes).find(node => node.nodeType === Node.TEXT_NODE)!
      const range = document.createRange()
      range.selectNodeContents(text)
      const selection = window.getSelection()!
      selection.removeAllRanges()
      selection.addRange(range)
      ;(element as HTMLElement).focus()
    })
    await page.keyboard.type('Edited queue text')
    await expect(editor.locator('[data-segment-type="attachment"]')).toHaveCount(1)
    await editing.getByRole('button', { name: 'Save changes', exact: true }).click()
    await expect(queue.getByText('Edited queue text', { exact: true })).toBeVisible()
    await queue.getByRole('button', { name: 'Expand image photo.png' }).click()
    await expect(page.getByRole('dialog')).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(page.getByRole('dialog')).toBeHidden()
    await page.getByTestId('composer').getByRole('button', { name: 'Remove photo.png' }).click()
    await expect(page.getByTestId('composer').getByRole('button', { name: 'Expand image photo.png' })).toHaveCount(0)
    await expect(queue.getByRole('button', { name: 'Expand image photo.png' })).toBeVisible()
  })
}
