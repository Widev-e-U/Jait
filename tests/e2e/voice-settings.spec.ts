import { expect, test } from '@playwright/test'
import path from 'node:path'

test('Voice settings edits the Realtime model, wake word and dictation', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 980 })
  await page.route('**/api/**', route => route.fulfill({ json: {
    env_set: {}, sources: {}, effective: {}, providers: [], providerTypes: [], remoteProviders: [],
    devices: [], accounts: [], nodes: [], policies: [],
  } }))
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/settings-api-footer-layout.tsx'))
  await page.getByRole('tab', { name: 'Voice', exact: true }).click()

  const model = page.getByRole('combobox', { name: 'Voice model' })
  await expect(model).toHaveText('GPT-Realtime-2.1 mini (default)')
  await expect(page.getByRole('combobox', { name: 'Speaking voice' })).toBeVisible()
  await expect(page.getByText('End of turn', { exact: true })).toHaveCount(0)
  await expect(page.getByText('Response timing', { exact: true })).toHaveCount(0)
  await expect(page.getByLabel('Faster Whisper URL')).toBeVisible()
  await expect(page.getByRole('switch', { name: 'Wake word' })).not.toBeChecked()
  const wakePhrase = page.getByRole('combobox', { name: 'Wake phrase' })
  await expect(wakePhrase).toHaveText('Jait')
  await wakePhrase.click()
  await expect(page.getByRole('option')).toHaveText(['Computer', 'Jarvis', 'Jait'])
  await page.getByRole('option', { name: 'Jarvis' }).click()
  await expect(page.getByText('Say “Jarvis” to start a conversation on this device.')).toBeVisible()
  await page.screenshot({ animations: 'disabled', path: path.resolve(__dirname, '../../.jait/shots/voice-wake-jarvis.png') })
  await expect(page.getByRole('switch', { name: 'Wake word' })).not.toBeChecked()

  await model.click()
  await page.getByRole('option', { name: 'GPT-Realtime-2.1', exact: true }).click()
  await page.getByRole('combobox', { name: 'Speech-to-text provider' }).click()
  await page.getByRole('option', { name: 'ElevenLabs Scribe' }).click()
  await expect(page.getByLabel('ElevenLabs API key')).toHaveAttribute('type', 'password')
  await page.getByRole('switch', { name: 'Wake word' }).click()
  await expect(page.getByRole('switch', { name: 'Wake word' })).toBeChecked()
  await page.getByRole('button', { name: 'Save voice settings' }).click()
  await expect(page.getByRole('status')).toContainText('Voice settings saved.')

  await page.getByRole('button', { name: 'OpenAI API key settings' }).click()
  await expect(page.getByRole('tab', { name: 'API', exact: true })).toHaveAttribute('data-state', 'active')
  await expect(page.getByLabel('ElevenLabs API key')).toHaveCount(0)
  await page.getByRole('tab', { name: 'Voice', exact: true }).click()
  await expect(model).toHaveText('GPT-Realtime-2.1')
})
