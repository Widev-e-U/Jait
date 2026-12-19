import { describe, expect, it } from 'vitest'
import { cleanDictation } from './clean-dictation'

describe('cleanDictation', () => {
  it('removes clear hesitations and sound markers', () => {
    expect(cleanDictation('Ähm, prüf [Stöhnen] bitte äh den Termin um drei.')).toBe('prüf bitte den Termin um drei.')
    expect(cleanDictation('Äh. Schick mir die Datei (seufzt).')).toBe('Schick mir die Datei.')
    expect(cleanDictation('Ähm, [groaning] Uhh.')).toBe('')
  })

  it('corrects mishearings of Jait (spelled J-A-I-T)', () => {
    expect(cleanDictation('Hey Jade, schau dir das an.')).toBe('Hey Jait, schau dir das an.')
    expect(cleanDictation('Hey C-H-A-I-T, schau dir das an.')).toBe('Hey Jait, schau dir das an.')
    expect(cleanDictation('J.A.T. schau dir das an.')).toBe('Jait schau dir das an.')
  })

  it('preserves words, names, and short answers', () => {
    const text = 'Mhm. Also halt um drei bei Maehler. Das Stöhnen war laut.'
    expect(cleanDictation(text)).toBe(text)
  })
})
