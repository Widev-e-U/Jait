import type { ProviderAuthInfo } from '@jait/shared'
import type { ProviderAccount, ProviderAccountType, ProviderInfo } from '@/lib/agents-api'

export function shouldShowProviderLoginAction(auth?: ProviderAuthInfo, loading = false): boolean {
  // While a probe/refresh is running the auth state is not settled yet
  // (unknown/null can flip to authenticated when it lands), so the login
  // button must stay hidden instead of flashing for signed-in providers.
  return Boolean(auth?.login) && auth?.authenticated !== true && !loading
}

/** Match a remote status to its account without letting an earlier same-type row win. */
export function findRemoteProviderAccount(
  accounts: ProviderAccount[],
  nodeId: string,
  providerId: string,
  providerType: string,
): ProviderAccount | undefined {
  const nodeAccounts = accounts.filter((account) => (account.nodeId || 'gateway') === nodeId)
  const exactAccount = nodeAccounts.find((account) => account.id === providerId)
  if (exactAccount) return exactAccount
  const typeAccounts = nodeAccounts.filter((account) => account.providerType === providerType)
  return typeAccounts.length === 1 ? typeAccounts[0] : undefined
}

/** Saved accounts must remain manageable even when their agent cannot start. */
export function getGatewayProviderAccounts(
  providers: ProviderInfo[],
  accounts: ProviderAccount[],
  types: ProviderAccountType[],
): ProviderInfo[] {
  const configuredIds = new Set(
    accounts.filter((account) => (account.nodeId || 'gateway') === 'gateway').map((account) => account.id),
  )
  const rows = providers.filter((provider) => {
    if ((provider.nodeId ?? 'gateway') !== 'gateway' || provider.id === 'jait') return false
    const auth = provider.auth
    return configuredIds.has(provider.id)
      || Boolean(auth && (auth.login || auth.logout || auth.authenticated !== null))
  })
  const rowIds = new Set(rows.map((provider) => provider.id))
  for (const account of accounts) {
    if ((account.nodeId || 'gateway') !== 'gateway' || rowIds.has(account.id)) continue
    const type = types.find((candidate) => candidate.providerType === account.providerType)
    rows.push({
      id: account.id,
      providerType: account.providerType,
      name: `${type?.name ?? account.providerType} — ${account.label}`,
      description: type?.description ?? '',
      available: false,
      unavailableReason: 'Provider is unavailable. Refresh providers or remove this account.',
      nodeId: 'gateway',
      nodeName: 'Gateway',
      modes: [],
    })
  }
  return rows
}
