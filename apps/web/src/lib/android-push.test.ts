import { afterEach, expect, it, vi } from 'vitest'
import { maintainAndroidPush } from './android-push'

afterEach(() => {
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

it('retries failed registration, renews on resume and stops after logout', async () => {
  vi.useFakeTimers()
  vi.stubGlobal('window', new EventTarget())
  vi.stubGlobal('document', Object.assign(new EventTarget(), { visibilityState: 'visible' }))
  const send = vi.fn().mockResolvedValueOnce({ ok: false }).mockResolvedValue({ ok: true })
  vi.stubGlobal('fetch', send)
  const overlay = { getPushToken: vi.fn().mockResolvedValue({ token: 'push' }) }
  const stop = maintainAndroidPush(overlay, 'https://gateway', 'auth', 'phone')
  await vi.advanceTimersByTimeAsync(5000)
  expect(send).toHaveBeenCalledTimes(2)
  expect(send).toHaveBeenCalledWith('https://gateway/api/mobile/devices/register', expect.objectContaining({
    headers: expect.objectContaining({ Authorization: 'Bearer auth' }),
  }))
  overlay.getPushToken.mockResolvedValue({ token: 'refreshed' })
  document.dispatchEvent(new Event('visibilitychange'))
  window.dispatchEvent(new Event('online'))
  await vi.advanceTimersByTimeAsync(60000)
  expect(send).toHaveBeenCalledTimes(3)
  expect(JSON.parse(send.mock.calls[2]![1].body)).toMatchObject({ id: 'phone', pushToken: 'refreshed' })
  stop()
  window.dispatchEvent(new Event('online'))
  document.dispatchEvent(new Event('visibilitychange'))
  await vi.advanceTimersByTimeAsync(60000)
  expect(overlay.getPushToken).toHaveBeenCalledTimes(3)
})
