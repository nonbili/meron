import { testAccount } from '../test/account'
import { afterEach, beforeEach, expect, test } from 'bun:test'
import type { Account } from '../types'
import { accounts$, deleteAccount, LOCAL_ACCOUNT_ID } from './accounts'
import { crypto$ } from './crypto'
import {
  applySyncChanges,
  defaultSyncChoices,
  defaultSyncStatus,
  formatSyncError,
  formatSyncRelativeTime,
  isAccountSynced,
  reloadAccounts,
  sync$,
  syncChoiceWarnings,
  syncNaturalAccountId,
  type SyncDevice,
} from './sync'
import { mail$ } from './mailState'
import { settleConfirm, ui$ } from './ui'

const mailAccount = (id: string, email = `${id}@example.test`): Account =>
  testAccount({
    id,
    email,
    display_name: id,
    provider: 'custom',
    auth_type: 'password',
    imap_host: 'imap.example.test',
    imap_port: 993,
    smtp_host: 'smtp.example.test',
    smtp_port: 465,
    tls: true,
  }) as Account

const rssAccount = (id: string): Account =>
  testAccount({
    id,
    email: `${id}.local`,
    display_name: 'News',
    provider: 'rss',
    auth_type: 'rss',
    imap_host: '',
    imap_port: 0,
    smtp_host: '',
    smtp_port: 0,
    tls: false,
  }) as Account

let calls: { command: string; payload: any }[]

beforeEach(() => {
  calls = []
  sync$.status.set(defaultSyncStatus())
  sync$.devices.set([])
  sync$.choices.set(defaultSyncChoices())
  sync$.forwardingDevice.set(null)
  sync$.accountsDirectory.set([])
  sync$.loaded.set(true)
  sync$.joinSummary.set(null)
  accounts$.set([])
  ui$.confirm.set(null)
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          calls.push({ command, payload })
          if (command === 'sync.set_choices') {
            return { choices: payload.choices, forwarding_device: payload.forwarding_device ?? null }
          }
          if (command === 'account.list') return { accounts: accounts$.peek() }
          if (command === 'app.prefsGet') return { prefs: {} }
          if (command === 'sync.get_choices') {
            return { choices: sync$.choices.peek(), forwarding_device: 'dev-mac' }
          }
          if (command === 'system.check') return { platform: 'darwin', mail_engine: 'meron_mail' }
          if (command === 'mailto.consumePending') return []
          if (command === 'tasks.lists') return { lists: [] }
          if (command === 'tasks.items') return { items: [] }
          if (command === 'caldav.accounts') return { accounts: [] }
          if (command === 'calendar.events') return { events: [] }
          return { ok: true }
        },
      },
    },
  }
})

afterEach(() => {
  if (ui$.confirm.peek()) settleConfirm(false)
})

test('natural account ids normalize mail email and keep RSS ids', () => {
  expect(syncNaturalAccountId(mailAccount('legacy_id', ' Alex@Example.Test '))).toBe('alex@example.test')
  expect(syncNaturalAccountId(rssAccount('rss-123'))).toBe('rss-123')
})

test('isAccountSynced respects enabled state, category toggles, local folders, and scope', () => {
  const work = mailAccount('work@example.test', 'work@example.test')
  const feeds = rssAccount('rss-1')
  const local = { ...mailAccount(LOCAL_ACCOUNT_ID, ''), provider: 'local', auth_type: 'local' as const }
  const enabled = { ...defaultSyncStatus(), enabled: true }
  const choices = defaultSyncChoices()

  expect(isAccountSynced(work, defaultSyncStatus(), choices)).toBe(false)
  expect(isAccountSynced(local, enabled, choices)).toBe(false)
  expect(isAccountSynced(work, enabled, choices)).toBe(true)
  expect(isAccountSynced(feeds, enabled, { ...choices, rss: false })).toBe(false)
  expect(isAccountSynced(work, enabled, { ...choices, scope: { all: false, accounts: ['other@example.test'] } })).toBe(
    false,
  )
  expect(isAccountSynced(work, enabled, { ...choices, scope: { all: false, accounts: ['work@example.test'] } })).toBe(
    true,
  )
})

test('syncChoiceWarnings flags categories that differ across active devices', () => {
  const allOn = defaultSyncChoices()
  const devices: SyncDevice[] = [
    {
      device_id: 'dev-1',
      name: 'MacBook',
      platform: 'desktop',
      this_device: true,
      last_sync_ms: 1000,
      choices: allOn,
      pending: false,
    },
    {
      device_id: 'dev-2',
      name: 'Phone',
      platform: 'mobile',
      this_device: false,
      last_sync_ms: 1000,
      choices: { ...allOn, passwords: false },
      pending: false,
    },
    {
      device_id: 'dev-3',
      name: 'Workstation',
      platform: 'desktop',
      this_device: false,
      last_sync_ms: 1000,
      choices: { ...allOn, tasks: false },
      pending: false,
    },
  ]

  const warnings = syncChoiceWarnings(devices, { ...allOn, passwords: true })
  expect(warnings).toContain('Passwords is only enabled on MacBook.')
  expect(warnings).toContain('Tasks only sync between MacBook and Phone.')
})

test('formatSyncRelativeTime and formatSyncError format human-friendly messages', () => {
  const now = 1_700_000_000_000
  expect(formatSyncRelativeTime(null, now)).toBe('never')
  expect(formatSyncRelativeTime(now - 20_000, now)).toBe('just now')
  expect(formatSyncRelativeTime(now - 125_000, now)).toBe('2 min ago')
  expect(formatSyncRelativeTime(now - 7_200_000, now)).toBe('2 hr ago')
  expect(formatSyncError('sidecar sync.now error: No such file or directory (os error 2)')).toBe('Folder not found')
  expect(formatSyncError('sidecar sync.now error: permission denied')).toBe('permission denied')
})

test('applySyncChanges refreshes accounts, settings, rules, openpgp, contacts, and join summary', async () => {
  const beforeRules = sync$.rulesRevision.peek()
  const beforePgp = crypto$.version.peek()
  const beforeContacts = sync$.contactsRevision.peek()

  await applySyncChanges({
    kinds: ['account', 'setting', 'rule', 'pgp_peer', 'carddav_account', 'feed'],
    accounts: ['synced@example.test'],
    feeds_refetched: ['https://example.test/feed.xml'],
  })

  expect(calls.some((c) => c.command === 'account.list')).toBe(true)
  expect(calls.some((c) => c.command === 'app.prefsGet')).toBe(true)
  expect(calls.some((c) => c.command === 'sync.get_choices')).toBe(true)
  expect(sync$.forwardingDevice.peek()).toBe('dev-mac')
  expect(sync$.rulesRevision.peek()).toBe(beforeRules + 1)
  expect(crypto$.version.peek()).toBe(beforePgp + 1)
  expect(sync$.contactsRevision.peek()).toBe(beforeContacts + 1)
  expect(sync$.joinSummary.peek()?.feedsRefetched).toEqual(['https://example.test/feed.xml'])
})

test('a calendar removed elsewhere reloads the task lists', async () => {
  await applySyncChanges({ kinds: ['dav_account'], accounts: [], feeds_refetched: [] })
  expect(calls.some((c) => c.command === 'tasks.lists')).toBe(true)
})

test('removing a synced account offers everywhere vs only on this device and switches All to Selected', async () => {
  const work = mailAccount('work@example.test', 'work@example.test')
  const home = mailAccount('home@example.test', 'home@example.test')
  accounts$.set([work, home])
  sync$.status.set({ ...defaultSyncStatus(), enabled: true })
  sync$.choices.set(defaultSyncChoices())
  sync$.devices.set([
    {
      device_id: 'dev-1',
      name: 'MacBook',
      platform: 'desktop',
      this_device: true,
      last_sync_ms: 1000,
      choices: defaultSyncChoices(),
      pending: false,
    },
    {
      device_id: 'dev-2',
      name: 'Linux',
      platform: 'desktop',
      this_device: false,
      last_sync_ms: 1000,
      choices: defaultSyncChoices(),
      pending: false,
    },
    {
      device_id: 'dev-3',
      name: 'Phone',
      platform: 'mobile',
      this_device: false,
      last_sync_ms: 1000,
      choices: defaultSyncChoices(),
      pending: false,
    },
  ])

  // Choose "Remove only on this device" (alternate button).
  const onlyHere = deleteAccount(work.id)
  const confirm = ui$.confirm.peek()
  expect(confirm?.confirmLabel).toBe('Remove everywhere')
  expect(confirm?.alternateLabel).toBe('Remove only on this device')
  expect(confirm?.message).toContain('Also removes it from 2 other devices.')
  expect(confirm?.message).toContain('switches Sync to Selected accounts')
  settleConfirm(true, true)
  await onlyHere

  const setChoicesIdx = calls.findIndex((c) => c.command === 'sync.set_choices')
  const removeIdx = calls.findIndex((c) => c.command === 'account.remove')
  expect(setChoicesIdx).toBeGreaterThanOrEqual(0)
  expect(removeIdx).toBeGreaterThan(setChoicesIdx)
  expect(calls[setChoicesIdx].payload.choices.scope).toEqual({
    all: false,
    accounts: ['home@example.test'],
  })

  // Now test "Remove everywhere" on the remaining synced account.
  calls = []
  const everywhere = deleteAccount(home.id)
  settleConfirm(true, false)
  await everywhere
  expect(calls.some((c) => c.command === 'sync.set_choices')).toBe(false)
  expect(calls.find((c) => c.command === 'account.remove')?.payload).toEqual({ id: home.id })
})

test('reloadAccounts drops what a removed account showed', async () => {
  const work = mailAccount('work')
  const home = mailAccount('home')
  const row = (id: string, account: string) => ({ id, thread_id: id, account_id: account }) as any
  accounts$.set([work, home])
  ui$.selectedAccount.set('unified')
  ui$.selectedThread.set('t-home')
  mail$.threads.set([row('t-work', 'work'), row('t-home', 'home')])
  mail$.foldersByAccount.set({ work: [], home: [] })
  // Removed on another device: the server's list has it no more.
  accounts$.set([work])
  await reloadAccounts(['home'])
  expect(accounts$.peek().map((acc) => acc.id)).toEqual(['work'])
  expect(ui$.selectedAccount.peek()).toBe('unified')
  expect(ui$.selectedThread.peek()).toBe('')
  expect(mail$.threads.peek().map((t) => t.id)).toEqual(['t-work'])
  expect(Object.keys(mail$.foldersByAccount.peek())).toEqual(['work'])
})

test('reloadAccounts tells the accounts added and removed when it names none', async () => {
  const row = (id: string, account: string) => ({ id, thread_id: id, account_id: account }) as any
  accounts$.set([mailAccount('work'), mailAccount('home')])
  ui$.selectedAccount.set('unified')
  mail$.threads.set([row('t-work', 'work'), row('t-home', 'home')])
  mail$.foldersByAccount.set({ work: [], home: [] })
  calls = []
  // What the server has now: home removed and team added while the stream
  // was down.
  ;(window as any).go.main.App.Invoke = async (command: string, payload: any) => {
    calls.push({ command, payload })
    if (command === 'account.list') return { accounts: [mailAccount('work'), mailAccount('team')] }
    return { folders: [] }
  }
  await reloadAccounts([])
  expect(accounts$.peek().map((acc) => acc.id)).toEqual(['work', 'team'])
  expect(mail$.threads.peek().map((t) => t.id)).toEqual(['t-work'])
  expect(Object.keys(mail$.foldersByAccount.peek())).not.toContain('home')
  expect(calls.some((c) => c.command === 'mail.folderList' && c.payload.account_id === 'team')).toBe(true)
})

test('reloadAccounts selects nothing with no account left, and the unified view for a first one', async () => {
  ui$.selectedAccount.set('unified')
  accounts$.set([])
  await reloadAccounts(['work'])
  expect(ui$.selectedAccount.peek()).toBe('')
  accounts$.set([mailAccount('team')])
  await reloadAccounts(['team'])
  expect(ui$.selectedAccount.peek()).toBe('unified')
})

test('reloadAccounts keeps the list of the last read started, for the accounts of all', async () => {
  const row = (id: string, account: string) => ({ id, thread_id: id, account_id: account }) as any
  mail$.threads.set([row('t-work', 'work'), row('t-home', 'home')])
  const answers: ((value: unknown) => void)[] = []
  ;(window as any).go.main.App.Invoke = (command: string) =>
    command === 'account.list' ? new Promise((resolve) => answers.push(resolve)) : Promise.resolve({ ok: true })
  const first = reloadAccounts(['home'])
  const second = reloadAccounts(['team'])
  answers[1]({ accounts: [mailAccount('work')] })
  await second
  answers[0]({ accounts: [mailAccount('work'), mailAccount('home')] })
  await first
  expect(accounts$.peek().map((acc) => acc.id)).toEqual(['work'])
  // The second read took up the first's removed account too.
  expect(mail$.threads.peek().map((t) => t.id)).toEqual(['t-work'])
})
