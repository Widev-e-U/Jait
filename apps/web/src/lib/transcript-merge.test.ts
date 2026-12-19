import { describe, expect, it } from 'vitest'
import { appendTranscript, normalizeJaitTranscript, normalizeTranscript } from './transcript-merge'

describe('transcript merge helpers', () => {
  it('normalizes transcript spacing', () => {
    expect(normalizeTranscript('  hello\n   world  ')).toBe('hello world')
  })

  it('does not append an exact duplicate transcript', () => {
    expect(appendTranscript('staging every remaining change', 'every remaining change')).toBe('staging every remaining change')
  })

  it('merges repeated whole-word overlap', () => {
    expect(appendTranscript('I am staging', 'staging every remaining change')).toBe('I am staging every remaining change')
  })

  it('merges repeated word-fragment overlap before punctuation', () => {
    expect(appendTranscript('cleanly', 'ly.. I am done')).toBe('cleanly.. I am done')
  })

  it('merges short contraction overlap', () => {
    expect(appendTranscript('I', "I'm staging changes")).toBe("I'm staging changes")
  })

  it('keeps distinct short words when there is no safe overlap', () => {
    expect(appendTranscript('the', 'he went home')).toBe('the he went home')
  })
})

describe('normalizeJaitTranscript', () => {
  it('corrects mishearings of Jait (spelled J-A-I-T)', () => {
    expect(normalizeJaitTranscript('hey jade run the tests')).toBe('hey Jait run the tests')
    expect(normalizeJaitTranscript('hey J-A-I-T run the tests')).toBe('hey Jait run the tests')
    expect(normalizeJaitTranscript('hey C-H-A-I-T run the tests')).toBe('hey Jait run the tests')
  })

  it('corrects J.A.T. and a truncated address J.', () => {
    expect(normalizeJaitTranscript('J.A.T. mach das bitte')).toBe('Jait mach das bitte')
    expect(normalizeJaitTranscript('J. mach das bitte')).toBe('Jait mach das bitte')
    expect(normalizeJaitTranscript('Hey J. run the tests')).toBe('Hey Jait run the tests')
    expect(normalizeJaitTranscript('J')).toBe('Jait')
  })

  it('leaves unrelated words and mid-sentence initials untouched', () => {
    expect(normalizeJaitTranscript('jaded view, der Chat ist offen')).toBe('jaded view, der Chat ist offen')
    expect(normalizeJaitTranscript('der Brief kam von J. gestern')).toBe('der Brief kam von J. gestern')
  })
})
