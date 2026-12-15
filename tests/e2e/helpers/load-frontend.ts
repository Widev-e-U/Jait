import { expect, type Locator, type Page, type Request } from '@playwright/test'

// Chromium can abort a batch of Vite modules when the host network changes.
// Only repeat a read-only navigation. Never replay actions or API writes.
export async function loadFrontend(page: Page, navigate: () => Promise<unknown>, ready: Locator) {
  for (let attempt = 1; ; attempt++) {
    let interrupted = false
    const onFailure = (request: Request) => {
      if (request.resourceType() === 'script' && request.failure()?.errorText === 'net::ERR_NETWORK_CHANGED') {
        interrupted = true
      }
    }
    page.on('requestfailed', onFailure)
    try {
      await navigate()
      if (interrupted && attempt < 3) continue
      await expect(ready).toBeVisible({ timeout: 30_000 })
      return
    } catch (error) {
      if (!interrupted || attempt === 3) throw error
    } finally {
      page.off('requestfailed', onFailure)
    }
  }
}
