import { describe, expect, it } from 'vitest'
import {
  AGENT_CHATS_SPLIT_STORAGE_KEY,
  MAX_AGENT_CHATS_SPLIT,
  MIN_AGENT_CHATS_SPLIT,
  agentChatsSplitFromPointer,
  readAgentChatsSplit,
  writeAgentChatsSplit,
} from './session-sidebar-split'

function memoryStorage() {
  const data = new Map<string, string>()
  return {
    data,
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => { data.set(key, value) },
    removeItem: (key: string) => { data.delete(key) },
  }
}

describe('agent chats split', () => {
  it('grows as the pointer moves up from the column bottom and stays clamped', () => {
    expect(agentChatsSplitFromPointer(600, 1000, 1000)).toBeCloseTo(0.4)
    expect(agentChatsSplitFromPointer(999, 1000, 1000)).toBe(MIN_AGENT_CHATS_SPLIT)
    expect(agentChatsSplitFromPointer(0, 1000, 1000)).toBe(MAX_AGENT_CHATS_SPLIT)
  })

  it('persists a ratio and clears it back to the content-sized default', () => {
    const storage = memoryStorage()
    expect(readAgentChatsSplit(storage)).toBeNull()
    writeAgentChatsSplit(0.45, storage)
    expect(readAgentChatsSplit(storage)).toBeCloseTo(0.45)
    writeAgentChatsSplit(null, storage)
    expect(storage.data.has(AGENT_CHATS_SPLIT_STORAGE_KEY)).toBe(false)
    expect(readAgentChatsSplit(storage)).toBeNull()
  })

  it('ignores corrupt stored values', () => {
    const storage = memoryStorage()
    storage.setItem(AGENT_CHATS_SPLIT_STORAGE_KEY, 'nope')
    expect(readAgentChatsSplit(storage)).toBeNull()
  })
})
