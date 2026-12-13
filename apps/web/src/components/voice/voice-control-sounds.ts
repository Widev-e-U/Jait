const controlSounds = {
  mute: { startHz: 620, endHz: 390, duration: 0.1 },
  unmute: { startHz: 390, endHz: 620, duration: 0.1 },
  hangup: { startHz: 460, endHz: 200, duration: 0.22 },
}

export function playVoiceControlSound(sound: keyof typeof controlSounds): void {
  try {
    // Use separate playback so the hang-up tone survives call teardown.
    const context = new AudioContext()
    const close = () => { void context.close().catch(() => {}) }
    const timeout = window.setTimeout(close, 500)
    if (context.state === 'suspended') void context.resume().catch(() => {})

    const { startHz, endHz, duration } = controlSounds[sound]
    const start = context.currentTime
    const end = start + duration
    const oscillator = context.createOscillator()
    const gain = context.createGain()
    oscillator.frequency.setValueAtTime(startHz, start)
    oscillator.frequency.exponentialRampToValueAtTime(endHz, end)
    gain.gain.setValueAtTime(0, start)
    gain.gain.linearRampToValueAtTime(0.08, start + 0.01)
    gain.gain.exponentialRampToValueAtTime(0.001, end)
    oscillator.connect(gain)
    gain.connect(context.destination)
    oscillator.onended = () => {
      window.clearTimeout(timeout)
      close()
    }
    oscillator.start(start)
    oscillator.stop(end)
  } catch {
    // The buttons can still be used when the browser cannot play audio.
  }
}
