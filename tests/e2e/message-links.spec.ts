import path from 'node:path'
import { expect, test } from '@playwright/test'

test.use({ screenshot: 'off' })

// Exercise native new-tab behavior without sending a browser to a public site.
test.beforeEach(async ({ context }) => {
  await context.route('https://example.com/**', route => route.fulfill({ contentType: 'text/plain', body: 'Example page' }))
})
for (const width of [1280, 390]) {
  test(`message links navigate without opening bubble actions at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 850 })
    await page.goto('/src/e2e-fixtures/index.html')
    await page.evaluate(() => import('/src/e2e-fixtures/message-links.tsx'))
    let navigationCount = 0
    for (const name of ['Assistant', 'User', 'Response']) {
      const section = page.getByRole('region', { name, exact: true })
      // Sections without headings are addressed by their explicit accessible label.
      await section.getByRole('link', { name: 'Settings', exact: true }).click()
      await expect(page.getByLabel('Navigation count')).toHaveText(String(++navigationCount))
      await expect(page.getByLabel('Destination')).toHaveText('/settings?q=providers')
      await expect(page.getByLabel('Edited')).toHaveText('false')
      const web = section.getByRole('link', { name: 'Web', exact: true })
      await expect(web).toHaveAttribute('href', 'https://example.com/readme.md')
      const popupEvent = page.waitForEvent('popup')
      await web.click()
      await (await popupEvent).close()
    }
    await page.getByRole('region', { name: 'Assistant', exact: true }).locator('a[href="/home/jakob/jait/README.md:3"]').click()
    await expect(page.getByLabel('Destination')).toHaveText('/home/jakob/jait/README.md')
    await page.screenshot({ path: path.resolve(__dirname, `../../.jait/shots/message-links-${width}.png`) })

    const projectFile = page.getByRole('region', { name: 'Project file', exact: true })
    await projectFile.getByRole('link', { name: 'Rueckmeldungen.md', exact: true }).click()
    await expect(projectFile.getByRole('heading', { name: 'Rückmeldungen', exact: true })).toBeVisible()
    await expect(page.getByLabel('Destination')).toHaveText('Rueckmeldungen.md')
    if (width === 390) {
      await projectFile.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/relative-chat-file-preview.png') })
    }
  })
}

for (const width of [1280, 390]) {
  test(`Messenger links are clickable for WhatsApp conversation messages at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 850 })
    await page.goto('/src/e2e-fixtures/messenger-tools.html?roomId=%21lab%3Atest&linkTest=1')
    const messages = page.getByRole('log', { name: 'Messages' })
    const guide = messages.getByRole('link', { name: 'Guide', exact: true })
    await expect(guide).toHaveAttribute('href', 'https://example.com/guide')
    await expect(messages.getByRole('link', { name: 'https://example.com/plain', exact: true })).toBeVisible()
    await expect(messages.getByRole('link', { name: 'www.example.com', exact: true })).toHaveAttribute('href', 'http://www.example.com')
    await expect(messages.getByRole('link', { name: 'Settings', exact: true })).toHaveAttribute('href', '/settings?q=providers')
    const popupEvent = page.waitForEvent('popup')
    await guide.click()
    await (await popupEvent).close()
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await page.screenshot({ path: path.resolve(__dirname, `../../.jait/shots/messenger-links-${width}.png`) })
  })
}


test('explicit download links download binary files and show failures', async ({ page }) => {
  const bytes = Buffer.from('%PDF-1.7\n\x00\xff\n%%EOF', 'latin1')
  await page.route('**/api/project/download?**', async route => {
    const file = new URL(route.request().url()).searchParams.get('path')
    if (file === '/project/report #1.pdf') {
      await route.fulfill({ status: 200, contentType: 'application/octet-stream', body: bytes })
    } else {
      await route.fulfill({ status: 404, json: { message: 'Open the project, then retry.' } })
    }
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/message-links.tsx'))
  const downloadEvent = page.waitForEvent('download')
  await page.getByRole('link', { name: 'Download report #1.pdf', exact: true }).click()
  const download = await downloadEvent
  expect(download.suggestedFilename()).toBe('report #1.pdf')
  const output = path.resolve(__dirname, '../../.jait/artifacts/download-tests/report.pdf')
  await download.saveAs(output)
  const { readFile } = await import('node:fs/promises')
  expect(await readFile(output)).toEqual(bytes)
  await page.getByRole('link', { name: 'Download existing.pdf', exact: true }).click()
  await expect(page.getByRole('alert')).toHaveText('Open the project, then retry.')
  await expect(page.getByLabel('Destination')).toHaveText('')
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/file-downloads.png') })
})
