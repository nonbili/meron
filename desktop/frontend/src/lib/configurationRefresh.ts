import { invoke } from './bridge'
import { accounts$ } from '../states/accounts'
import { hydrateSettings, settingWrites, settingWritesLanded, WRITE_SESSION } from '../states/settings'
import type { Account } from '../types'

// Track each key separately: a later account-only event must not discard an
// earlier signature refresh, while a stale read of the same key must not win.
export function configurationRefresh() {
  let active = true
  let revision = 0
  let accountRevision = 0
  const versions = new Map<string, number>()
  return {
    dispose() {
      active = false
    },
    async refresh(detail?: { keys?: string[]; session?: string }) {
      // Our own setting is already current in memory. Reading it back can
      // overwrite a newer local edit whose write is still in flight.
      if (detail?.session === WRITE_SESSION) return
      const current = ++revision
      const keys = detail?.keys || []
      if (!keys.length) {
        const currentAccount = ++accountRevision
        const accounts = await invoke<{ accounts: Account[] }>('account.list')
        if (!active || currentAccount !== accountRevision) return
        // account.list returns [] while the engine restarts. MCP configuration
        // events never delete accounts, so an empty result cannot clear them.
        if (accounts.accounts.length || !accounts$.get().length) accounts$.set(accounts.accounts)
        return
      }
      keys.forEach((key) => versions.set(key, current))
      // A setting edited here keeps the edit: the read waits for the writes
      // already sent, and one sent meanwhile drops what it read of that key.
      const writes = new Map(keys.map((key) => [key, settingWrites(key)]))
      await settingWritesLanded(keys)
      if (!active) return
      const settings = await invoke<{ prefs?: Record<string, unknown> }>('app.prefsGet', { keys })
      if (!active) return
      const prefs: Record<string, unknown> = settings.prefs || {}
      const changed = Object.fromEntries(
        keys
          .filter((key) => versions.get(key) === current && writes.get(key) === settingWrites(key) && key in prefs)
          .map((key) => [key, prefs[key]]),
      )
      if (Object.keys(changed).length) hydrateSettings(changed)
    },
  }
}
