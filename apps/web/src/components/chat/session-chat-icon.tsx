import { useMemo, useSyncExternalStore } from 'react'
import { providerTypeFromId } from '@jait/shared'
import { RemoteProviderLogo, providerIconFor, providerRemoteIconUrl } from '@/components/chat/provider-model-selector'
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
  // Registry-advertised logo (e.g. an ACP agent's `icon`) for providers with
  // no bundled brand glyph — the same fallback the provider selector uses, so
  // every selectable provider shows its real logo here instead of the generic
  // network icon, including providers added after this code was written.
  const providerIconUrlValue = useSyncExternalStore(
    subscribeToProviders,
    () => getProviderSnapshot().providers.find((provider) => provider.id === selection?.provider)?.icon,
    () => undefined,
  )
  if (!selection) return null

  const providerType = providerTypeFromId(selection.provider)
  const Icon = providerIconFor(providerType, selection.provider)
  const remoteIconUrl = providerRemoteIconUrl(providerType, selection.provider, providerIconUrlValue)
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
        {remoteIconUrl
          ? <RemoteProviderLogo url={remoteIconUrl} className="size-full" />
          : <Icon className="size-full" />}
      </span>
    </span>
    </TooltipHint>
  )
}
