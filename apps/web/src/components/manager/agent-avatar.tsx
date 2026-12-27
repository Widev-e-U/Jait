import { PERSONA_AVATARS, normalizePersonaAvatar } from '@/lib/persona-agents'
import './agent-avatar.css'

const colors = ['#a78bfa', '#60a5fa', '#fb7185', '#2dd4bf', '#fbbf24', '#86efac', '#fb923c', '#e879f9', '#38bdf8', '#c4b5fd']
// Vite fingerprints these local assets. Only normalized persona keys select a file.
const portraits = import.meta.glob<string>('../../../../../packages/ui-shared/assets/agent-avatars/*.png', {
  eager: true, import: 'default', query: '?url',
})
const blinks = import.meta.glob<string>('../../../../../packages/ui-shared/assets/agent-avatars/blink/*.webp', {
  eager: true, import: 'default', query: '?url',
})

function portraitFor(avatar: string) {
  const name = normalizePersonaAvatar(avatar)
  const key = name.toLowerCase()
  const root = '../../../../../packages/ui-shared/assets/agent-avatars'
  return {
    name, index: PERSONA_AVATARS.indexOf(name),
    src: portraits[`${root}/${key}.png`],
    blink: blinks[`${root}/blink/${key}.webp`],
  }
}

/** `stateBadge` draws the running badge at the lower right; hide it where that corner is covered. */
export function AgentAvatar({ avatar, running = false, stateBadge = true, className = 'h-16 w-16' }: { avatar: string; running?: boolean; stateBadge?: boolean; className?: string }) {
  const { index, src, blink } = portraitFor(avatar)
  return <svg aria-hidden="true" viewBox="0 0 100 100" className={`agent-creature ${running ? 'agent-creature-working' : ''} ${className} shrink-0 overflow-visible`} style={{ animationDelay: `-${index * 0.37}s` }}>
    <g className="agent-creature-body">
      <image href={src} width="100" height="100" />
      <image href={blink} width="100" height="100" className="agent-creature-eyes" style={{ animationDelay: `-${index * 0.63}s` }} />
    </g>
    {running && <g className="agent-creature-spinner" aria-hidden="true">
      <circle cx="50" cy="50" r="47" fill="none" stroke={colors[index]} strokeWidth="6" opacity=".22" />
      <circle cx="50" cy="50" r="47" fill="none" stroke={colors[index]} strokeWidth="7" strokeLinecap="round" strokeDasharray="86 209" />
    </g>}
    {running && stateBadge && <g data-agent-state="running">
      <circle cx="79" cy="77" r="11" fill="#243047" stroke="#fff" strokeWidth="2" />
      <path d="M80 70 L75 78 H80 L78 84 L84 76 H79Z" fill="#fff" />
    </g>}
  </svg>
}

/** Composer chips are inserted as markup outside the React tree. */
export function agentAvatarSvgString(avatar: string, size = 14): string {
  const { name, src } = portraitFor(avatar)
  return `<svg aria-hidden="true" width="${size}" height="${size}" viewBox="0 0 100 100" class="agent-creature shrink-0" data-agent-avatar="${name}"><image href="${src}" width="100" height="100"/></svg>`
}
