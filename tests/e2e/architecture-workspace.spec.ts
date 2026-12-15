import { expect, test, type Locator } from '@playwright/test'

const fixtureUrl = '/src/e2e-fixtures/architecture-workspace.html'
const index = {
  status: 'ready',
  graphRagStatus: 'not-prepared',
  sourceRevision: 'c53f7a10',
  stats: { nodeCount: 2, edgeCount: 1 },
}
const nodes = [
  { id: 'api', label: 'API route', type: 'function', degree: 1 },
  { id: 'store', label: 'Store', type: 'class', degree: 1 },
]
const edges = [{ id: 'route-store', source: 'api', target: 'store', confidence: 'EXTRACTED' }]

test.beforeEach(async ({ page }) => {
  await page.route(/\/api\/floorplan\?/, (route) => route.fulfill({ json: { hasMap: true, hasScan: true, hasArchitecture: true } }))
  await page.route('**/api/floorplan/page?*', (route) => route.fulfill({
    contentType: 'text/html',
    body: '<!doctype html><title>Floor plan fixture</title><textarea aria-label="Map notes"></textarea>',
  }))
})

test('enlarges the floor plan without reloading it and restores the pane on Escape', async ({ page }) => {
  await page.goto(fixtureUrl)
  const pane = page.getByRole('region', { name: 'Architecture' })
  const notes = page.frameLocator('iframe').getByRole('textbox', { name: 'Map notes' })
  await notes.fill('Preserve this view')
  const paneWidth = await pane.evaluate((element) => element.clientWidth)
  await pane.getByRole('button', { name: 'Enter Architecture fullscreen' }).click()

  const fullscreen = page.getByRole('dialog', { name: 'Architecture' })
  await expect(fullscreen.getByRole('button', { name: 'Exit Architecture fullscreen' })).toBeFocused()
  await expect.poll(() => fullscreen.evaluate((element) => element.clientWidth)).toBe(page.viewportSize()!.width)
  expect(paneWidth).toBeLessThan(page.viewportSize()!.width)
  await expect(notes).toHaveValue('Preserve this view')

  const options = fullscreen.getByRole('button', { name: 'Floor plan options' })
  await options.click()
  await expect(fullscreen.getByRole('menuitem', { name: 'Reload floor plan' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(fullscreen.getByRole('menu')).toBeHidden()
  await expect(options).toBeFocused()
  await page.keyboard.press('Escape')

  await expect(pane.getByRole('button', { name: 'Enter Architecture fullscreen' })).toBeFocused()
  await expect(notes).toHaveValue('Preserve this view')
  await expect.poll(() => pane.evaluate((element) => element.clientWidth)).toBe(paneWidth)
})

test('keeps graph controls and queries usable in a narrow fullscreen view', async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 680 })
  await page.route(/\/api\/code-graph\?/, (route) => route.fulfill({ json: { index } }))
  await page.route('**/api/code-graph/snapshot?*', (route) => route.fulfill({ json: { snapshot: { index, nodes, edges, truncated: false } } }))
  await page.route('**/api/code-graph/query', (route) => route.fulfill({
    json: { result: { context: 'The API calls Store.', mode: 'structural', nodes, edges } },
  }))
  await page.goto(fixtureUrl)
  await page.getByRole('tab', { name: 'Floor plan' }).focus()
  await page.keyboard.press('ArrowRight')
  await expect(page.getByRole('tab', { name: 'Code graph' })).toBeFocused()
  await expect(page.locator('canvas').first()).toBeVisible()
  await expect(page.getByText(/^(Graphify ready|2 nodes|1 edges|GraphRAG not-prepared|revision c53f7a10)$/)).toHaveCount(0)

  await page.getByRole('button', { name: 'Enter Architecture fullscreen' }).click()
  const fullscreen = page.getByRole('dialog', { name: 'Architecture' })
  const filter = fullscreen.getByRole('textbox', { name: 'Filter code graph' })
  await filter.fill('unknown symbol')
  await expect(fullscreen.getByText('No symbols match the filter.')).toBeVisible()
  await filter.clear()
  await fullscreen.getByRole('button', { name: 'Fit graph to view' }).click()
  await fullscreen.getByRole('button', { name: 'Code graph options' }).click()
  await fullscreen.getByRole('menuitem', { name: 'Query code graph' }).click()
  await expect(fullscreen.getByRole('textbox', { name: 'Graph query' })).toBeFocused()
  await fullscreen.getByRole('button', { name: 'Query mode, Hybrid' }).click()
  await fullscreen.getByRole('menuitemradio', { name: 'Structural' }).click()
  await fullscreen.getByRole('textbox', { name: 'Graph query' }).fill('What does the API call?')
  await fullscreen.getByRole('button', { name: 'Run query' }).click()
  await expect(fullscreen.getByText('The API calls Store.')).toBeVisible()
  await fullscreen.getByRole('button', { name: 'Back to code graph' }).click()
  await expect(fullscreen.getByRole('button', { name: 'Clear query filter' })).toBeVisible()
  await fullscreen.getByRole('button', { name: 'Exit Architecture fullscreen' }).click()
  await expect(page.getByRole('region', { name: 'Architecture' }).locator('canvas').first()).toBeVisible()
})

function graphIsCentered(canvas: Locator) {
  return canvas.evaluate((element: HTMLCanvasElement) => {
    const { width, height } = element
    const data = element.getContext('2d')?.getImageData(0, 0, width, height).data
    if (!data) return false

    let left = width
    let right = 0
    let top = height
    let bottom = 0
    let foundFunction = false
    let foundClass = false
    for (let offset = 0; offset < data.length; offset += 4) {
      const red = data[offset]
      const green = data[offset + 1]
      const blue = data[offset + 2]
      const isFunction = red === 59 && green === 130 && blue === 246
      const isClass = red === 139 && green === 92 && blue === 246
      if (!isFunction && !isClass) continue
      foundFunction ||= isFunction
      foundClass ||= isClass
      const pixel = offset / 4
      const x = pixel % width
      const y = Math.floor(pixel / width)
      left = Math.min(left, x)
      right = Math.max(right, x)
      top = Math.min(top, y)
      bottom = Math.max(bottom, y)
    }

    return foundFunction && foundClass
      && Math.abs(left + right - width) < width * 0.2
      && Math.abs(top + bottom - height) < height * 0.2
      && left > 12 && right < width - 12 && top > 12 && bottom < height - 12
  })
}

async function panGraph(canvas: Locator) {
  const { x, y, height, width } = (await canvas.boundingBox())!
  const mouse = canvas.page().mouse
  await mouse.move(x + 24, y + height - 24)
  await mouse.down()
  await mouse.move(x + width * 0.35, y + height - 100, { steps: 6 })
  await mouse.up()
  await expect.poll(() => graphIsCentered(canvas)).toBe(false)
}

test('fits the visible graph each time the Architecture viewport changes mode', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.route(/\/api\/code-graph\?/, (route) => route.fulfill({ json: { index } }))
  await page.route('**/api/code-graph/snapshot?*', (route) => route.fulfill({ json: { snapshot: { index, nodes, edges, truncated: false } } }))
  await page.goto(fixtureUrl)
  await page.getByRole('tab', { name: 'Code graph' }).click()
  const canvas = page.locator('canvas').first()
  await expect(canvas).toBeVisible()
  const initialWidth = await canvas.evaluate((element) => element.clientWidth)
  await expect.poll(() => graphIsCentered(canvas)).toBe(true)
  await panGraph(canvas)
  await page.getByRole('button', { name: 'Fit graph to view' }).click()
  await expect.poll(() => graphIsCentered(canvas)).toBe(true)
  await panGraph(canvas)

  await page.getByRole('button', { name: 'Enter Architecture fullscreen' }).click()
  await expect.poll(() => canvas.evaluate((element) => element.clientWidth)).toBe(1280)
  await expect.poll(() => graphIsCentered(canvas)).toBe(true)
  await panGraph(canvas)
  await page.setViewportSize({ width: 1320, height: 920 })
  await expect.poll(() => canvas.evaluate((element) => element.clientWidth)).toBe(1320)
  await canvas.evaluate(() => new Promise<number>((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))))
  expect(await graphIsCentered(canvas)).toBe(false)

  await page.getByRole('button', { name: 'Exit Architecture fullscreen' }).click()
  await expect.poll(() => canvas.evaluate((element) => element.clientWidth)).toBe(initialWidth)
  await expect.poll(() => graphIsCentered(canvas)).toBe(true)
})
