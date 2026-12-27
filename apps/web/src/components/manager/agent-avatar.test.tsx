import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { PERSONA_AVATARS } from '@/lib/persona-agents'
import { AgentAvatar, agentAvatarSvgString } from './agent-avatar'

describe('3D agent portraits', () => {
  it.each(PERSONA_AVATARS)('uses the %s portrait across profiles and composer chips', avatar => {
    const markup = renderToStaticMarkup(createElement(AgentAvatar, { avatar, running: true }))
    const key = avatar.toLowerCase()
    expect(markup).toContain(`agent-avatars/${key}.png`)
    expect(markup).toContain(`blink/${key}.webp`)
    expect(markup).toContain('data-agent-state="running"')
    expect(agentAvatarSvgString(avatar)).toContain(`agent-avatars/${key}.png`)
  })

  it('only uses known portraits for legacy and unknown values', () => {
    expect(agentAvatarSvgString('🦉')).toBe(agentAvatarSvgString('Atlas'))
    expect(agentAvatarSvgString('unknown')).toBe(agentAvatarSvgString('Nova'))
  })
})
