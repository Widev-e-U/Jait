import { describe, expect, it } from 'vitest'
import { mergeSpeakerNames } from './meeting-speakers'

describe('mergeSpeakerNames', () => {
  it('deduplicates confirmed names and excludes the configured self label', () => {
    expect(mergeSpeakerNames([' Jakob ', 'Amira', ' amira ', '', 'Lee'], 'Jakob')).toEqual(['Amira', 'Lee'])
  })
})
