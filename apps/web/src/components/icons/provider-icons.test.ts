import { describe, expect, it } from 'vitest'
import { Network } from 'lucide-react'
import {
  AmpIcon,
  AnthropicIcon,
  AntigravityIcon,
  AuggieIcon,
  ClaudeCodeIcon,
  ClaudeIcon,
  ClineIcon,
  CodexIcon,
  CursorIcon,
  DeepAgentsIcon,
  DeepSeekIcon,
  DroidIcon,
  GeminiIcon,
  GithubCopilotIcon,
  GooseIcon,
  GrokIcon,
  JaitIcon,
  JunieIcon,
  KimiIcon,
  KiroIcon,
  MetaIcon,
  MistralIcon,
  MoonshotIcon,
  MuseIcon,
  OllamaIcon,
  OmniRouteIcon,
  OpenAIIcon,
  OpenCodeIcon,
  OpenRouterIcon,
  PerplexityIcon,
  PiIcon,
  QwenIcon,
  VllmIcon,
  WindsurfIcon,
  ZhipuIcon,
  providerBrandIcon,
  providerIcon,
  providerIconUrl,
  resolveProviderIcon,
} from './provider-icons'

describe('providerBrandIcon', () => {
  it('resolves every curated provider id/type to its brand icon', () => {
    const cases: Array<[string, unknown]> = [
      ['jait', JaitIcon],
      ['github-copilot-cli', GithubCopilotIcon],
      ['copilot', GithubCopilotIcon],
      ['claude-code', ClaudeCodeIcon],
      ['claudecode', ClaudeCodeIcon],
      ['anthropic', AnthropicIcon],
      ['claude', ClaudeIcon],
      ['codex', CodexIcon],
      ['cursor', CursorIcon],
      ['windsurf', WindsurfIcon],
      ['codeium', WindsurfIcon],
      ['deepseek', DeepSeekIcon],
      ['grok', GrokIcon],
      ['xai', GrokIcon],
      ['kimi', KimiIcon],
      ['moonshot', MoonshotIcon],
      ['mistral', MistralIcon],
      ['ollama', OllamaIcon],
      ['perplexity', PerplexityIcon],
      ['openrouter', OpenRouterIcon],
      ['qwen', QwenIcon],
      ['zhipu', ZhipuIcon],
      ['chatglm', ZhipuIcon],
      ['antigravity', AntigravityIcon],
      ['antigravity-acp', AntigravityIcon],
      ['antigravity-acp-01a2378e-a65b-71ff-a4b7-1e7334f6be5b', AntigravityIcon],
      ['Google Antigravity', AntigravityIcon],
      ['gemini', GeminiIcon],
      ['vertex', GeminiIcon],
      ['deepagents', DeepAgentsIcon],
      ['deep-agents', DeepAgentsIcon],
      ['pi-gemini', GeminiIcon],
      ['pi', PiIcon],
      ['muse', MuseIcon],
      ['muse-code', MuseIcon],
      ['muse-code-01a26032-2c10-727e-a35a-4aa0d78f0e21', MuseIcon],
      ['Muse Code', MuseIcon],
      ['meta', MetaIcon],
      ['llama', MetaIcon],
      ['meta-llama', MetaIcon],
      ['openai', OpenAIIcon],
      ['opencode', OpenCodeIcon],
      ['opencode-go', OpenCodeIcon],
      ['opencode-zen', OpenCodeIcon],
      // ACP registry agents and Jait backends that previously fell back to
      // the generic network glyph in the usage modal and provider selector.
      ['cline', ClineIcon],
      ['cline-acp', ClineIcon],
      ['goose', GooseIcon],
      ['amp', AmpIcon],
      ['amp-acp', AmpIcon],
      ['sourcegraph-amp', AmpIcon],
      ['kiro', KiroIcon],
      ['kiro-cli', KiroIcon],
      ['droid', DroidIcon],
      ['factory-droid', DroidIcon],
      ['auggie', AuggieIcon],
      ['augment', AuggieIcon],
      ['junie', JunieIcon],
      ['vllm', VllmIcon],
      ['vLLM', VllmIcon],
      ['omniroute', OmniRouteIcon],
      ['OmniRoute', OmniRouteIcon],
      ['gemini-cli', GeminiIcon],
      ['qwen-code', QwenIcon],
      ['codex-acp', CodexIcon],
      ['claude-code-acp', ClaudeCodeIcon],
      ['cursor-acp', CursorIcon],
      ['opencode-01a2378e-a65b-71ff-a4b7-1e7334f6be5b', OpenCodeIcon],
      ['cline-01a2378e-a65b-71ff-a4b7-1e7334f6be5b', ClineIcon],
      ['amp-01a2378e-a65b-71ff-a4b7-1e7334f6be5b', AmpIcon],
    ]
    for (const [id, expected] of cases) {
      expect(providerBrandIcon(id), `expected ${id} to resolve to its brand icon`).toBe(expected)
    }
  })

  it('prefers more specific patterns over broader ones', () => {
    // `claude-code` must win over the broader `claude` matcher.
    expect(providerBrandIcon('claude-code')).toBe(ClaudeCodeIcon)
    expect(providerBrandIcon('claude')).toBe(ClaudeIcon)
    // `pi-gemini` must win over the broader `pi` matcher.
    expect(providerBrandIcon('pi-gemini')).toBe(GeminiIcon)
    expect(providerBrandIcon('pi')).toBe(PiIcon)
  })

  it('normalizes case and surrounding whitespace', () => {
    expect(providerBrandIcon('  Claude-Code ')).toBe(ClaudeCodeIcon)
    expect(providerBrandIcon('GitHub-Copilot-CLI')).toBe(GithubCopilotIcon)
  })

  it('returns null for unknown or empty input so callers own the fallback', () => {
    expect(providerBrandIcon('some-unknown-acp-agent')).toBeNull()
    // The Muse matcher is token-anchored: unrelated ids merely containing
    // the letters must not claim the Muse glyph.
    expect(providerBrandIcon('amusement')).toBeNull()
    expect(providerBrandIcon('mused')).toBeNull()
    // Token-anchored for the same reason: "decline" contains "cline" and
    // "example" contains "amp", but neither is those providers.
    expect(providerBrandIcon('decline')).toBeNull()
    expect(providerBrandIcon('example')).toBeNull()
    expect(providerBrandIcon('example-agent')).toBeNull()
    expect(providerBrandIcon('')).toBeNull()
    expect(providerBrandIcon('   ')).toBeNull()
    expect(providerBrandIcon(undefined)).toBeNull()
    expect(providerBrandIcon(null)).toBeNull()
  })
})

describe('providerIcon', () => {
  it('falls back to the generic network glyph only when nothing matches', () => {
    expect(providerIcon('claude-code')).toBe(ClaudeCodeIcon)
    expect(providerIcon('some-unknown-acp-agent')).toBe(Network)
    expect(providerIcon(undefined)).toBe(Network)
  })
})

describe('providerIconUrl', () => {
  it('accepts absolute https URLs and normalizes them', () => {
    expect(providerIconUrl('https://cdn.example.com/logo.svg')).toBe('https://cdn.example.com/logo.svg')
    expect(providerIconUrl('  https://cdn.example.com/logo.svg  ')).toBe('https://cdn.example.com/logo.svg')
    expect(providerIconUrl('https://cdn.example.com/a b.svg')).toBe('https://cdn.example.com/a%20b.svg')
  })

  it('rejects unsafe schemes, relative values and empty input', () => {
    expect(providerIconUrl('http://cdn.example.com/logo.svg')).toBeUndefined()
    expect(providerIconUrl('javascript:alert(1)')).toBeUndefined()
    expect(providerIconUrl('data:image/svg+xml;base64,PHN2Zy8+')).toBeUndefined()
    expect(providerIconUrl('//cdn.example.com/logo.svg')).toBeUndefined()
    expect(providerIconUrl('/logo.svg')).toBeUndefined()
    expect(providerIconUrl('logo.svg')).toBeUndefined()
    expect(providerIconUrl('')).toBeUndefined()
    expect(providerIconUrl('   ')).toBeUndefined()
  })

  it('ignores non-string values coming from a registry payload', () => {
    expect(providerIconUrl(undefined)).toBeUndefined()
    expect(providerIconUrl(null)).toBeUndefined()
    expect(providerIconUrl(42)).toBeUndefined()
    expect(providerIconUrl({ href: 'https://cdn.example.com/logo.svg' })).toBeUndefined()
  })
})

describe('resolveProviderIcon', () => {
  const remote = 'https://cdn.example.com/icons/agent.svg'

  it('prefers the bundled brand glyph over the registry logo', () => {
    expect(resolveProviderIcon('muse-code', remote)).toEqual({ icon: MuseIcon })
    expect(resolveProviderIcon('claude-code', remote)).toEqual({ icon: ClaudeCodeIcon })
    expect(resolveProviderIcon('cline', remote)).toEqual({ icon: ClineIcon })
    expect(resolveProviderIcon('vllm', remote)).toEqual({ icon: VllmIcon })
  })

  it('uses the sanitized registry logo only when no brand glyph is known', () => {
    expect(resolveProviderIcon('totally-unknown-agent', remote)).toEqual({ icon: Network, remoteIconUrl: remote })
    expect(resolveProviderIcon('totally-unknown-agent', 'http://cdn.example.com/a.svg')).toEqual({ icon: Network })
    expect(resolveProviderIcon(undefined, remote)).toEqual({ icon: Network, remoteIconUrl: remote })
  })

  it('falls back to the generic network glyph when nothing is known', () => {
    expect(resolveProviderIcon('totally-unknown-agent')).toEqual({ icon: Network })
    expect(resolveProviderIcon(undefined)).toEqual({ icon: Network })
    expect(resolveProviderIcon('')).toEqual({ icon: Network })
  })
})
