import type { ComponentType } from 'react'
import { Network, Route } from 'lucide-react'
// Direct Mono entrypoints avoid the default entrypoints' optional avatar/combine UI peers.
import Amp from '@lobehub/icons/es/Amp/components/Mono'
import Anthropic from '@lobehub/icons/es/Anthropic/components/Mono'
import Antigravity from '@lobehub/icons/es/Antigravity/components/Mono'
import Claude from '@lobehub/icons/es/Claude/components/Mono'
import ClaudeCode from '@lobehub/icons/es/ClaudeCode/components/Mono'
import Cline from '@lobehub/icons/es/Cline/components/Mono'
import Codex from '@lobehub/icons/es/Codex/components/Mono'
import Cursor from '@lobehub/icons/es/Cursor/components/Mono'
import DeepSeek from '@lobehub/icons/es/DeepSeek/components/Mono'
import Gemini from '@lobehub/icons/es/Gemini/components/Mono'
import GithubCopilot from '@lobehub/icons/es/GithubCopilot/components/Mono'
import Goose from '@lobehub/icons/es/Goose/components/Mono'
import Grok from '@lobehub/icons/es/Grok/components/Mono'
import Junie from '@lobehub/icons/es/Junie/components/Mono'
import Kimi from '@lobehub/icons/es/Kimi/components/Mono'
import Meta from '@lobehub/icons/es/Meta/components/Mono'
import Mistral from '@lobehub/icons/es/Mistral/components/Mono'
import Moonshot from '@lobehub/icons/es/Moonshot/components/Mono'
import Ollama from '@lobehub/icons/es/Ollama/components/Mono'
import OpenAI from '@lobehub/icons/es/OpenAI/components/Mono'
import OpenCode from '@lobehub/icons/es/OpenCode/components/Mono'
import OpenRouter from '@lobehub/icons/es/OpenRouter/components/Mono'
import Perplexity from '@lobehub/icons/es/Perplexity/components/Mono'
import Qwen from '@lobehub/icons/es/Qwen/components/Mono'
import Vllm from '@lobehub/icons/es/Vllm/components/Mono'
import Windsurf from '@lobehub/icons/es/Windsurf/components/Mono'
import Zhipu from '@lobehub/icons/es/Zhipu/components/Mono'

/**
 * Shared provider brand-icon library.
 *
 * Every known agent/provider maps to its real brand icon sourced from
 * `@lobehub/icons`. `providerBrandIcon` resolves an arbitrary provider id or
 * provider type (including dynamic ACP agent ids such as `github-copilot-cli`)
 * to the correct brand glyph, so the UI never falls back to the generic
 * network icon for a provider that has a real logo.
 */

export type ProviderIconComponent = ComponentType<{ size?: number; className?: string }>

/** Wrap a `@lobehub/icons` component so it renders at the selector's 16px size. */
const brand = (Icon: ComponentType<{ size?: number | string; className?: string }>): ProviderIconComponent => {
  const Wrapped = ({ size = 16, className }: { size?: number; className?: string }) => <Icon size={size} className={className} />
  Wrapped.displayName = (Icon as { displayName?: string }).displayName ?? 'ProviderBrandIcon'
  return Wrapped
}

// ---------------------------------------------------------------------------
// Custom glyphs for providers without an icon in `@lobehub/icons`.
// ---------------------------------------------------------------------------

export const JaitIcon = ({ size = 16, className }: { size?: number; className?: string }) => (
  <svg xmlns="http://www.w3.org/2000/svg" width={size} height={size} viewBox="0 0 1024 1024" className={className}>
    <path d="M318 372 L430 486 L318 600" fill="none" stroke="currentColor" strokeWidth="88" strokeLinecap="round" strokeLinejoin="round" />
    <path d="M610 258 L610 642 C610 734 549 796 455 796 C393 796 338 766 299 715" fill="none" stroke="currentColor" strokeWidth="88" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
)

// Pi (pi.dev) — official pixel-art "pi" wordmark, sourced from pi.dev/logo.svg
export const PiIcon = ({ size = 16, className }: { size?: number; className?: string }) => (
  <svg xmlns="http://www.w3.org/2000/svg" width={size} height={size} viewBox="0 0 800 800" fill="none" className={className}>
    <rect width="800" height="800" rx="150" fill="#09090b" />
    <path
      fill="#fff"
      fillRule="evenodd"
      d="M165.29 165.29H517.36V400H400V517.36H282.65V634.72H165.29ZM282.65 282.65V400H400V282.65Z"
    />
    <path fill="#fff" d="M517.36 400H634.72V634.72H517.36Z" />
  </svg>
)

// Muse Code (Meta) — official sparkle glyph from the ACP registry logo
// (cdn.agentclientprotocol.com/registry/v1/latest/muse-code.svg), drawn in
// currentColor so it follows the surrounding text colour like the Pi glyph.
export const MuseIcon = ({ size = 16, className }: { size?: number; className?: string }) => (
  <svg xmlns="http://www.w3.org/2000/svg" width={size} height={size} viewBox="0 0 24 24" className={className} aria-hidden="true">
    <path fill="currentColor" d="M9.12 5.39C9.87 5.39 10.39 5.85 10.39 6.72C10.39 7.59 10.23 8.77 10.02 10.34C9.88 11.54 9.65 13.08 9.54 13.76C9.77 13.32 10.3 12.31 10.39 12.11C11.5 9.87 12.67 7.87 13.01 7.33C13.45 6.6 13.9 6.32 14.47 6.32C15.21 6.32 15.62 6.91 15.62 7.87C15.62 8.62 15.51 9.95 15.36 11.34C15.29 11.95 15.18 13.21 15.1 14.05C15.82 12.77 17.15 10.41 17.69 9.59C18.15 8.87 18.62 8.41 19.29 8.41C19.88 8.41 20.46 8.78 20.43 9.8C20.36 11.31 20.15 14.53 20.05 16.01C20.85 14.83 21.55 13.7 21.9 13.12C22.23 12.57 22.55 12.11 23.15 12.11C23.66 12.11 24 12.45 24 13.02C24 13.59 23.59 14.29 23.23 14.92C22.87 15.55 22.16 16.59 21.73 17.13C21.32 17.65 21.03 17.97 20.75 18.18C20.41 18.46 20.06 18.61 19.54 18.61C19.08 18.61 18.7 18.46 18.44 18.18C18.16 17.89 18.03 17.46 18.01 16.94C18 16.41 18.06 15.44 18.15 14.58C18.23 13.57 18.33 12.61 18.4 11.96C17.68 13.28 16.17 16 15.49 17.07C14.83 18.12 14.52 18.48 13.82 18.48C13.11 18.48 12.82 17.99 12.8 17.23C12.79 16.41 13.39 11.58 13.61 9.88C13.24 10.64 12.43 12.34 11.93 13.36C11.42 14.41 10.55 16.17 9.94 17.2C9.5 17.94 8.98 18.48 8.24 18.48C7.5 18.48 7.16 17.9 7.16 17.08C7.16 16.26 7.3 15.05 7.57 13.39C7.66 12.79 8.17 9.58 8.4 8.16C8.08 8.66 7.6 9.42 7.27 9.87C6.9 10.37 6.6 10.57 6.18 10.57C5.93 10.57 5.72 10.45 5.57 10.31C5.39 10.14 5.28 9.9 5.28 9.64C5.28 9.27 5.38 8.95 5.87 8.29C6.37 7.58 6.95 6.82 7.45 6.3C8.02 5.71 8.51 5.39 9.12 5.39Z" />
    <path fill="currentColor" d="M0.98 6.3C1.54 6.3 1.85 6.63 2.31 7.32C2.76 8.01 4.16 10.1 4.62 10.82C5.04 11.49 5.22 11.81 5.22 12.29C5.22 12.76 4.97 13.23 4.51 14.03C4.05 14.74 2.76 16.77 2.31 17.46C1.85 18.15 1.53 18.48 0.97 18.48C0.35 18.48 0 18.01 0 17.54C0 17.08 0.27 16.76 0.59 16.28C1.22 15.35 2.71 13.06 3.18 12.39C2.69 11.66 1.08 9.29 0.61 8.58C0.29 8.1 0 7.72 0 7.24C0 6.76 0.35 6.3 0.98 6.3Z" />
  </svg>
)

// DeepAgents (multi-agent framework) has no dedicated brand icon — use a
// stack-of-agents glyph so it is distinct from the generic network fallback.
export const DeepAgentsIcon = ({ size = 16, className }: { size?: number; className?: string }) => (
  <svg xmlns="http://www.w3.org/2000/svg" width={size} height={size} viewBox="0 0 24 24" className={className}>
    <rect x="4" y="3" width="16" height="10" rx="2.5" fill="none" stroke="currentColor" strokeWidth="2" />
    <path d="M8 6h8M8 9h5" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
    <path d="M5 17h6a2 2 0 0 1 2 2v0a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v0a2 2 0 0 1 2-2Z" fill="none" stroke="currentColor" strokeWidth="2" />
    <path d="M14 19h5a2 2 0 0 1 2 2v0a2 2 0 0 1-2 2h-5a2 2 0 0 1-2-2v0a2 2 0 0 1 2-2Z" fill="none" stroke="currentColor" strokeWidth="2" />
  </svg>
)

// Kiro (AWS) — official ghost glyph from the ACP registry logo
// (cdn.agentclientprotocol.com/registry/v1/latest/kiro.svg).
export const KiroIcon = ({ size = 16, className }: { size?: number; className?: string }) => (
  <svg xmlns="http://www.w3.org/2000/svg" width={size} height={size} viewBox="0 0 32 32" className={className} aria-hidden="true">
    <path fill="currentColor" fillRule="evenodd" d="M17.383 5.422a7.556 7.556 0 0 1 6.008 3.805c.148.257.406.796.52 1.085.394 1 .632 2.157.769 3.75.035.38.05 1.965.023 2.407-.125 2.168-.625 4.183-1.515 6.078a9.77 9.77 0 0 1-.801 1.437c-.93 1.305-2.320 2.332-3.480 2.570-.895.184-1.602-.1-2.048-.827a3.420 3.420 0 0 1-.25-.528c-.035-.097-.062-.129-.086-.09-.003.008-.09.075-.191.153-.95.722-2.02 1.175-3.059 1.293-.273.03-.859.023-1.085-.016-.715-.121-1.286-.441-1.649-.93a2.563 2.563 0 0 1-.328-.632c-.117-.36-.156-.813-.117-1.227.054-.55.226-1.184.484-1.766a.48.48 0 0 0 .043-.117 2.11 2.11 0 0 0-.137.055c-.363.16-.898.305-1.308.351-.844.098-1.426-.14-1.715-.699-.106-.203-.149-.39-.16-.676-.008-.261.008-.43.066-.656.059-.23.121-.367.403-.89.382-.72.492-.946.636-1.348.328-.899.48-1.723.688-3.754.148-1.469.254-2.14.433-2.766.028-.09.078-.277.114-.414.796-3.074 3.113-5.183 6.148-5.601.129-.016.309-.04.399-.047.238-.016.96-.02 1.195 0ZM16.754 11.336a.815.815 0 0 0-.375.219c-.176.18-.293.441-.356.804-.039.235-.058.602-.039.868.028.406.082.64.204.894.128.262.304.426.546.496.106.031.383.031.5 0 .422-.113.703-.531.801-1.191a4.822 4.822 0 0 0-.012-.95c-.062-.378-.183-.675-.359-.863a.808.808 0 0 0-.648-.293.804.804 0 0 0-.262.016ZM20.375 11.328a1.01 1.01 0 0 0-.363.188c-.164.144-.293.402-.364.718-.05.23-.07.426-.07.743 0 .32.02.511.07.742.11.496.352.808.688.898.121.031.379.031.5 0 .402-.105.68-.5.781-1.11.035-.198.047-.648.024-.87-.063-.63-.293-1.059-.649-1.23a1.513 1.513 0 0 0-.219-.079 1.362 1.362 0 0 0-.398 0Z" />
  </svg>
)

// Auggie (Augment Code) — official glyph from the ACP registry logo
// (cdn.agentclientprotocol.com/registry/v1/latest/auggie.svg).
export const AuggieIcon = ({ size = 16, className }: { size?: number; className?: string }) => (
  <svg xmlns="http://www.w3.org/2000/svg" width={size} height={size} viewBox="0 0 16 16" fill="none" className={className} aria-hidden="true">
    <path fill="currentColor" d="M9.972 13.193h2.577q.187 0 .277-.09t.091-.294V10.47q0-.324.133-.59.135-.27.36-.424a1 1 0 0 1 .099-.06 1 1 0 0 1-.1-.058 1.1 1.1 0 0 1-.359-.424 1.3 1.3 0 0 1-.133-.59v-2.33q0-.202-.091-.293t-.277-.089H9.972a.38.38 0 0 1-.294-.124.4.4 0 0 1-.108-.281q.002-.176.131-.293a.46.46 0 0 1 .313-.111h2.775c.36 0 .642.097.836.288q.293.29.294.832V8.24q0 .39.152.562.148.168.555.178a.4.4 0 0 1 .27.128.41.41 0 0 1 .104.287.44.44 0 0 1-.1.282.34.34 0 0 1-.277.132c-.266.006-.452.066-.55.177q-.151.174-.152.573v2.318c0 .235-.043.44-.128.607a.85.85 0 0 1-.389.387 1.3 1.3 0 0 1-.534.124V14h-2.854a.45.45 0 0 1-.315-.118.38.38 0 0 1-.129-.286q0-.164.109-.282a.38.38 0 0 1 .293-.123zM1.103 9.108a.4.4 0 0 1 .276-.128q.4-.008.55-.177.15-.173.151-.562V5.923q.002-.543.294-.832c.195-.191.477-.288.836-.288h2.775q.188 0 .313.111a.37.37 0 0 1 .131.293.4.4 0 0 1-.108.281.38.38 0 0 1-.293.123H3.45q-.186 0-.277.09t-.092.292v2.33c0 .213-.044.413-.133.59a1.1 1.1 0 0 1-.359.424 1 1 0 0 1 .1.059 1 1 0 0 1 .1.059q.225.156.359.423t.133.59v2.34q0 .203.092.293.088.09.277.089h2.577a.38.38 0 0 1 .294.123q.108.12.108.281a.38.38 0 0 1-.13.286.45.45 0 0 1-.314.118l-2.775-.003a1.4 1.4 0 0 1-.613-.126.87.87 0 0 1-.388-.387 1.34 1.34 0 0 1-.129-.608v-2.318q0-.4-.151-.572-.151-.168-.55-.177a.35.35 0 0 1-.278-.132.42.42 0 0 1-.102-.28q0-.173.103-.287" />
    <path fill="currentColor" d="M5.437 10.36a.986.986 0 0 1-.994-.975c0-.538.446-.976.994-.976s.994.438.994.976a.986.986 0 0 1-.994.976M10.562 8.41c.548 0 .994.437.994.975a.986.986 0 0 1-.994.976.986.986 0 0 1-.994-.976c0-.538.446-.976.994-.976M8.74 2c.37 0 .446.15.446.275v.034q0 .034-.009.201-.01.162-.017.549-.018.378-.044 1.06c0 .106-.065.233-.375.233-.311 0-.376-.126-.376-.23l-.07-1.835v-.003c0-.13.078-.284.446-.284M7.256 2c.369 0 .446.15.446.275v.034q0 .034-.01.201-.007.162-.017.549-.017.378-.043 1.06c0 .106-.065.233-.376.233-.31 0-.375-.126-.375-.23l-.07-1.835v-.003C6.81 2.154 6.887 2 7.256 2" />
  </svg>
)

// Factory Droid — official aperture glyph from the ACP registry logo
// (cdn.agentclientprotocol.com/registry/v1/latest/factory-droid.svg).
export const DroidIcon = ({ size = 16, className }: { size?: number; className?: string }) => (
  <svg xmlns="http://www.w3.org/2000/svg" width={size} height={size} viewBox="0 0 900 900" fill="none" className={className} aria-hidden="true">
    <path fill="currentColor" d="M622.037 192.524a10.58 10.58 0 0 1-4.056-2.001 10.573 10.573 0 0 1-3.98-7.89 10.595 10.595 0 0 1 .804-4.452c20.214-49.194 29.134-88.555 14.74-105.033-38.123-43.716-191.004 43.219-239.75 72.663a10.596 10.596 0 0 1-10.841.041 10.576 10.576 0 0 1-4.396-5.07c-20.491-49.089-42.031-83.233-63.865-84.714-57.871-3.96-104.516 165.624-118.17 220.895a10.574 10.574 0 0 1-1.993 4.057 10.572 10.572 0 0 1-7.884 3.977 10.586 10.586 0 0 1-4.447-.802c-49.194-20.215-88.572-29.134-105.033-14.74-43.717 38.123 43.202 191.005 72.644 239.75a10.553 10.553 0 0 1 1.454 4.279 10.573 10.573 0 0 1-6.481 10.958c-49.072 20.491-83.216 42.031-84.715 63.864-3.944 57.871 165.624 104.516 220.913 118.171a10.566 10.566 0 0 1 5.658 3.601 10.57 10.57 0 0 1 2.355 6.281 10.58 10.58 0 0 1-.799 4.442c-20.214 49.194-29.134 88.572-14.739 105.033 38.121 43.717 191.021-43.202 239.767-72.644a10.566 10.566 0 0 1 15.238 5.027c20.489 49.072 42.013 83.216 63.862 84.715 57.871 3.944 104.516-165.624 118.153-220.913a10.603 10.603 0 0 1 9.895-8.021 10.566 10.566 0 0 1 4.449.808c49.193 20.214 88.553 29.116 105.032 14.738 43.718-38.121-43.219-191.022-72.663-239.767a10.602 10.602 0 0 1 1.326-12.655 10.604 10.604 0 0 1 3.703-2.582c49.089-20.49 83.233-42.031 84.714-63.863 3.96-57.871-165.624-104.516-220.895-118.153Zm-66.394-55.478c11.123 19.938-46.196 152.797-88.83 245.724a8.36 8.36 0 0 1-8.239 4.855 8.374 8.374 0 0 1-7.412-6.043c-17.219-60.42-36.899-131.411-57.957-191.675a10.557 10.557 0 0 1 4.924-12.759c52.586-28.721 142.568-66.86 157.514-40.102ZM303.635 153.49c21.953 6.233 75.365 140.709 110.92 236.564a8.364 8.364 0 0 1-2.394 9.249 8.364 8.364 0 0 1-9.504.978c-54.943-30.493-119.013-66.824-176.522-94.546a10.565 10.565 0 0 1-5.528-12.501c16.926-57.44 53.532-148.095 83.028-139.744ZM137.064 343.322c19.921-11.123 152.795 46.197 245.707 88.83a8.369 8.369 0 0 1-1.189 15.652c-60.401 17.219-131.411 36.899-191.675 57.957a10.552 10.552 0 0 1-12.742-4.925c-28.668-52.584-66.876-142.568-40.101-157.514Zm16.443 252.009c6.217-21.953 140.709-75.365 236.564-110.921a8.368 8.368 0 0 1 10.227 11.898c-30.511 54.945-66.842 119.014-94.563 176.507a10.548 10.548 0 0 1-5.229 5.075 10.544 10.544 0 0 1-7.271.468c-57.441-16.822-148.095-53.531-139.728-83.027ZM343.34 761.902c-11.14-19.922 46.197-152.796 88.829-245.707a8.383 8.383 0 0 1 5.713-4.66 8.38 8.38 0 0 1 7.182 1.664 8.371 8.371 0 0 1 2.758 4.184c17.217 60.403 36.898 131.412 57.957 191.675a10.558 10.558 0 0 1-4.942 12.743c-52.568 28.668-142.568 66.875-157.445 40.101h-.052Zm252.009-16.443c-21.971-6.216-75.383-140.709-110.939-236.564a8.37 8.37 0 0 1 11.916-10.228c54.926 30.494 119.014 66.842 176.506 94.563a10.538 10.538 0 0 1 5.527 12.502c-16.909 57.526-53.515 148.094-83.01 139.727Zm166.57-189.834c-19.938 11.141-152.796-46.197-245.724-88.83a8.367 8.367 0 0 1-2.993-12.892 8.378 8.378 0 0 1 4.182-2.759c60.419-17.218 131.41-36.899 191.675-57.958a10.577 10.577 0 0 1 12.758 4.943c28.652 52.568 66.86 142.569 40.102 157.496Zm-16.444-252.009c-6.232 21.971-140.709 75.383-236.562 110.94a8.371 8.371 0 0 1-10.229-11.917c30.495-54.926 66.825-119.012 94.547-176.505a10.555 10.555 0 0 1 12.5-5.528c57.441 16.909 148.096 53.516 139.744 83.01Z" />
  </svg>
)

// OmniRoute (local model router) has no brand glyph in `@lobehub/icons` —
// a route glyph keeps it distinct from the generic network fallback.
export const OmniRouteIcon: ProviderIconComponent = ({ size = 16, className }: { size?: number; className?: string }) => (
  <Route size={size} className={className} aria-hidden="true" />
)

// ---------------------------------------------------------------------------
// Brand icons (individually exported for direct use in provider definitions).
// ---------------------------------------------------------------------------

export const OpenAIIcon = brand(OpenAI)
export const OpenCodeIcon = brand(OpenCode)
export const ClaudeIcon = brand(Claude)
export const ClaudeCodeIcon = brand(ClaudeCode)
export const CodexIcon = brand(Codex)
export const CursorIcon = brand(Cursor)
export const GeminiIcon = brand(Gemini)
export const GithubCopilotIcon = brand(GithubCopilot)
export const AnthropicIcon = brand(Anthropic)
export const AntigravityIcon = brand(Antigravity)
export const DeepSeekIcon = brand(DeepSeek)
export const GrokIcon = brand(Grok)
export const KimiIcon = brand(Kimi)
export const MetaIcon = brand(Meta)
export const MistralIcon = brand(Mistral)
export const MoonshotIcon = brand(Moonshot)
export const OllamaIcon = brand(Ollama)
export const OpenRouterIcon = brand(OpenRouter)
export const PerplexityIcon = brand(Perplexity)
export const QwenIcon = brand(Qwen)
export const WindsurfIcon = brand(Windsurf)
export const ZhipuIcon = brand(Zhipu)
export const AmpIcon = brand(Amp)
export const ClineIcon = brand(Cline)
export const GooseIcon = brand(Goose)
export const JunieIcon = brand(Junie)
export const VllmIcon = brand(Vllm)

const BRAND_ACCENT_CLASSES: Array<{ test: RegExp; className: string }> = [
  { test: /muse[-_\s]?code|(^|[-_\s/])muse([-_\s/]|$)/, className: 'text-sky-600 dark:text-sky-400' },
  { test: /claude[-_]?code|claudecode|claude|anthropic/, className: 'text-orange-600 dark:text-orange-400' },
  { test: /codex/, className: 'text-indigo-600 dark:text-indigo-400' },
  { test: /deepseek/, className: 'text-blue-700 dark:text-blue-400' },
  { test: /gemini|google|vertex|antigravity|pi[-_]?gemini/, className: 'text-blue-600 dark:text-blue-400' },
  { test: /kimi|moonshot/, className: 'text-violet-600 dark:text-violet-400' },
  { test: /mistral/, className: 'text-amber-600 dark:text-amber-400' },
  { test: /perplexity/, className: 'text-teal-600 dark:text-teal-400' },
  { test: /qwen|tongyi/, className: 'text-purple-600 dark:text-purple-400' },
  { test: /zhipu|chatglm|glm/, className: 'text-sky-600 dark:text-sky-400' },
  { test: /(^|[-_\s/])cline([-_\s/]|$)/, className: 'text-violet-600 dark:text-violet-400' },
  { test: /goose/, className: 'text-sky-600 dark:text-sky-400' },
  { test: /(^|[-_\s/])amp([-_\s/]|$)|ampcode/, className: 'text-amber-600 dark:text-amber-400' },
  { test: /kiro/, className: 'text-purple-600 dark:text-purple-400' },
  { test: /droid|factory/, className: 'text-emerald-600 dark:text-emerald-400' },
  { test: /auggie|augment/, className: 'text-rose-600 dark:text-rose-400' },
  { test: /junie/, className: 'text-green-600 dark:text-green-400' },
  { test: /vllm/, className: 'text-cyan-600 dark:text-cyan-400' },
  { test: /omniroute|omni[-_]?route/, className: 'text-indigo-600 dark:text-indigo-400' },
]

/** Tint the same brand glyph used for read chats when a chat is unread. */
export function providerBrandAccentClass(idOrType: string | undefined | null): string {
  const key = idOrType?.trim().toLowerCase() ?? ''
  return BRAND_ACCENT_CLASSES.find(({ test }) => test.test(key))?.className ?? 'text-primary'
}

/**
 * Ordered provider-id/type → icon matchers. The first matching pattern wins, so
 * more specific patterns (e.g. `claude-code`, `github-copilot`) must precede
 * broader ones (`claude`, `codex`). Matchers are applied against a normalized
 * lowercase provider id/type.
 */
const MATCHERS: Array<{ test: RegExp; icon: ProviderIconComponent }> = [
  { test: /^auto$/, icon: JaitIcon },
  { test: /(^|[-_/])jait([-_/]|$)|^jait$/, icon: JaitIcon },
  // Muse Code ships under two ids: the bundled ACP definition `muse` and the
  // registry/account type `muse-code` (account ids `muse-code-<uuid>` space
  // is stripped to the type before matching in most callers, but id-shaped
  // values reach here too). Anchor `muse` to a token boundary so unrelated
  // ids merely containing the letters never match.
  { test: /muse[-_\s]?code|(^|[-_\s/])muse([-_\s/]|$)/, icon: MuseIcon },
  { test: /opencode|open[-_]?code/, icon: OpenCodeIcon },
  { test: /copilot/, icon: GithubCopilotIcon },
  { test: /claude[-_]?code|claudecode/, icon: ClaudeCodeIcon },
  { test: /anthropic/, icon: AnthropicIcon },
  { test: /claude/, icon: ClaudeIcon },
  { test: /codex/, icon: CodexIcon },
  { test: /cursor/, icon: CursorIcon },
  { test: /windsurf|codeium/, icon: WindsurfIcon },
  // ACP registry agents. `cline` and `amp` are token-anchored so unrelated
  // ids merely containing those letters (e.g. "decline", "example") never
  // claim their glyphs.
  { test: /(^|[-_\s/])cline([-_\s/]|$)/, icon: ClineIcon },
  { test: /goose/, icon: GooseIcon },
  { test: /(^|[-_\s/])amp([-_\s/]|$)|ampcode/, icon: AmpIcon },
  { test: /kiro/, icon: KiroIcon },
  { test: /droid|factory/, icon: DroidIcon },
  { test: /auggie|augment/, icon: AuggieIcon },
  { test: /junie/, icon: JunieIcon },
  { test: /deepseek/, icon: DeepSeekIcon },
  { test: /grok|xai|x-ai/, icon: GrokIcon },
  { test: /kimi/, icon: KimiIcon },
  { test: /moonshot/, icon: MoonshotIcon },
  { test: /mistral/, icon: MistralIcon },
  { test: /ollama/, icon: OllamaIcon },
  { test: /perplexity/, icon: PerplexityIcon },
  { test: /openrouter/, icon: OpenRouterIcon },
  { test: /qwen|tongyi/, icon: QwenIcon },
  { test: /zhipu|chatglm|glm/, icon: ZhipuIcon },
  { test: /antigravity/, icon: AntigravityIcon },
  // `pi-gemini` must precede both the broader `gemini` and `pi` matchers.
  { test: /pi[-_]?gemini/, icon: GeminiIcon },
  { test: /gemini|google|vertex/, icon: GeminiIcon },
  { test: /deepagents|deep[-_]?agents/, icon: DeepAgentsIcon },
  { test: /(^|[-_/])pi([-_/]|$)/, icon: PiIcon },
  { test: /vllm/, icon: VllmIcon },
  { test: /omniroute|omni[-_]?route/, icon: OmniRouteIcon },
  // Meta/Llama model families (served via Ollama and other backends).
  { test: /llama|(^|[-_/])meta([-_/]|$)/, icon: MetaIcon },
  { test: /openai|open[-_]?ai/, icon: OpenAIIcon },
]

/**
 * Resolve the brand icon for a provider id or provider type. Returns `null`
 * when no brand icon is known, letting callers decide on a generic fallback.
 */
const PROVIDER_ACCOUNT_UUID_SUFFIX = /-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/

export function providerBrandIcon(idOrType: string | undefined | null): ProviderIconComponent | null {
  if (!idOrType) return null
  const rawKey = idOrType.trim().toLowerCase()
  if (!rawKey) return null
  // Account ids append a uuid to the provider type (`muse-code-<uuid>`);
  // match on the type alone first so token-anchored matchers never depend
  // on what follows the type segment.
  const key = rawKey.replace(PROVIDER_ACCOUNT_UUID_SUFFIX, '')
  for (const candidate of key === rawKey ? [rawKey] : [key, rawKey]) {
    for (const { test, icon } of MATCHERS) {
      if (test.test(candidate)) return icon
    }
  }
  return null
}

/** Resolve the brand icon for a provider, falling back to the generic network icon. */
export function providerIcon(idOrType: string | undefined | null): ProviderIconComponent {
  return providerBrandIcon(idOrType) ?? Network
}

/**
 * Sanitize a provider-advertised logo URL.
 *
 * Agent registries (for example ACP agents) may advertise an `icon` URL. Only
 * absolute `https:` URLs are accepted: `javascript:`, `data:`, `http:` and
 * relative values are rejected so a malicious or misconfigured provider cannot
 * inject script or leak over plaintext. Returns `undefined` when unusable.
 */
export function providerIconUrl(value: unknown): string | undefined {
  if (typeof value !== 'string') return undefined
  const trimmed = value.trim()
  if (!trimmed) return undefined
  let parsed: URL
  try {
    parsed = new URL(trimmed)
  } catch {
    return undefined
  }
  if (parsed.protocol !== 'https:') return undefined
  if (!parsed.hostname) return undefined
  return parsed.href
}

/**
 * The one icon resolution every provider surface shares (usage modal tiles,
 * provider selector, session rows): bundled brand glyph first, then the
 * registry-advertised remote logo, then the generic network fallback. When
 * `remoteIconUrl` is set, render that logo instead of `icon`.
 */
export interface ProviderIconResolution {
  icon: ProviderIconComponent
  remoteIconUrl?: string
}

export function resolveProviderIcon(
  idOrType: string | undefined | null,
  iconUrl?: unknown,
): ProviderIconResolution {
  const brandIcon = providerBrandIcon(idOrType)
  if (brandIcon) return { icon: brandIcon }
  const remoteIconUrl = providerIconUrl(iconUrl)
  return remoteIconUrl ? { icon: Network, remoteIconUrl } : { icon: Network }
}
