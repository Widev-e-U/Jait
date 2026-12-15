import type { Page } from '@playwright/test'

export async function installSyntheticMicrophone(page: Page) {
  await page.evaluate(() => {
    const audio = new AudioContext()
    Object.defineProperty(navigator.mediaDevices, 'getUserMedia', {
      configurable: true,
      value: async () => {
        const tone = audio.createOscillator()
        const destination = audio.createMediaStreamDestination()
        tone.connect(destination)
        tone.start()
        await audio.resume()
        return destination.stream
      },
    })
  })
}
