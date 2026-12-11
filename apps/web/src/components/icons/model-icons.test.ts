import { describe, expect, it } from 'vitest'
import { formatModelDisplayLabel } from './model-labels'

describe('model display labels', () => {
  it('formats reasoning effort suffixes consistently', () => {
    expect(formatModelDisplayLabel('gpt-5.5[medium]')).toBe('gpt-5.5 (medium)')
  })

  it('never shows raw %23 for an encoded jait #max model id', () => {
    // Saved profile/thread model ids URI-encode the model segment, so the
    // OpenCode-style `#max` variant arrives as `%23max`. Display must decode
    // it (and keep the variant visible) instead of leaking the raw encoding.
    const label = formatModelDisplayLabel('jait://opencode-go/opencode-go/muse-ember-1.1-free%23max')
    expect(label).toBe('muse-ember-1.1-free (max)')
    expect(label).not.toContain('%23')
    expect(label).not.toContain('jait://')
  })

  it('renders a plain #variant suffix as an effort label', () => {
    expect(formatModelDisplayLabel('muse-ember-1.1-free#max')).toBe('muse-ember-1.1-free (max)')
    expect(formatModelDisplayLabel('muse-ember-1.1-free%23max')).toBe('muse-ember-1.1-free (max)')
    expect(formatModelDisplayLabel('muse-ember-1.1-free#high')).toBe('muse-ember-1.1-free (high)')
  })

  it('leaves a plain jait model id without a variant untouched', () => {
    expect(formatModelDisplayLabel('jait://ollama/gpu/qwen3:32b')).toBe('qwen3:32b')
  })
})


// Provider fallbacks must use the same brands as selectors and subscription usage.
import { getModelIcon } from './model-icons'
import { CodexIcon, MetaIcon, providerIcon } from './provider-icons'

describe('provider icon fallback', () => {
  it('shares the provider registry for agents, backends, and unknown providers', () => {
    for (const provider of ['codex', 'claude-code', 'pi', 'opencode-go', 'ollama', 'jait', 'unknown']) {
      expect(getModelIcon(provider)).toBe(providerIcon(provider))
      expect(getModelIcon(provider, 'unrecognized-model')).toBe(providerIcon(provider))
    }
  })

  it('uses the shared glyph for known model families too', () => {
    // codex models share the codex provider glyph, not generic OpenAI.
    expect(getModelIcon('codex', 'codex')).toBe(CodexIcon)
    expect(getModelIcon('ollama', 'llama3.1')).toBe(MetaIcon)
    expect(getModelIcon('ollama', 'llama3.1')).toBe(providerIcon('meta'))
  })
})
