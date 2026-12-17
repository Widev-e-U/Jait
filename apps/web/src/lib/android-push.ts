interface PushOverlay {
  configurePush?: (options: { gatewayUrl: string; authToken: string; deviceId: string }) => Promise<unknown>
  getPushToken?: () => Promise<{ token: string }>
}

/** A registration can disappear while Android keeps the same Firebase token. */
export function maintainAndroidPush(overlay: PushOverlay, gatewayUrl: string, authToken: string, deviceId: string) {
  const controller = new AbortController()
  const { signal } = controller
  let pending = false
  let retry: ReturnType<typeof setTimeout> | undefined
  let delay = 5000

  async function register() {
    if (pending || signal.aborted) return
    pending = true
    clearTimeout(retry)
    try {
      const pushToken = (await overlay.getPushToken?.())?.token
      if (signal.aborted || !pushToken) return
      const response = await fetch(`${gatewayUrl}/api/mobile/devices/register`, {
        method: 'POST', credentials: 'include', signal,
        headers: { Authorization: `Bearer ${authToken}`, 'Content-Type': 'application/json' },
        body: JSON.stringify({
          id: deviceId, name: 'Jait Android', platform: 'mobile',
          capabilities: ['notifications', 'agent-question-overlay'], pushToken,
        }),
      })
      if (!response.ok) throw new Error('Push registration failed')
      delay = 5000
    } catch {
      if (!signal.aborted && document.visibilityState === 'visible') {
        retry = setTimeout(register, delay)
        delay = Math.min(delay * 2, 300000)
      }
    } finally {
      pending = false
    }
  }

  function resume() {
    if (document.visibilityState === 'visible') void register()
  }
  // Watch sync needs these credentials even on builds without Firebase.
  void overlay.configurePush?.({ gatewayUrl, authToken, deviceId }).catch(() => {})
  void register()
  window.addEventListener('online', resume)
  document.addEventListener('visibilitychange', resume)
  return () => {
    controller.abort()
    clearTimeout(retry)
    window.removeEventListener('online', resume)
    document.removeEventListener('visibilitychange', resume)
  }
}
