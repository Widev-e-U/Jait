// Fixed targets only. Never pass tool-supplied selectors, labels or credentials to the guide.
const preferences = {
  chatStreamingAction: ['general', 'chat-streaming-action', 'Chat behavior', 'chat_streaming_action'],
  defaultChatRuntimeMode: ['general', 'default-chat-runtime-mode', 'Default chat access', 'default_chat_runtime_mode'],
  defaultAgentSandbox: ['general', 'default-agent-sandbox', 'Agent shell sandbox', 'default_agent_sandbox'],
  theme: ['general', 'account-theme', 'Theme', 'theme'],
  sttProvider: ['voice', 'stt-provider', 'Speech recognition', 'stt_provider'],
  jaitBackend: ['api', 'jait-backend', 'Fallback backend', 'jait_backend'],
} as const

export function preferenceChange(args: unknown) {
  if (!args || typeof args !== 'object') return
  const fields = Object.keys(args).filter(key => Object.hasOwn(preferences, key)) as (keyof typeof preferences)[]
  if (!fields.length) return
  const [tab, id, label] = preferences[fields[0]]
  const checks = fields.map(key => [preferences[key][3], (args as Record<string, unknown>)[key]] as const)
  return {
    tab, id, label: fields.length === 1 ? label : label + ' and ' + (fields.length - 1) + ' more',
    matches: (saved: object | null) => !!saved && checks.every(([key, value]) =>
      (typeof value === 'string' || typeof value === 'boolean') && Reflect.get(saved, key) === value),
  }
}

export type SettingsEvent = (session: string, event: Record<string, unknown>) => void
