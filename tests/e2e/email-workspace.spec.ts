import path from 'node:path'
import { expect, test } from '@playwright/test'
test.use({ screenshot: 'off' })
const shotsDir = path.resolve(__dirname, '../../.jait/shots')

const pixel = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aPt0AAAAASUVORK5CYII='
const html = `<meta http-equiv="refresh" content="0;url=https://tracker.example.test/redirect"><base href="https://tracker.example.test"><script>parent.emailCompromised=true</script><form action="https://tracker.example.test/form"><input name="password"></form><iframe src="https://tracker.example.test/frame"></iframe><style>@import url('https://tracker.example.test/style');</style><table style="border-collapse:collapse;width:900px;min-width:900px;font-family:Arial"><tr><td>averylongunbrokentextaverylongunbrokentextaverylongunbrokentextaverylongunbrokentext</td></tr><tr><td style="background:#2563eb;color:white;padding:22px"><h1>Welcome aboard</h1></td></tr><tr><td style="padding:20px"><p>This email keeps its <b>formatting</b> inside chat.</p><img alt="Embedded logo" width="40" height="40" src="${pixel}"><img alt="External banner" src="https://tracker.example.test/banner.png"><img alt="Private host" src="http://127.0.0.1:9999/private"><a href="javascript:parent.emailCompromised=true">Unsafe link</a><a href="https://example.com">Read more</a></td></tr></table>`
const message = { id: 'm1', from: 'Team <team@example.test>', to: 'me@example.test', cc: '', subject: 'Welcome aboard', snippet: 'Welcome to the team', date: '2026-10-16T12:00:00Z', unread: false, labels: ['INBOX'], hasAttachments: false, bodyText: 'Welcome aboard', bodyHtml: html }

for (const width of [390, 1280]) {
  test(`email accounts, signatures and safe rendered chat at ${width}px`, async ({ page }) => {
    test.setTimeout(60_000)
    await page.setViewportSize({ width, height: 900 })
    const accounts = [
      { id: 'personal', userId: 'test', provider: 'gmail', email: 'personal@example.test', displayName: 'Personal', status: 'connected', signature: 'Alice\nPersonal signature', signatureEnabled: true, createdAt: '', updatedAt: '' },
      { id: 'work', userId: 'test', provider: 'imap', email: 'work@example.test', displayName: 'Work', status: 'connected', signature: 'Alice\nWork signature', signatureEnabled: true, createdAt: '', updatedAt: '' },
    ]
    let sent: Record<string, unknown> | null = null
    let requestedImages: Record<string, unknown> | null = null
    const externalRequests: string[] = []
    // Chromium emits 'request' even when CSP blocks it before network access.
    // Interception catches actual network attempts and prevents fixture traffic.
    await page.route(/^https?:\/\/(?:tracker\.example\.test|127\.0\.0\.1:9999)(?:\/|$)/, route => {
      externalRequests.push(route.request().url())
      return route.abort()
    })
    await page.addInitScript(({ message }) => {
      localStorage.setItem('jait-gateway-url', window.location.origin)
      ;(window as unknown as { emailFixture: unknown }).emailFixture = message
    }, { message })
    await page.route('**/api/**', async route => {
      const url = new URL(route.request().url())
      const method = route.request().method()
      if (url.pathname === '/api/sessions/fixture-chat/changes/fixture-change') return route.fulfill({ json: { change: { tool: 'settings.update', timestamp: '2026-10-16T12:00:00Z', fields: ['signature'] } } })
      if (url.pathname === '/api/email/accounts' && method === 'GET') return route.fulfill({ json: { accounts } })
      if (url.pathname === '/api/email/config') return route.fulfill({ json: { providers: { gmail: true, outlook: true } } })
      if (url.pathname.startsWith('/api/email/accounts/') && method === 'PATCH') {
        const account = accounts.find(account => account.id === url.pathname.split('/').pop())!
        Object.assign(account, route.request().postDataJSON())
        return route.fulfill({ json: { account } })
      }
      if (url.pathname === '/api/email/folders') return route.fulfill({ json: { folders: [] } })
      if (url.pathname === '/api/email/messages') return route.fulfill({ json: { account: { id: url.searchParams.get('accountId') }, messages: [{ ...message, subject: url.searchParams.get('accountId') === 'work' ? 'Work inbox' : 'Welcome aboard' }] } })
      if (url.pathname === '/api/email/messages/m1') return route.fulfill({ json: { message } })
      if (url.pathname === '/api/email/send') { sent = route.request().postDataJSON(); return route.fulfill({ json: { ok: true, id: 'sent' } }) }
      if (url.pathname === '/api/email/images') { requestedImages = route.request().postDataJSON(); return route.fulfill({ json: { images: { 'https://tracker.example.test/banner.png': pixel } } }) }
      return route.fulfill({ json: { providers: [], models: [], skills: [], user: null } })
    })
    await page.goto('/src/e2e-fixtures/email-workspace.html')
    const welcomeRow = page.getByRole('button', { name: /Welcome aboard/ })
    await expect(welcomeRow.locator('.lucide-mail')).toBeVisible()
    if (width === 390) await page.screenshot({ path: path.join(shotsDir, 'email-inbox-icons.png'), animations: 'disabled' })
    if (width === 390) {
      let releaseMessage = () => {}
      const pendingMessage = new Promise<void>((resolve) => { releaseMessage = resolve })
      await page.route(/\/api\/email\/messages\/m1(?:\?|$)/, async route => {
        await pendingMessage
        await route.fulfill({ json: { message } })
      }, { times: 1 })
      const messageRow = page.getByRole('button', { name: /Welcome aboard/ })
      const pendingResponse = page.waitForResponse(response => new URL(response.url()).pathname === '/api/email/messages/m1')
      await messageRow.click()
      await expect(page.getByText('Loading message…', { exact: true })).toBeVisible()
      const back = page.getByRole('button', { name: 'Back to messages' })
      await back.click()
      await expect(messageRow).toBeVisible()
      releaseMessage()
      await pendingResponse
      await messageRow.click()
      const frame = page.frameLocator('iframe[title="Email content"]')
      await expect(frame.getByRole('heading', { name: 'Welcome aboard' })).toBeVisible()
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
      expect(await frame.locator('html').evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true)
      await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/email-reading-mobile.png'), animations: 'disabled' })
      await back.click()
    }
    await page.getByRole('combobox', { name: 'Email account' }).click()
    await page.getByRole('option', { name: 'work@example.test' }).click()
    await expect(page.getByRole('button', { name: /Work inbox/ })).toBeVisible()
    await page.getByRole('link', { name: 'Email settings', exact: true }).click()
    await expect(page).toHaveURL(/\/settings\?tab=email$/)
    const manager = page.getByRole('region', { name: 'Email accounts & signatures' })
    await expect(manager.getByText('personal@example.test', { exact: true })).toBeVisible()
    const editor = manager.getByRole('region', { name: 'Settings for work@example.test' })
    await editor.getByLabel('Signature for work@example.test').fill('Alice\nUpdated work signature')
    await editor.getByRole('button', { name: 'Save signature' }).click()
    await expect.poll(() => accounts[1].signature).toBe('Alice\nUpdated work signature')
    await expect(manager.getByRole('button', { name: 'Connect Gmail / Google Workspace' })).toBeEnabled()
    await manager.getByRole('button', { name: 'Connect another provider' }).click()
    await expect(manager.getByRole('button', { name: 'Verify and add account' })).toBeVisible()
    await expect(manager.getByText('Automatic setup sends only the email domain', { exact: false })).toBeVisible()
    await page.goto('/src/e2e-fixtures/email-workspace.html?accountId=work')
    await expect(page.getByRole('button', { name: /Work inbox/ })).toBeVisible()
    await page.getByRole('button', { name: 'Compose', exact: true }).click()
    const compose = page.getByRole('dialog', { name: 'New message', exact: true })
    await expect(compose.getByRole('combobox', { name: 'From account' })).toContainText('work@example.test')
    await expect(compose.getByText('Updated work signature', { exact: false })).toBeVisible()
    await compose.getByLabel('To', { exact: true }).fill('recipient@example.test')
    await compose.getByLabel('Subject', { exact: true }).fill('Fixture only')
    await compose.getByLabel('Message body').fill('Draft body')
    await compose.getByLabel('Include account signature').uncheck()
    await compose.getByRole('button', { name: 'Send', exact: true }).click()
    await expect.poll(() => sent).toMatchObject({ accountId: 'work', includeSignature: false, body: 'Draft body' })
    await expect(compose).not.toBeVisible()

    await page.goto('/src/e2e-fixtures/email-workspace.html?preview=change')
    const destination = page.getByRole('link', { name: 'View updated signature' })
    await expect(destination).toHaveAttribute('href', '/settings?tab=email&section=signature&accountId=work')
    await page.getByRole('link', { name: 'View recorded change' }).click()
    const record = page.getByRole('dialog', { name: 'Recorded change' })
    await expect(record.getByText('signature', { exact: true })).toBeVisible()
    if (width === 1280) {
      await page.screenshot({ path: path.join(shotsDir, 'email-recorded-change.png') })
    }
    await record.getByRole('button', { name: 'Close' }).click()
    await expect(record).not.toBeVisible()
    await expect(page).toHaveURL(/\/chat\?sessionId=fixture-chat$/)
    await destination.click()
    const linkedSignature = page.getByLabel('Signature for work@example.test')
    await expect(linkedSignature).toBeFocused()
    await expect(linkedSignature).toHaveValue('Alice\nUpdated work signature')
    await page.goto('/src/e2e-fixtures/email-workspace.html?preview=settings&accountId=work')
    await expect(linkedSignature).toBeFocused()
    if (width === 1280) {
      await page.screenshot({ path: path.join(shotsDir, 'email-signature-settings.png') })
    }

    await page.goto('/src/e2e-fixtures/email-workspace.html?preview=chat')
    const preview = page.getByRole('article', { name: 'Email preview' })
    await expect(preview).toBeVisible()
    const frame = preview.frameLocator('iframe[title="Email content"]')
    await expect(frame.getByRole('heading', { name: 'Welcome aboard' })).toBeVisible()
    await expect(frame.locator('b')).toHaveText('formatting')
    await expect(frame.getByAltText('Embedded logo')).toHaveAttribute('src', pixel)
    await expect(frame.getByAltText('External banner')).not.toHaveAttribute('src')
    await expect(frame.getByAltText('Private host')).not.toHaveAttribute('src')
    await expect(frame.locator('script, form, input, iframe, meta[http-equiv="refresh"]')).toHaveCount(0)
    await expect(frame.getByText('Unsafe link')).not.toHaveAttribute('href')
    expect(externalRequests).toEqual([])
    expect(await page.evaluate(() => (window as unknown as { emailCompromised?: boolean }).emailCompromised)).toBeUndefined()
    await preview.getByRole('button', { name: 'Load images', exact: true }).click()
    await expect.poll(() => requestedImages).toEqual({ accountId: 'personal', urls: ['https://tracker.example.test/banner.png'] })
    await expect(frame.getByAltText('External banner')).toHaveAttribute('src', pixel)
    expect(externalRequests).toEqual([])
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/', `email-chat-${width}.png`) })
  })
}

test('mobile inbox shows cached mail while fresh mail loads', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
  let releaseFresh!: () => void
  const freshReady = new Promise<void>(resolve => { releaseFresh = resolve })
  const account = { id: 'personal', userId: 'test', provider: 'gmail', email: 'personal@example.test', status: 'connected', createdAt: '', updatedAt: '' }
  await page.route('**/api/**', async route => {
    const url = new URL(route.request().url())
    if (url.pathname === '/api/email/accounts') return route.fulfill({ json: { accounts: [account] } })
    if (url.pathname === '/api/email/config') return route.fulfill({ json: { providers: { gmail: true, outlook: true } } })
    if (url.pathname === '/api/email/folders') return route.fulfill({ json: { folders: [] } })
    if (url.pathname === '/api/email/messages' && url.searchParams.has('cached')) return route.fulfill({ json: { messages: [message] } })
    if (url.pathname === '/api/email/messages') {
      await freshReady
      return route.fulfill({ json: { account, messages: [{ ...message, id: 'm2', subject: 'Fresh mail' }, message] } })
    }
    if (url.pathname === '/api/email/messages/m1') return route.fulfill({ json: { message } })
    return route.fulfill({ json: {} })
  })
  await page.goto('/src/e2e-fixtures/email-workspace.html')
  await expect(page.getByRole('button', { name: /Welcome aboard/ })).toBeVisible()
  releaseFresh()
  await expect(page.getByRole('button', { name: /Fresh mail/ })).toBeVisible()
  await page.getByRole('button', { name: /Welcome aboard/ }).click()
  const frame = page.locator('iframe[title="Email content"]')
  await expect(frame).toBeVisible()
  expect((await frame.boundingBox())!.height).toBeGreaterThan(500)
})

test.describe('mobile mail navigation', () => {
  test.use({ hasTouch: true, viewport: { width: 320, height: 800 } })

  test('changes folders on touch and keeps the selected folder after reading', async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
    const account = { id: 'personal', provider: 'gmail', email: 'alex@design.example', status: 'connected' }
    const archived = { ...message, id: 'archived', from: 'Casey <casey@design.example>', subject: 'Design review notes', snippet: 'Notes from Wednesday’s review' }
    await page.route('**/api/**', route => {
      const url = new URL(route.request().url())
      if (url.pathname === '/api/email/accounts') return route.fulfill({ json: { accounts: [account] } })
      if (url.pathname === '/api/email/folders') return route.fulfill({ json: { folders: [{ id: 'archive', name: 'Archive' }, { id: 'drafts', name: 'Drafts' }] } })
      if (url.pathname === '/api/email/messages') return route.fulfill({ json: { account, messages: url.searchParams.get('folder') === 'archive' ? [archived] : [message] } })
      if (url.pathname === '/api/email/messages/archived') return route.fulfill({ json: { message: archived } })
      return route.fulfill({ json: {} })
    })
    await page.goto('/src/e2e-fixtures/email-workspace.html')
    await expect(page.getByRole('button', { name: /Welcome aboard/ })).toBeVisible()
    const folder = page.getByRole('combobox', { name: 'Email folder' })
    await expect(folder).toHaveText('Inbox')
    await expect(folder).toHaveCSS('height', '44px')
    await folder.tap()
    await page.getByRole('option', { name: 'Archive', exact: true }).tap()
    await expect(folder).toHaveText('Archive')
    const archivedRow = page.getByRole('button', { name: /Design review notes/ })
    await archivedRow.tap()
    await page.getByRole('button', { name: 'Back to messages' }).tap()
    await expect(folder).toHaveText('Archive')
    await expect(archivedRow).toBeVisible()
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
    await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
    const accountField = page.getByRole('combobox', { name: 'Email account' })
    expect((await folder.boundingBox())!.y).toBeGreaterThan((await accountField.boundingBox())!.y)
    expect(await folder.locator(':scope > span').evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true)
    await page.evaluate(() => { document.documentElement.style.fontSize = '' })
    await page.setViewportSize({ width: 390, height: 800 })
    await folder.tap()
    await expect(page.getByRole('option', { name: 'Archive', exact: true })).toHaveAttribute('aria-selected', 'true')
    await page.screenshot({ path: path.join(shotsDir, 'mail-folders-mobile.png') })
  })
})

test('a tool refresh shows the saved formatting of an open Outlook draft', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
  const account = { id: 'work', provider: 'outlook', email: 'alex@design.example', status: 'connected' }
  const outlookHtml = (body: string) => `<!doctype html><html><head><style>
    <!--
    p.MsoNormal { margin: 0 0 12px; font-size: 15px; }
    li.MsoNormal { font-size: 15px; }
    -->
  </style></head><body>${body}</body></html>`
  const draft = { ...message, isDraft: true, subject: 'Site proposal', bodyHtml: outlookHtml('<p class="MsoNormal">Original draft</p>') }
  let bodyHtml = draft.bodyHtml
  const searches: string[] = []
  await page.route('**/api/**', route => {
    const url = new URL(route.request().url())
    if (url.pathname === '/api/email/accounts') return route.fulfill({ json: { accounts: [account] } })
    if (url.pathname === '/api/email/folders') return route.fulfill({ json: { folders: [{ id: 'drafts', name: 'Drafts' }] } })
    if (url.pathname === '/api/email/messages') {
      searches.push(url.searchParams.get('q') ?? '')
      return route.fulfill({ json: { account, messages: [draft] } })
    }
    if (url.pathname === '/api/email/draft') return route.fulfill({ json: {
      id: draft.id, changeKey: bodyHtml === draft.bodyHtml ? '1' : '2', subject: draft.subject, body: { contentType: 'html', content: bodyHtml },
    } })
    if (url.pathname === '/api/email/messages/m1') return route.fulfill({ json: { message: { ...draft, bodyHtml } } })
    return route.fulfill({ json: {} })
  })
  await page.goto('/src/e2e-fixtures/email-workspace.html?accountId=work&folder=drafts&q=proposal')
  await page.getByRole('button', { name: /Site proposal/ }).click()
  const content = page.frameLocator('iframe[title="Edit message"]')
  await expect(content.getByText('Original draft')).toBeVisible()
  const search = page.getByRole('searchbox', { name: 'Search mail' })
  await search.fill('unfinished search')

  bodyHtml = outlookHtml(
    '<p class="MsoNormal">Hello Jordan,</p>' +
    '<p class="MsoNormal">Here are the latest responses to the site proposal.</p>' +
    '<ul><li class="MsoNormal"><strong>Northwind</strong> – Meeting on 31 December, 10:00</li>' +
    '<li class="MsoNormal"><strong>Contoso</strong> – Interested. Date pending.</li></ul>' +
    '<p class="MsoNormal">Best regards,<br>Alex</p>',
  )
  await page.evaluate(() => window.dispatchEvent(new CustomEvent('jait:email-control', {
    detail: { action: 'refresh', accountId: 'work' },
  })))

  const updatedParagraph = content.getByText('Here are the latest responses to the site proposal.')
  await expect(updatedParagraph).toBeVisible()
  await expect(updatedParagraph).toHaveCSS('margin-top', '0px')
  await expect(content.getByRole('listitem').first()).toHaveCSS('font-size', '15px')
  await expect(search).toHaveValue('unfinished search')
  await expect.poll(() => searches.length).toBeGreaterThan(1)
  expect(searches.every(query => query === 'proposal')).toBe(true)
  await page.screenshot({ path: path.join(shotsDir, 'email-outlook-draft-formatting.png') })
})

for (const width of [320, 390, 1280]) {
  test(`linked Outlook draft editor at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 844 })
    const account = { id: 'work', provider: 'outlook', email: 'alex@example.test', status: 'connected' }
    const draft = { ...message, isDraft: true, subject: 'Umsatzübersicht zum heutigen Termin' }
    const rich = width === 1280
    const text = 'Hallo Mia,\n\nvielen Dank für das Gespräch. Im Anhang findest du die Übersicht für das laufende Jahr.\n\nLiebe Grüße\nAlex'
    const review = {
      id: draft.id, changeKey: '1', subject: draft.subject, toRecipients: [{ emailAddress: { address: 'mia@example.test' } }],
      body: { contentType: rich ? 'html' : 'text', content: rich ? '<p>Hallo Mia</p><p><b>Alex</b></p><img src="cid:test">' : text },
      attachments: [{ id: '1', name: 'Umsatzübersicht_2026.xlsx', size: 41984 }],
    }
    const actions: string[] = []
    await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
    await page.route('**/api/**', async route => {
      const url = new URL(route.request().url())
      if (url.pathname === '/api/email/draft') {
        const input = route.request().postDataJSON()
        expect(input.accountId).toBe(account.id)
        expect(input.id).toBe(draft.id)
        if (input.action === 'review') return route.fulfill({ json: review })
        expect(input.changeKey).toBe(review.changeKey)
        actions.push(input.action)
        if (input.action === 'add') review.attachments.push({ id: '2', name: input.name, size: 42 })
        if (input.action === 'remove') review.attachments = review.attachments.filter(file => file.id !== input.attachmentId)
        if (input.action === 'save') {
          review.subject = input.patch.subject
          review.body.content = input.patch.body
          expect(input.patch.html).toBe(rich)
        }
        if (input.action === 'send') {
          expect(input.review).toEqual(review)
          return route.fulfill({ json: { draftMessageId: review.id } })
        }
        review.changeKey += 'x'
        return route.fulfill({ json: { ok: true } })
      }
      return route.fulfill({ json: { accounts: [account], folders: [], messages: [draft], message: draft, user: null } })
    })
    await page.goto('/src/e2e-fixtures/email-workspace.html?accountId=work&messageId=m1')
    const send = page.getByRole('button', { name: 'Send', exact: true })
    await expect(send).toBeInViewport()
    await expect(page.getByText('Umsatzübersicht_2026.xlsx')).toBeVisible()
    await page.evaluate(() => document.fonts.ready)
    if (width === 390) await page.screenshot({ path: path.join(shotsDir, 'outlook-draft-mobile.png') })
    await page.getByLabel('Subject', { exact: true }).fill('Updated')
    if (rich) {
      const body = page.frameLocator('iframe[title="Edit message"]').locator('body')
      await body.press('Home')
      await body.pressSequentially('Updated ')
    } else await page.getByLabel('Message', { exact: true }).fill('Updated message')
    if (width === 390) {
      await page.route('**/api/email/draft', route => route.fulfill({ status: 400, json: { error: 'Draft changed' } }), { times: 1 })
      await send.click()
      await expect(page.getByRole('alert')).toContainText('Draft changed')
      await expect(page.getByLabel('Subject', { exact: true })).toHaveValue('Updated')
      await expect(page.getByRole('button', { name: 'Send now' })).toHaveCount(0)
      expect(actions).toEqual([])
    }
    await page.getByRole('button', { name: 'Save', exact: true }).click()
    await expect(page.getByRole('button', { name: 'Save', exact: true })).toBeDisabled()
    const name = 'Lange-Dateibezeichnung-für-den-aktuellen-Geschäftsbericht.pdf'
    await page.locator('input[type=file]').setInputFiles({ name, mimeType: 'application/pdf', buffer: Buffer.from('sample') })
    const remove = page.getByRole('button', { name: 'Remove ' + name })
    await expect(remove).toBeVisible()
    expect(review.body.content).toContain('Updated')
    if (rich) expect(review.body.content).toContain('cid:test')
    if (width === 320) {
      await page.evaluate(() => document.documentElement.dir = 'rtl')
      await expect(send).toBeInViewport()
      expect(await page.evaluate(() => document.body.scrollWidth)).toBeLessThanOrEqual(width)
    }
    if (width === 1280) {
      await page.evaluate(() => { document.documentElement.style.zoom = '2' })
      await expect(send).toBeVisible()
      await page.evaluate(() => { document.documentElement.style.zoom = '' })
    }
    page.once('dialog', dialog => dialog.accept())
    await remove.click()
    await expect(remove).toHaveCount(0)
    await send.click()
    expect(actions).toEqual(['save', 'add', 'remove'])
    await page.getByRole('button', { name: 'Send now' }).click()
    await expect(send).toHaveCount(0)
    expect(actions).toEqual(['save', 'add', 'remove', 'send'])
  })
}
