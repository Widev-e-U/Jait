import { decodeJaitModelId } from '@jait/shared'

/** OpenCode-style `#variant` suffixes (mirrors the gateway's JAIT_MODEL_VARIANTS). */
const JAIT_MODEL_VARIANT_SUFFIX = /(?:%23|#)(minimal|low|medium|high|xhigh|max)$/i

export function formatModelDisplayLabel(model: string): string {
  let label = model.trim()
  // A saved jait model id carries the model URI-encoded after the backend and
  // instance segments (e.g. `jait://opencode-go/<instance>/muse-ember-1.1-free%23max`).
  // Show just the decoded model instead of the raw encoded id.
  const decoded = decodeJaitModelId(label)
  if (decoded) label = decoded.model
  // Render a trailing `#variant` (or leftover `%23variant`) as a parenthesised
  // effort suffix, matching the `[effort]` convention below.
  label = label.replace(JAIT_MODEL_VARIANT_SUFFIX, ' ($1)')
  return label.replace(/\s*\[([^\]]+)\]\s*$/, ' ($1)')
}
