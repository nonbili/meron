import { describe, expect, it } from 'bun:test'
import { accountRailStatusKey } from './accountRailStatus'
import { testAccount } from '../../test/account'

const status = (overrides: Parameters<typeof testAccount>[0] = {}) => accountRailStatusKey(testAccount(overrides))

describe('account rail status', () => {
  it('has no label for an active, unmuted account', () => {
    expect(status()).toBeNull()
  })

  it('shows paused before muted', () => {
    expect(status({ auth_type: 'password', muted: true })).toBe('settings.account.muted')
    expect(status({ auth_type: 'password', paused: true, muted: true })).toBe('settings.account.paused')
  })

  it('shows reconnection before paused and muted', () => {
    expect(status({ auth_type: 'password', needs_reconnect: true, paused: true, muted: true })).toBe(
      'settings.account.needsReconnect',
    )
  })

  it('asks synced OAuth accounts to finish sign-in before other states', () => {
    for (const auth_type of ['gmail_oauth', 'outlook_oauth'] as const) {
      expect(status({ auth_type, from_sync: true, needs_reconnect: true, paused: true, muted: true })).toBe(
        'sync.account.signInToFinish',
      )
      expect(status({ auth_type, needs_reconnect: true })).toBe('settings.account.needsReconnect')
      expect(status({ auth_type, from_sync: true, muted: true })).toBe('settings.account.muted')
    }
    expect(status({ auth_type: 'password', from_sync: true, needs_reconnect: true })).toBe(
      'settings.account.needsReconnect',
    )
  })
})
