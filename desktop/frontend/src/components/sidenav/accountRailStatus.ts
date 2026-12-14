import type { Account } from '../../types'

/** Use the same priority as the account rail's status icon. */
export function accountRailStatusKey(
  account: Pick<Account, 'needs_reconnect' | 'from_sync' | 'auth_type' | 'paused' | 'muted'>,
) {
  if (account.needs_reconnect === true) {
    if (account.from_sync && (account.auth_type === 'gmail_oauth' || account.auth_type === 'outlook_oauth')) {
      return 'sync.account.signInToFinish'
    }
    return 'settings.account.needsReconnect'
  }
  if (account.paused) return 'settings.account.paused'
  if (account.muted) return 'settings.account.muted'
  return null
}
