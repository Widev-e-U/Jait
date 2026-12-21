import { useSyncExternalStore } from 'react'
import { decodeJaitModelId, formatProviderLabel, providerTypeFromId } from '@jait/shared'
import { RemoteProviderLogo, providerIconFor, providerRemoteIconUrl } from '@/components/chat/provider-model-selector'
import { formatModelDisplayLabel } from '@/components/icons/model-labels'
import { TooltipHint } from '@/components/ui/tooltip'
import type { ChatPersona } from '@/lib/chat-persona'
import { getProviderSnapshot, subscribeToProviders } from '@/lib/provider-store'

export interface PersonaProviderDisplay {
  /** Provider name as shown in the composer provider select (exact account label when known). */
  providerLabel: string
  /** Short model text shown next to the provider, decoded from scoped Jait model ids. */
  modelLabel: string
  /** The exact stored provider/model pair, kept in the tooltip so shortening loses nothing. */
  rawLabel: string
  ariaLabel: string
}

/**
 * Display parts for a saved agent message's provider, mirroring the composer
 * provider select: provider label, then the (decoded) model. A Jait model id
 * hides its backend/instance/variant encoding; the sender header showed that
 * raw string, so the parts here decode it while rawLabel preserves it verbatim.
 */
export function personaProviderDisplay(
  persona: Pick<ChatPersona, 'providerId' | 'model'>,
  resolvedProviderName?: string,
): PersonaProviderDisplay {
  const providerLabel = resolvedProviderName?.trim()
    || formatProviderLabel(persona.providerId)
    || persona.providerId
  const rawModel = persona.model?.trim() ? persona.model : null
  const scoped = rawModel ? decodeJaitModelId(rawModel) : null
  const modelLabel = scoped
    ? scoped.backend + ' · ' + formatModelDisplayLabel(scoped.model)
    : rawModel ? formatModelDisplayLabel(rawModel) : 'Default'
  const rawLabel = persona.providerId + ' · ' + (rawModel ?? 'Default model')
  return {
    providerLabel,
    modelLabel,
    rawLabel,
    ariaLabel: 'Provider ' + providerLabel + ', model ' + modelLabel,
  }
}

/**
 * Composer-style provider/model readout for a persona message header: the
 * same 16px provider mark, label, divider and mono model text as the
 * provider select trigger (ProviderModelSelector), resolved from the
 * shared provider snapshot exactly like SessionChatIcon. Non-interactive;
 * the full stored provider/model pair stays available in the tooltip.
 */
export function PersonaProviderChip({ persona }: { persona: Pick<ChatPersona, 'providerId' | 'model'> }) {
  const entry = useSyncExternalStore(
    subscribeToProviders,
    () => getProviderSnapshot().providers.find((provider) => provider.id === persona.providerId),
    () => undefined,
  )
  const display = personaProviderDisplay(persona, entry?.name)
  const providerType = entry?.providerType ?? providerTypeFromId(persona.providerId)
  const Icon = providerIconFor(providerType, persona.providerId)
  const remoteIconUrl = providerRemoteIconUrl(providerType, persona.providerId, entry?.icon)

  return (
    <TooltipHint
      content={(
        <div className="space-y-1 py-0.5">
          <p className="font-medium">{display.providerLabel}</p>
          <p className="break-words text-muted-foreground">{display.modelLabel}</p>
          <p className="break-words border-t pt-1 text-[10px] text-muted-foreground">{display.rawLabel}</p>
        </div>
      )}
      contentClassName="provider-model-tooltip"
    >
      <span
        role="img"
        aria-label={display.ariaLabel}
        className="inline-flex min-w-0 max-w-full items-center gap-1.5"
      >
        {remoteIconUrl
          ? <RemoteProviderLogo url={remoteIconUrl} className="size-icon-md shrink-0" />
          : <Icon className="size-icon-md shrink-0" />}
        <span className="max-w-32 truncate text-foreground/90">{display.providerLabel}</span>
        <span className="hidden h-3 w-px shrink-0 bg-border sm:block" aria-hidden="true" />
        <span className="hidden max-w-36 truncate font-mono text-[11px] font-normal opacity-75 sm:block">{display.modelLabel}</span>
      </span>
    </TooltipHint>
  )
}
