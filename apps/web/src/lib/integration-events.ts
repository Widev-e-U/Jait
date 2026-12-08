export const INTEGRATION_ACCOUNTS_CHANGED = 'jait:integration-accounts-changed'

export function notifyIntegrationAccountsChanged() {
  window.dispatchEvent(new Event(INTEGRATION_ACCOUNTS_CHANGED))
}
