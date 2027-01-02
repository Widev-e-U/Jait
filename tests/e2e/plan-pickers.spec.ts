import { expect, test } from '@playwright/test'

const templates = [
  { id: 'report', title: 'Research a question and write a sourced report', description: 'Gather sources.',
    parameters: [{ name: 'question', description: 'Research question' }], tasks: [] },
  { id: 'docs', title: 'Update documentation', description: 'Review the guide.',
    parameters: [{ name: 'path', description: 'Guide location' }], tasks: [] },
]
const run = {
  id: 'run-1', planId: 'plan-1', status: 'interrupted', maxWorkers: 1, createdAt: '2026-10-12T10:00:00Z',
  pendingApprovals: [], tasks: [{
    taskId: 'draft', title: 'Write guide', state: 'interrupted', workerLabel: 'none',
    tools: [], dependsOn: [], attemptCount: 1, maxAttempts: 2,
  }],
}

test.use({ viewport: { width: 320, height: 760 }, hasTouch: true })

test('changing a plan template clears its inputs and an empty decision cannot resume work', async ({ page }) => {
  const submitted: unknown[] = []
  await page.route('**/api/**', route => {
    const path = new URL(route.request().url()).pathname
    if (path === '/api/plan-templates') return route.fulfill({ json: { templates } })
    if (path === '/api/plan-runs') return route.fulfill({ json: { runs: [run] } })
    if (path === '/api/plan-runs/run-1') return route.fulfill({ json: { run } })
    if (path === '/api/plan-runs/run-1/resume') {
      submitted.push(route.request().postDataJSON())
      return route.fulfill({ json: { run: { ...run, status: 'passed', tasks: [] } } })
    }
    return route.abort()
  })
  await page.goto('/plan-run-review.html?pickers')
  const template = page.getByRole('combobox', { name: 'Plan template' })
  const question = page.getByRole('textbox', { name: 'question', exact: true })
  await question.fill('How does this work?')
  await template.tap()
  const menu = page.getByRole('listbox')
  await expect(menu).toBeInViewport({ ratio: 1 })
  await page.getByRole('option', { name: 'Update documentation' }).tap()
  await expect(template).toHaveText('Update documentation')
  await expect(question).toHaveCount(0)
  await expect(page.getByRole('textbox', { name: 'path' })).toBeVisible()
  await template.press('Enter')
  await page.getByRole('option', { name: /Research a question/ }).press('Enter')
  await expect(question).toHaveValue('')

  await page.getByRole('button', { name: /Needs decision/ }).tap()
  const decision = page.getByRole('combobox', { name: 'Decision for draft' })
  const note = page.getByRole('textbox', { name: 'Note for draft' })
  const resume = page.getByRole('button', { name: 'Resume run' })
  await note.fill('Checked the existing draft')
  await decision.tap()
  await page.getByRole('option', { name: 'Retry' }).tap()
  await expect(decision).toHaveText('Retry')
  await decision.tap()
  await page.getByRole('option', { name: 'Choose' }).tap()
  await expect(decision).toHaveText('Choose')
  await expect(note).toHaveValue('Checked the existing draft')
  await resume.tap()
  await expect(page.getByText('Choose retry or fail for task draft.')).toBeVisible()
  expect(submitted).toEqual([])
  await decision.tap()
  await page.getByRole('option', { name: 'Fail' }).tap()
  await resume.tap()
  await expect(resume).toHaveCount(0)
  expect(submitted).toEqual([{ decisions: [{ taskId: 'draft', decision: 'fail', note: 'Checked the existing draft' }] }])
})
