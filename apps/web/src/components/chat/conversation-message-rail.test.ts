import { expect, it } from 'vitest'
import { mergeMessageRailEntries } from './conversation-message-rail'

const prompts = ['Earlier', 'Original', 'Later'].map((preview, index) => ({ id: `m${index}`, index, preview }))

it.each(['Original', 'Edited'])('keeps one marker when resending %s before history refreshes', preview => {
  const replacement = { kind: 'user' as const, key: 'local', index: 0, label: '', preview, replacesMessageId: 'm1' }
  const entries = mergeMessageRailEntries([replacement], prompts)
  expect(entries.map(entry => entry.preview)).toEqual(['Earlier', preview])
  expect(entries[1]).toMatchObject({ index: 0, label: `Message 2: ${preview}` })
})

it('keeps separate sends with identical text and later unloaded history', () => {
  const row = { kind: 'user' as const, key: 'm1', index: 0, label: '', preview: 'Earlier' }
  expect(mergeMessageRailEntries([row], prompts).map(entry => entry.preview)).toEqual(['Earlier', 'Earlier', 'Later'])
})
