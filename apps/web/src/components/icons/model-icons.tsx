/**
 * Model icons.
 *
 * Glyphs come exclusively from the shared brand library in
 * `provider-icons.tsx` — the same mapping the usage modal, provider selector
 * and settings use — so a model family never shows a different glyph than
 * its provider. This module only adds the model-name → brand lookup on top.
 */

import {
  providerIcon,
  AnthropicIcon,
  ClaudeIcon,
  CodexIcon,
  DeepSeekIcon,
  GeminiIcon,
  GrokIcon,
  MetaIcon,
  MistralIcon,
  OllamaIcon,
  OpenAIIcon,
  QwenIcon,
} from './provider-icons'
export { JaitIcon } from './provider-icons'
import { formatModelDisplayLabel } from './model-labels'

// Alias Meta as Llama for clarity
const Llama = MetaIcon

export type ProviderType = 'openai' | 'anthropic' | 'ollama' | 'local'

export interface ModelIconProps {
  provider: string
  model?: string
  size?: number
  className?: string
}

// Map model names to their brand icons (shared library glyphs only).
// `codex` models use the Codex glyph — the same one the provider mapping
// assigns to the codex provider — instead of the generic OpenAI glyph.
const MODEL_ICONS: Record<string, React.ComponentType<{ size?: number; className?: string }>> = {
  // OpenAI models
  'gpt-4': OpenAIIcon,
  'gpt-4o': OpenAIIcon,
  'gpt-4-turbo': OpenAIIcon,
  'gpt-5': OpenAIIcon,
  'gpt-3.5-turbo': OpenAIIcon,
  'o1': OpenAIIcon,
  'o1-mini': OpenAIIcon,
  'o1-preview': OpenAIIcon,
  'codex': CodexIcon,

  // Anthropic models
  'claude-3': ClaudeIcon,
  'claude-3-opus': ClaudeIcon,
  'claude-3-sonnet': ClaudeIcon,
  'claude-sonnet': ClaudeIcon,
  'claude-3-haiku': ClaudeIcon,
  'claude-2': ClaudeIcon,

  // Qwen models (Ollama)
  'qwen': QwenIcon,
  'qwen2': QwenIcon,
  'qwen2.5': QwenIcon,
  'qwen3': QwenIcon,

  // Llama models
  'llama': Llama,
  'llama2': Llama,
  'llama3': Llama,
  'llama3.1': Llama,
  'llama3.2': Llama,

  // Mistral / Dolphin (dolphin fine-tunes of Mistral)
  'mistral': MistralIcon,
  'mixtral': MistralIcon,
  'dolphin': MistralIcon,
  'dolphin-mistral': MistralIcon,
  'dolphin-mistral-nemo': MistralIcon,

  // DeepSeek
  'deepseek': DeepSeekIcon,
  'deepseek-coder': DeepSeekIcon,

  // Gemini
  'gemini': GeminiIcon,
  'gemini-pro': GeminiIcon,

  // Grok
  'grok': GrokIcon,
}

/**
 * Get the appropriate icon component for a model
 */
export function getModelIcon(provider: string, model?: string): React.ComponentType<{ size?: number; className?: string }> {
  if (model) {
    // Try exact match first
    if (MODEL_ICONS[model]) {
      return MODEL_ICONS[model]
    }
    
    // Try prefix match (e.g., "qwen3:14b" matches "qwen3")
    const modelBase = model.split(':')[0].toLowerCase()
    // Strip org prefix like "CognitiveComputations/"
    const modelName = modelBase.includes('/') ? modelBase.split('/').pop()! : modelBase
    for (const [key, icon] of Object.entries(MODEL_ICONS)) {
      if (modelName.startsWith(key.toLowerCase()) || key.toLowerCase().startsWith(modelName)) {
        return icon
      }
    }
  }
  
  // Fall back to provider icon
  return providerIcon(provider)
}

/**
 * Model icon component
 */
export function ModelIcon({ provider, model, size = 20, className }: ModelIconProps) {
  const IconComponent = getModelIcon(provider, model)
  return <IconComponent size={size} className={className} />
}

/**
 * Provider name display
 */
export function getProviderDisplayName(provider: ProviderType): string {
  const names: Record<ProviderType, string> = {
    openai: 'OpenAI',
    anthropic: 'Anthropic',
    ollama: 'Ollama',
    local: 'Local',
  }
  return names[provider] || provider
}

/**
 * Get model display name (without version tags)
 */
export function getModelDisplayName(model: string): string {
  // Strip org prefix like "CognitiveComputations/"
  const withoutOrg = model.includes('/') ? model.split('/').pop()! : model
  // Remove version suffixes like ":14b", ":latest"
  const parts = withoutOrg.split(':')
  const baseName = parts[0]
  const version = parts[1]
  
  // Capitalize and format
  const formatted = baseName
    .split(/[-_]/)
    .map(word => word.charAt(0).toUpperCase() + word.slice(1))
    .join(' ')
  
  if (version && !['latest', 'stable'].includes(version.toLowerCase())) {
    return formatModelDisplayLabel(`${formatted} ${version.toUpperCase()}`)
  }
  
  return formatModelDisplayLabel(formatted)
}

// Back-compat aliases for the raw lobe names, backed by the shared glyphs.
export {
  OpenAIIcon as OpenAI,
  AnthropicIcon as Anthropic,
  OllamaIcon as Ollama,
  ClaudeIcon as Claude,
  QwenIcon as Qwen,
  MetaIcon as Meta,
  MetaIcon as Llama,
  MistralIcon as Mistral,
  DeepSeekIcon as DeepSeek,
  GeminiIcon as Gemini,
  GrokIcon as Grok,
  formatModelDisplayLabel,
}
