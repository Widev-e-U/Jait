import { describe, expect, it } from 'vitest'
import { shouldShowTeamActivityChatHeader } from '@/lib/team-activity'

describe('shouldShowTeamActivityChatHeader', () => {
  it('hides the dedicated chat header row on plain web', () => {
    expect(shouldShowTeamActivityChatHeader({ isMobile: false, isStandaloneApp: false })).toBe(false)
  })

  it('keeps the dedicated chat header row in the Tauri/desktop shell', () => {
    expect(shouldShowTeamActivityChatHeader({ isMobile: false, isStandaloneApp: true })).toBe(true)
  })

  it('never duplicates the mobile app-header pill in the chat header row', () => {
    expect(shouldShowTeamActivityChatHeader({ isMobile: true, isStandaloneApp: false })).toBe(false)
    expect(shouldShowTeamActivityChatHeader({ isMobile: true, isStandaloneApp: true })).toBe(false)
  })
})
