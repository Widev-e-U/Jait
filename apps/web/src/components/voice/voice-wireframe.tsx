import { useEffect, useRef } from 'react'
import type { UseVoiceAssistantReturn } from '@/hooks/useVoiceAssistant'

const size = 240
const pointCount = 128
const goldenAngle = Math.PI * (3 - Math.sqrt(5))

// Evenly distribute vertices on a sphere, then link each vertex to nearby
// vertices farther down the sphere so each line is drawn once.
const points = Array.from({ length: pointCount }, (_, index) => {
  const y = 1 - 2 * index / (pointCount - 1)
  const radius = Math.sqrt(1 - y * y)
  const longitude = index * goldenAngle
  return { x: radius * Math.cos(longitude), y, z: radius * Math.sin(longitude) }
})
const edges: [number, number][] = []
for (const [from, a] of points.entries()) {
  for (let to = from + 1; to < points.length; to++) {
    const b = points[to]
    const distanceSquared = (a.x - b.x) ** 2 + (a.y - b.y) ** 2 + (a.z - b.z) ** 2
    if (distanceSquared < 0.18) edges.push([from, to])
  }
}

export const voiceMotions = {
  idle: { colors: ['#29476b', '#4b79a9', '#8eb7e0'], speed: 0.00026, pulse: 0.10, period: 4200 },
  connecting: { colors: ['#2d4376', '#557cce', '#a3c2ff'], speed: 0.0021, pulse: 0.46, period: 850 },
  listening: { colors: ['#225464', '#3695a9', '#7ed8e2'], speed: 0.00056, pulse: 0.16, period: 2300 },
  thinking: { colors: ['#443d72', '#796bc6', '#c2b6fd'], speed: 0.00105, pulse: 0.24, period: 1200 },
  speaking: { colors: ['#233d86', '#477fda', '#9cd4ff'], speed: 0.00065, pulse: 0.20, period: 1000 },
  tool: { colors: ['#274c5c', '#3f8296', '#8bd4df'], speed: 0.0014, pulse: 0.28, period: 900 },
  approval: { colors: ['#5b4624', '#a77b32', '#f0c56d'], speed: 0.0008, pulse: 0.30, period: 1100 },
  reconnecting: { colors: ['#3b376b', '#7776c9', '#c4b5fd'], speed: 0.00135, pulse: 0.38, period: 700 },
  error: { colors: ['#613343', '#b95b6d', '#ff9bac'], speed: 0.00048, pulse: 0.32, period: 1600 },
}

export type VoiceOrbState = keyof typeof voiceMotions

const tilt = 0.48
const sinTilt = Math.sin(tilt)
const cosTilt = Math.cos(tilt)

interface VoiceWireframeProps {
  compact?: boolean
  state: VoiceOrbState
  getPlaybackLevel: UseVoiceAssistantReturn['getPlaybackLevel']
  animate: boolean
}

export function VoiceWireframe({ state, getPlaybackLevel, animate, compact }: VoiceWireframeProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const angleRef = useRef(0.6)
  const levelRef = useRef(0)
  const elapsedRef = useRef(0)

  useEffect(() => {
    const ctx = canvasRef.current?.getContext('2d')
    if (!ctx) return
    const { colors, speed, pulse, period } = voiceMotions[state]
    let frame = 0
    let lastTime = performance.now()

    const draw = (now: number) => {
      // The first animation timestamp can predate the effect on a busy frame.
      // Keep smoothing monotonic so it cannot produce negative canvas radii.
      const dt = Math.max(0, Math.min(now - lastTime, 50))
      lastTime = Math.max(lastTime, now)
      if (animate) elapsedRef.current += dt
      const elapsed = elapsedRef.current
      const audioLevel = animate && state === 'speaking' ? getPlaybackLevel() : 0
      const breathing = pulse * (0.5 + 0.5 * Math.sin(elapsed / period * 2 * Math.PI))
      const target = Math.max(audioLevel, breathing)
      const previous = levelRef.current
      const level = animate ? previous + (target - previous) * (1 - Math.exp(-dt / (target > previous ? 45 : 160))) : 0
      levelRef.current = level
      if (animate) angleRef.current += dt * (speed + audioLevel * 0.00054)
      const cos = Math.cos(angleRef.current)
      const sin = Math.sin(angleRef.current)
      const projected = points.map((point) => {
        const x = point.x * cos + point.z * sin
        const z = point.z * cos - point.x * sin
        const y = point.y * cosTilt - z * sinTilt
        const depth = point.y * sinTilt + z * cosTilt
        const ripple = Math.sin(point.y * 8 + point.x * 4 - elapsed / 90)
          + 0.45 * Math.sin(point.z * 9 + elapsed / 140)
        const radius = (87 + level * (10 + ripple * 8)) * (1 + depth * 0.1)
        return { x: size / 2 + x * radius, y: size / 2 - y * radius, depth }
      })

      ctx.clearRect(0, 0, size, size)
      ctx.lineWidth = 1.65
      for (let band = 0; band < colors.length; band++) {
        ctx.beginPath()
        for (const [from, to] of edges) {
          const a = projected[from]
          const b = projected[to]
          const depth = (a.depth + b.depth) / 2
          const edgeBand = depth < -0.15 ? 0 : depth < 0.48 ? 1 : 2
          if (edgeBand !== band) continue
          ctx.moveTo(a.x, a.y)
          ctx.lineTo(b.x, b.y)
        }
        ctx.strokeStyle = colors[band]
        ctx.stroke()
      }
      ctx.fillStyle = colors[2]
      for (const point of projected) {
        if (point.depth < -0.15) continue
        ctx.beginPath()
        ctx.arc(point.x, point.y, 2 + point.depth + level * 0.6, 0, Math.PI * 2)
        ctx.fill()
      }
      if (animate) frame = requestAnimationFrame(draw)
    }

    draw(lastTime)
    return () => cancelAnimationFrame(frame)
  }, [animate, getPlaybackLevel, state])

  return (
    <canvas ref={canvasRef} width={size} height={size} aria-hidden="true" data-voice-orb-state={state}
      className={compact ? 'size-full shrink-0' : 'size-24 shrink-0 sm:size-28'} />
  )
}
