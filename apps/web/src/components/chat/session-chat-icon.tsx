import { useMemo, useSyncExternalStore } from 'react'
import { providerTypeFromId } from '@jait/shared'
import { providerIconFor } from '@/components/chat/provider-model-selector'
import { providerBrandAccentClass } from '@/components/icons/provider-icons'
import { formatSessionChatSelectionLabel, parseSessionChatSelection, type SessionChatSelection } from '@/lib/session-chat-selection'
import { TooltipHint } from '@/components/ui/tooltip'
import { getProviderSnapshot, subscribeToProviders } from '@/lib/provider-store'

/**
 * Provider-logo badge for a chat's last-used provider/model/mode. Shows the
 * same provider icon used in the provider/model selector (NOT a model-derived
 * icon, so e.g. a Jait chat running a deepseek model shows the Jait logo, not
 * DeepSeek). Hover for provider · model · mode.
 */
export function SessionChatIcon({ metadata, unread = false, fallback }: {
  metadata: string | null
  unread?: boolean
  fallback?: SessionChatSelection
}) {
  const selection = useMemo(() => parseSessionChatSelection(metadata), [metadata]) ?? fallback
  const providerName = useSyncExternalStore(
    subscribeToProviders,
    () => getProviderSnapshot().providers.find((provider) => provider.id === selection?.provider)?.name,
    () => undefined,
  )
  if (!selection) return null

  const providerType = providerTypeFromId(selection.provider)
  const Icon = providerIconFor(providerType, selection.provider)
  const iconColor = unread ? providerBrandAccentClass(selection.provider || providerType) : 'text-muted-foreground opacity-55'
  const selectionLabel = formatSessionChatSelectionLabel(selection, providerName)

  return (
    <TooltipHint content={selectionLabel}>
    <span
      role="img"
      aria-label={selectionLabel}
      className={`inline-flex size-icon-md shrink-0 items-center justify-center ${iconColor}`}
    >
      <span aria-hidden="true" className="pointer-events-none inline-flex size-full">
        <Icon className="size-full" />
      </span>
    </span>
    </TooltipHint>
  )
}
