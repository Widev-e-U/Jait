import path from 'node:path'
import { expect, test, type Page } from '@playwright/test'

test.use({ viewport: { width: 393, height: 851 }, isMobile: true, hasTouch: true })
const secret = {
  id: 'password', sessionId: 'session', title: 'Administrator password', prompt: 'Password needed to continue.',
  requestedBy: 'jait.terminal', command: 'sudo example-command', rememberable: true, rememberLabel: 'this terminal',
  expiresAt: '2099-01-01', status: 'pending',
}
const login = {
  ...secret, title: 'SSH password', prompt: "alice@example.test's password:",
  requestedBy: 'terminal.run', command: 'ssh alice@example.test', secretType: 'terminal-password',
}
const question = {
  id: 'question', sessionId: 'session', title: 'Choose your preferences', requestedBy: null, attention: 'normal',
  expiresAt: '2099-01-01', status: 'pending', questions: [
    { id: 'approach', header: 'Approach', question: 'How should I continue?', options: [
      { label: 'Focused change', description: 'Keep the changes small and easy to review.', recommended: true },
      { label: 'Broader cleanup', description: 'Include nearby improvements.' },
    ] },
    { id: 'timing', header: 'Timing', question: 'Choose the times that work.', multiSelect: true,
      options: [{ label: 'Morning' }, { label: 'Evening' }], allowFreeformInput: false },
  ],
}
async function openPrompt<T extends { id: string; sessionId: string; title: string }>(
  page: Page, mode: 'secret' | 'question', override?: T,
) {
  const request = override ?? (mode === 'secret' ? secret : question)
  const submissions: unknown[] = []
  await page.routeWebSocket(/.*/, () => {})
  await page.route('**/api/secrets/requests**', async route => {
    if (route.request().method() === 'POST') submissions.push(route.request().postDataJSON())
    await route.fulfill({ json: { requests: mode === 'secret' && route.request().method() === 'GET' ? [request] : [] } })
  })
  await page.route('**/api/user-questions/requests**', async route => {
    if (route.request().method() === 'POST') submissions.push(route.request().postDataJSON())
    await route.fulfill({ json: { requests: mode === 'question' && route.request().method() === 'GET' ? [request] : [] } })
  })
  await page.goto(`/@fs${path.resolve(process.cwd(), 'fixtures/composer-prompts.html')}`)
  return submissions
}

test('terminal passwords appear above the composer and remain private', async ({ page }) => {
  const submissions = await openPrompt(page, 'secret')
  const card = page.getByTestId('inline-secret-prompt')
  await expect(card).toBeVisible()
  const cardBox = await card.boundingBox()
  const composerBox = await page.getByTestId('composer').boundingBox()
  expect(cardBox!.y + cardBox!.height).toBeLessThan(composerBox!.y)
  await expect(page.getByRole('textbox', { name: 'Secret' })).toHaveAttribute('type', 'password')
  await expect(page.getByRole('button', { name: 'Submit', exact: true })).toBeDisabled()
  // Mobile arrival must not focus the input and raise the keyboard.
  await expect(page.getByRole('textbox', { name: 'Secret' })).not.toBeFocused()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/secret-mobile.png') })
  await page.getByRole('textbox', { name: 'Secret' }).fill('test-secret')
  await page.getByRole('button', { name: 'Show password' }).click()
  await expect(page.getByRole('textbox', { name: 'Secret' })).toHaveAttribute('type', 'text')
  await page.getByRole('button', { name: 'Hide password' }).click()
  await page.getByRole('checkbox').check()
  await page.getByRole('textbox', { name: 'Secret' }).press('Enter')
  await expect(card).toHaveCount(0)
  expect(submissions).toEqual([{ value: 'test-secret', remember: true }])
})

test('a rejected SSH password opens a fresh private form for the same command', async ({ page }) => {
  const submissions = await openPrompt(page, 'secret', login)
  const card = page.getByTestId('inline-secret-prompt')
  const field = card.getByLabel('Secret', { exact: true })
  const original = await field.evaluateHandle(element => element)
  await expect(card.getByRole('checkbox', { name: 'Remember password if this command succeeds' })).toBeVisible()
  await expect(card.getByRole('checkbox')).not.toBeChecked()
  await field.fill('sample-typo')
  await card.getByRole('button', { name: 'Show password' }).click()
  await card.getByRole('checkbox').check()

  // Simulate the gateway events arriving together, before the first POST completes.
  await page.route('**/api/secrets/requests/password/submit', async route => {
    submissions.push(route.request().postDataJSON())
    await page.evaluate(async request => {
      const eventsPath = '/src/lib/gateway-events.ts'
      const { publishGatewayEvent } = await import(eventsPath)
      publishGatewayEvent('secret.resolved', { id: request.id, status: 'submitted' })
      publishGatewayEvent('secret.requested', { ...request, id: 'retry', title: 'SSH password · Try again' })
    }, login)
    await route.fulfill({ json: { ok: true } })
  })
  await card.getByRole('button', { name: 'Submit' }).click()
  await expect(card.getByRole('heading', { name: 'SSH password · Try again' })).toBeVisible()
  await expect(field).toHaveValue('')
  await expect(field).toHaveAttribute('type', 'password')
  await expect(card.getByRole('checkbox')).not.toBeChecked()
  await expect(card.getByRole('button', { name: 'Use saved password' })).toHaveCount(0)
  await expect(card.getByRole('button', { name: 'Submit' })).toBeDisabled()
  expect(await original.evaluate(element => element.isConnected)).toBe(false)
  await card.getByText('View command').click()
  await expect(card.getByText(login.command, { exact: true })).toBeVisible()
  await card.getByText('View command').click()
  await card.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/terminal-password-retry.png') })
  await field.fill('sample-correction')
  await field.press('Enter')
  await expect(card).toHaveCount(0)
  expect(submissions).toEqual([
    { value: 'sample-typo', remember: true },
    { value: 'sample-correction', remember: false },
  ])
})

test('reusing a saved terminal password requires a click and sends no value', async ({ page }) => {
  const savedLogin = { ...login, savedSecretId: 'stored-id' }
  const submissions = await openPrompt(page, 'secret', savedLogin)
  const card = page.getByTestId('inline-secret-prompt')
  await expect(card.getByLabel('Secret', { exact: true })).toHaveValue('')
  await expect(card.getByRole('checkbox')).not.toBeChecked()
  expect(submissions).toEqual([])
  await card.getByRole('button', { name: 'Use saved password' }).click()
  await expect(card).toHaveCount(0)
  expect(submissions).toEqual([{ useSaved: true }])
})

test.describe('private requests on desktop', () => {
  test.use({ viewport: { width: 1280, height: 800 }, isMobile: false, hasTouch: false })

  test('a retry in another chat stays private when the owner opens that chat', async ({ page }) => {
    const retry = { ...login, id: 'retry', sessionId: 'another-chat', title: 'SSH password · Try again' }
    const submissions = await openPrompt(page, 'secret', retry)
    const notification = page.getByTestId('background-secret-prompt')
    const inline = page.getByTestId('inline-secret-prompt')
    await expect(notification.getByText(retry.title)).toBeVisible()
    await expect(inline).toHaveCount(0)
    const field = notification.getByLabel('Secret', { exact: true })
    await expect(field).not.toBeFocused()
    await field.fill('sample-draft')
    await notification.getByRole('checkbox').check()
    await notification.getByRole('button', { name: 'Open chat' }).click()
    await expect(notification).toHaveCount(0)
    await expect(inline.getByRole('heading', { name: retry.title })).toBeVisible()
    const active = inline.getByLabel('Secret', { exact: true })
    await expect(active).toHaveValue('')
    await expect(active).toHaveAttribute('type', 'password')
    await expect(inline.getByRole('checkbox')).not.toBeChecked()
    expect(submissions).toEqual([])
    await active.fill('sample-correction')
    await active.press('Enter')
    await expect(inline).toHaveCount(0)
    expect(submissions).toEqual([{ value: 'sample-correction', remember: false }])
  })
})

test('compact questions preserve answers across steps and support custom text', async ({ page }) => {
  const submissions = await openPrompt(page, 'question')
  await expect(page.getByTestId('inline-user-question-prompt')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Next', exact: true })).toBeDisabled()
  await expect(page.getByRole('textbox')).toHaveCount(0)
  await page.getByText('Focused change', { exact: true }).click()
  await expect(page.getByRole('radio').first()).toBeChecked()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/question-mobile.png') })
  await page.getByRole('button', { name: 'Write another answer' }).click()
  await page.getByRole('textbox', { name: 'Answer: Approach' }).fill('Include the related regression test.')
  const header = page.getByRole('button', { name: 'Choose your preferences', exact: true })
  const expandedHeight = (await page.getByTestId('inline-user-question-prompt').boundingBox())!.height
  await header.click()
  await expect(header).toHaveAttribute('aria-expanded', 'false')
  await expect(page.getByRole('textbox', { name: 'Answer: Approach' })).toBeHidden()
  expect((await page.getByTestId('inline-user-question-prompt').boundingBox())!.height).toBeLessThan(expandedHeight)
  expect(submissions).toEqual([])
  await header.click()
  await expect(page.getByRole('textbox', { name: 'Answer: Approach' })).toHaveValue('Include the related regression test.')
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Submit', exact: true })).toBeDisabled()
  await page.getByRole('checkbox', { name: 'Morning' }).check()
  await page.getByRole('checkbox', { name: 'Evening' }).check()
  await page.getByRole('button', { name: 'Back', exact: true }).click()
  await expect(page.getByRole('textbox', { name: 'Answer: Approach' })).toHaveValue('Include the related regression test.')
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await page.getByRole('button', { name: 'Submit', exact: true }).click()
  await expect(page.getByTestId('inline-user-question-prompt')).toHaveCount(0)
  expect(submissions).toEqual([{ answers: {
    approach: { selected: ['Focused change'], freeText: 'Include the related regression test.', skipped: false },
    timing: { selected: ['Morning', 'Evening'], freeText: null, skipped: false },
  } }])
})

test('Enter advances and submits a custom answer after clearing a preset choice', async ({ page }) => {
  const submissions = await openPrompt(page, 'question', {
    ...question,
    questions: [question.questions[0], { id: 'notes', header: 'Notes', question: 'Anything else?' }],
  })
  await page.getByRole('radio').first().check()
  await page.getByRole('button', { name: 'Write another answer' }).click()
  const approach = page.getByRole('textbox', { name: 'Answer: Approach' })
  await approach.fill('Use the regression test.')
  await page.getByRole('button', { name: 'Clear selection' }).click()
  await expect(page.getByRole('radio').first()).not.toBeChecked()
  await expect(approach).toHaveValue('Use the regression test.')
  await approach.press('Enter')

  const notes = page.getByRole('textbox', { name: 'Answer: Notes' })
  await notes.press('Enter')
  expect(submissions).toEqual([])
  await notes.fill('First line')
  await notes.press('Shift+Enter')
  await notes.press('x')
  await expect(notes).toHaveValue('First line\nx')
  await notes.press('Enter')
  await expect(page.getByTestId('inline-user-question-prompt')).toHaveCount(0)
  expect(submissions).toEqual([{ answers: {
    approach: { selected: [], freeText: 'Use the regression test.', skipped: false },
    notes: { selected: [], freeText: 'First line\nx', skipped: false },
  } }])
})

test('prompt cards do not nest a second frame inside the composer shell', async ({ page }) => {
  await openPrompt(page, 'question')
  const card = page.getByTestId('inline-user-question-prompt')
  await expect(card).toBeVisible()
  const frames = await card.evaluate(el => {
    const own = getComputedStyle(el)
    const shell = el.closest('.rounded-2xl')
    const shellStyle = shell ? getComputedStyle(shell) : null
    return {
      cardBorder: [own.borderTopWidth, own.borderRightWidth, own.borderBottomWidth, own.borderLeftWidth].join('/'),
      cardRadius: own.borderTopLeftRadius,
      shellBorder: shellStyle?.borderTopWidth ?? 'missing',
      shellRadius: shellStyle?.borderTopLeftRadius ?? 'missing',
    }
  })
  // The composer shell owns the one visible frame…
  expect(frames.shellBorder).toBe('1px')
  expect(frames.shellRadius).toBe('16px')
  // …so the prompt card must stay square and frameless, otherwise the two nest into a double border.
  expect(frames.cardBorder).toBe('0px/0px/0px/0px')
  expect(frames.cardRadius).toBe('0px')
})

test('a long question scrolls independently while actions remain visible', async ({ page }) => {
  await openPrompt(page, 'question', { ...question, questions: [{ ...question.questions[0], options: Array.from({ length: 30 }, (_, i) => ({ label: `Choice ${i}`, description: 'Description' })) }] })
  const card = page.getByTestId('inline-user-question-prompt')
  await expect(card).toBeVisible()
  const submit = page.getByRole('button', { name: 'Submit', exact: true })
  await expect(submit).toBeInViewport()
  await page.getByRole('radio').last().check()
  await expect(submit).toBeEnabled()
  await expect(submit).toBeInViewport()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
})

test('an ordinary background chat presents its questions through the Android modal and submits the answers once', async ({ page }) => {
  const answers = {
    approach: { selected: ['Focused change'], freeText: null, skipped: false },
    timing: { selected: ['Morning'], freeText: null, skipped: false },
  }
  await page.addInitScript((answers) => {
    Object.assign(window, { Capacitor: { Plugins: { AgentOverlay: {
      async present({ request }: { request: unknown }) {
        sessionStorage.setItem('presentedQuestion', JSON.stringify(request))
        return { answers }
      },
    } } } })
  }, answers)
  const submissions = await openPrompt(page, 'question', { ...question, sessionId: 'other-chat' })
  await expect.poll(() => submissions).toEqual([{ answers }])
  const presented = await page.evaluate(() => JSON.parse(sessionStorage.getItem('presentedQuestion') || 'null'))
  expect(presented).toEqual({ id: question.id, title: question.title, attention: question.attention, questions: question.questions })
})

test('opening a question image does not select or submit an answer', async ({ page }) => {
  await page.route('**/api/browser/screenshot?**', route => {
    expect(new URL(route.request().url()).searchParams.get('sessionId')).toBe('session')
    return route.fulfill({ contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="120" height="64"/>' })
  })
  const submissions = await openPrompt(page, 'question', {
    ...question, questions: [{ ...question.questions[0], options: [
      { label: 'Option A', description: '![Draft](.jait/shots/draft.png)' },
      { label: 'Option B', description: 'Use the other draft' },
    ] }],
  })
  const trigger = page.getByRole('button', { name: 'Expand image Draft' })
  await trigger.tap()
  const dialog = page.getByRole('dialog', { name: 'Draft' })
  await expect(dialog).toBeVisible()
  await dialog.getByRole('button', { name: 'Close' }).tap()
  await expect(trigger).toBeFocused()
  await expect(page.getByRole('radio').first()).not.toBeChecked()
  expect(submissions).toEqual([])
})
