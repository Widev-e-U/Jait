import { expect, test } from '@playwright/test'

test('refreshing projects does not restore the originally linked chat after selection', async ({ page }) => {
  await page.goto('/src/e2e-fixtures/index.html?projectId=project&sessionId=loop')
  await page.evaluate(() => import('/src/e2e-fixtures/project-selection-refresh.tsx'))
  const selection = page.getByTestId('selection')
  await expect(selection).toHaveText('loop')
  await page.getByRole('button', { name: 'Select other' }).click()
  await expect(selection).toHaveText('other')
  await page.getByRole('button', { name: 'Refresh projects' }).click()
  await expect(page.getByTestId('refreshes')).toHaveText('1')
  await expect(selection).toHaveText('other')
})

test('reloading a linked project chat restores the chat selected in that tab', async ({ page }) => {
  await page.goto('/src/e2e-fixtures/index.html?projectId=project&sessionId=loop')
  await page.evaluate(() => import('/src/e2e-fixtures/project-selection-refresh.tsx'))
  const selection = page.getByTestId('selection')
  await expect(selection).toHaveText('loop')
  await page.getByRole('button', { name: 'Select other' }).click()
  await expect(selection).toHaveText('other')

  await page.reload()
  await page.evaluate(() => import('/src/e2e-fixtures/project-selection-refresh.tsx'))
  await expect(selection).toHaveText('other')
})

test('reloading an unlinked chat keeps this tab’s selection after another tab switches', async ({ page, context }) => {
  const fixture = '/src/e2e-fixtures/index.html'
  await page.goto(fixture)
  await page.evaluate(() => import('/src/e2e-fixtures/project-selection-refresh.tsx'))
  const selection = page.getByTestId('selection')
  await expect(selection).toHaveText('loop')
  await page.getByRole('button', { name: 'Select other' }).click()
  await expect(selection).toHaveText('other')

  const secondTab = await context.newPage()
  await secondTab.goto(fixture)
  await secondTab.evaluate(() => import('/src/e2e-fixtures/project-selection-refresh.tsx'))
  await expect(secondTab.getByTestId('selection')).toHaveText('other')
  await secondTab.getByRole('button', { name: 'Select loop' }).click()
  await expect(secondTab.getByTestId('selection')).toHaveText('loop')

  await page.reload()
  await page.evaluate(() => import('/src/e2e-fixtures/project-selection-refresh.tsx'))
  await expect(selection).toHaveText('other')
})

test('opening an explicit chat link takes priority over the previously selected chat in the tab', async ({ page }) => {
  const fixture = '/src/e2e-fixtures/index.html'
  await page.goto(fixture)
  await page.evaluate(() => import('/src/e2e-fixtures/project-selection-refresh.tsx'))
  const selection = page.getByTestId('selection')
  await expect(selection).toHaveText('loop')
  await page.getByRole('button', { name: 'Select other' }).click()
  await expect(selection).toHaveText('other')

  await page.goto(`${fixture}?projectId=project&sessionId=loop`)
  await page.evaluate(() => import('/src/e2e-fixtures/project-selection-refresh.tsx'))
  await expect(selection).toHaveText('loop')
})
