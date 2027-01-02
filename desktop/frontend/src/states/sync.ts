import { isMergedAccount } from '../lib/customViews'
import { observable } from '@legendapp/state'
import { invoke } from '../lib/bridge'
import { t as defaultT } from '../lib/i18n'
import type { Account } from '../types'
import { accounts$, isLocalAccountId } from './accounts'
import { loadCalendarAccounts } from './caldav'
import { loadCalendar, loadSyncedCalendars } from './calendar'
import { CONTACTS_PREF_KEYS, restoreContacts } from './contacts'
import { crypto$ } from './crypto'
import { KANBAN_SESSION_KEYS, restoreKanbanSession } from './kanban'
import { loadFolders, refreshAccountFoldersCache } from './mailFolders'
import { mail$ } from './mailState'
import { hydrateSettings, SETTINGS_DB_KEYS } from './settings'
import { loadTaskLists, loadTasks } from './tasks'
import { ui$ } from './ui'

export type SyncPlatform = 'desktop' | 'mobile'
export type SyncTransport = 'folder' | 'webdav'
export type SyncErrorKind = 'auth' | 'unreachable' | 'other'
export type WebDavProxy = 'global' | 'direct'
export type WebDavCredentials = { url: string; username: string; password: string; proxy?: WebDavProxy }
export type SyncTarget = { folder_path: string } | { webdav: WebDavCredentials }

export type SyncScope = {
  all: boolean
  accounts: string[]
}

export type SyncChoices = {
  mail_accounts: boolean
  account_prefs: boolean
  passwords: boolean
  dav_accounts: boolean
  settings: boolean
  appearance: boolean
  rules: boolean
  rss: boolean
  tasks: boolean
  events: boolean
  openpgp: boolean
  pgp_own: boolean
  scope: SyncScope
}

export type SyncChoicesResponse = {
  choices: SyncChoices
  forwarding_device: string | null
}

export type SyncStatus = {
  enabled: boolean
  folder_path: string | null
  transport_kind: SyncTransport | null
  webdav_url: string | null
  webdav_username: string | null
  webdav_proxy?: WebDavProxy | null
  error_kind: SyncErrorKind | null
  group_id: string | null
  device_id: string | null
  last_sync_ms: number | null
  last_error: string | null
  waiting_for_confirmation: boolean
  waiting_for: string | null
  removed: boolean
}

export type SyncDevice = {
  device_id: string
  name: string
  platform: SyncPlatform | null
  this_device: boolean
  last_sync_ms: number | null
  choices: SyncChoices | null
  pending: boolean
}

export type SyncAccount = {
  device_id: string
  device_name: string
  id: string
  engine: string
  email: string
  avatar_url: string
}

export type SyncInvite = {
  payload: unknown
  join_code: string
  expires_ms: number
}

export type SyncApplied = {
  kinds?: string[]
  accounts?: string[]
  dav_accounts?: string[]
  carddav_accounts?: string[]
  feeds_refetched?: string[]
}

export type SyncJoinSummary = {
  accounts: number
  feedsRefetched: string[]
  kinds: string[]
}

export type SyncCategoryKey =
  | 'mail_accounts'
  | 'account_prefs'
  | 'passwords'
  | 'dav_accounts'
  | 'settings'
  | 'appearance'
  | 'rules'
  | 'rss'
  | 'tasks'
  | 'events'
  | 'openpgp'
  | 'pgp_own'

type Translator = (key: string, params?: Record<string, unknown>) => string

export const defaultSyncStatus = (): SyncStatus => ({
  enabled: false,
  folder_path: null,
  transport_kind: null,
  webdav_url: null,
  webdav_username: null,
  webdav_proxy: null,
  error_kind: null,
  group_id: null,
  device_id: null,
  last_sync_ms: null,
  last_error: null,
  waiting_for_confirmation: false,
  waiting_for: null,
  removed: false,
})

export const defaultSyncChoices = (): SyncChoices => ({
  mail_accounts: true,
  account_prefs: true,
  passwords: false,
  dav_accounts: true,
  settings: true,
  appearance: false,
  rules: true,
  rss: true,
  tasks: true,
  events: true,
  openpgp: true,
  pgp_own: false,
  scope: { all: true, accounts: [] },
})

export const sync$ = observable({
  status: defaultSyncStatus(),
  devices: [] as SyncDevice[],
  choices: defaultSyncChoices(),
  forwardingDevice: null as string | null,
  accountsDirectory: [] as SyncAccount[],
  loaded: false,
  rulesRevision: 0,
  pgpRevision: 0,
  contactsRevision: 0,
  joinSummary: null as SyncJoinSummary | null,
})

let awaitingJoinSummary = false

export function isSyncableAccount(account: Pick<Account, 'id'>): boolean {
  return !isLocalAccountId(account.id)
}

/** Stable cross-device account ID matching meron-core's sync identity rules. */
export function syncNaturalAccountId(account: Pick<Account, 'id' | 'email' | 'provider' | 'auth_type'>): string {
  if (account.provider === 'rss' || account.auth_type === 'rss') return account.id
  return account.email.trim().toLowerCase() || account.id
}

/** Whether removing this account locally would publish a deletion to other devices. */
export function isAccountSynced(
  account: Pick<Account, 'id' | 'email' | 'provider' | 'auth_type'>,
  status: SyncStatus = sync$.status.peek(),
  choices: SyncChoices = sync$.choices.peek(),
): boolean {
  if (!status.enabled || status.removed || !isSyncableAccount(account)) return false
  const isRss = account.provider === 'rss' || account.auth_type === 'rss'
  if (isRss ? !choices.rss : !choices.mail_accounts) return false
  if (choices.scope.all) return true
  return choices.scope.accounts.includes(syncNaturalAccountId(account))
}

export function forwardingDeviceName(
  devices: SyncDevice[] = sync$.devices.peek(),
  forwardingDeviceId: string | null = sync$.forwardingDevice.peek(),
): string {
  if (!forwardingDeviceId) return ''
  const match = devices.find((device) => device.device_id === forwardingDeviceId)
  return match?.name || forwardingDeviceId
}

export function formatSyncRelativeTime(
  ms: number | null | undefined,
  nowMs = Date.now(),
  translate: Translator = defaultT,
): string {
  if (!ms || ms <= 0) return translate('sync.time.never')
  const diffSec = Math.max(0, Math.floor((nowMs - ms) / 1000))
  if (diffSec < 60) return translate('sync.time.justNow')
  const minutes = Math.floor(diffSec / 60)
  if (minutes < 60) return translate('sync.time.minutesAgo', { count: minutes })
  const hours = Math.floor(minutes / 60)
  if (hours < 24) return translate('sync.time.hoursAgo', { count: hours })
  const days = Math.floor(hours / 24)
  return translate('sync.time.daysAgo', { count: days })
}

export function formatSyncError(
  rawError: string | null | undefined,
  translate: Translator = defaultT,
  kind?: SyncErrorKind | null,
): string {
  if (!rawError) return ''
  const message = rawError.replace(/^sidecar sync\.\w+ error:\s*/i, '')
  const lower = message.toLowerCase()
  if (kind === 'auth' || lower.includes('webdav sign-in failed')) return translate('sync.webdav.authFailed')
  if (kind === 'unreachable' || lower.includes("can't reach the webdav server")) {
    return translate('sync.webdav.unreachable')
  }
  if (lower.includes('webdav password is required')) return translate('sync.webdav.passwordRequired')
  if (lower.includes('invalid webdav url')) return translate('sync.webdav.invalidUrl')
  if (lower.includes('invalid webdav username')) return translate('sync.webdav.invalidUsername')
  if (lower.includes('this join code uses webdav')) return translate('sync.join.requiresWebdav')
  if (lower.includes('this join code requires a sync folder')) return translate('sync.join.requiresFolder')
  if (lower.includes('webdav sync group folder not found')) return translate('sync.webdav.folderNotFound')
  if (lower.startsWith('webdav ') || lower.startsWith('could not create webdav collection')) {
    return translate('sync.webdav.failed')
  }
  if (
    lower.includes('no such file or directory') ||
    lower.includes('cannot find the path') ||
    lower.includes('folder not found') ||
    lower.includes('not a directory') ||
    lower.includes('os error 2')
  ) {
    return translate('sync.status.folderNotFound')
  }
  return message
}

const CATEGORY_LABELS: Record<SyncCategoryKey, string> = {
  mail_accounts: 'sync.categories.mailAccounts',
  account_prefs: 'sync.categories.accountPrefs',
  passwords: 'sync.categories.passwords',
  dav_accounts: 'sync.categories.davAccounts',
  settings: 'sync.categories.appSettings',
  appearance: 'sync.categories.appearance',
  rules: 'sync.categories.rules',
  rss: 'sync.categories.rss',
  tasks: 'sync.categories.tasks',
  events: 'sync.categories.localEvents',
  openpgp: 'sync.categories.openpgp',
  pgp_own: 'sync.categories.pgpOwnKeys',
}

const ORDERED_CATEGORIES: SyncCategoryKey[] = [
  'mail_accounts',
  'account_prefs',
  'passwords',
  'dav_accounts',
  'settings',
  'appearance',
  'rules',
  'rss',
  'tasks',
  'events',
  'openpgp',
  'pgp_own',
]

export function categoryEffective(choices: SyncChoices, key: SyncCategoryKey): boolean {
  switch (key) {
    case 'account_prefs':
      return choices.account_prefs && (choices.mail_accounts || choices.rss)
    case 'passwords':
      return choices.passwords && (choices.mail_accounts || choices.dav_accounts || choices.settings)
    case 'appearance':
      return choices.appearance && choices.settings
    case 'pgp_own':
      return choices.pgp_own && choices.openpgp
    default:
      return choices[key]
  }
}

export function enabledCategoryLabels(choices: SyncChoices | null, translate: Translator = defaultT): string[] {
  if (!choices) return []
  return ORDERED_CATEGORIES.filter((key) => categoryEffective(choices, key)).map((key) =>
    translate(CATEGORY_LABELS[key]),
  )
}

/**
 * Warn when devices in the sync group disagree on what they sync (e.g.
 * "Tasks only sync between Laptop and Phone" or "Passwords is only turned on
 * for MacBook").
 */
export function syncChoiceWarnings(
  devices: SyncDevice[],
  localChoices: SyncChoices,
  translate: Translator = defaultT,
): string[] {
  const active = devices
    .filter((device) => !device.pending)
    .map((device) => ({
      name: device.name || device.device_id,
      choices: device.this_device ? localChoices : device.choices,
    }))
    .filter((entry): entry is { name: string; choices: SyncChoices } => entry.choices !== null)

  if (active.length < 2) return []

  const warnings: string[] = []
  for (const key of ORDERED_CATEGORIES) {
    const enabled = active.filter((entry) => categoryEffective(entry.choices, key))
    if (enabled.length === 0 || enabled.length === active.length) continue
    const category = translate(CATEGORY_LABELS[key])
    if (enabled.length === 1) {
      warnings.push(translate('sync.warnings.onlyOneDevice', { category, device: enabled[0].name }))
    } else {
      const names = enabled.map((entry) => entry.name)
      const list =
        names.length === 2 ? translate('sync.warnings.pair', { first: names[0], second: names[1] }) : names.join(', ')
      warnings.push(translate('sync.warnings.onlyBetween', { category, devices: list }))
    }
  }
  return warnings
}

export async function loadSyncState(): Promise<SyncStatus> {
  const status = await invoke<SyncStatus>('sync.status')
  sync$.status.set(status)
  if (status.enabled) {
    // Choices are local. Load them before queueing WebDAV directory requests.
    const choices = await invoke<SyncChoicesResponse>('sync.get_choices').catch(() => null)
    if (choices) {
      sync$.choices.set(choices.choices)
      sync$.forwardingDevice.set(choices.forwarding_device)
    }
    const [devices, directory] = await Promise.all([
      invoke<{ devices: SyncDevice[] }>('sync.devices').catch(() => null),
      invoke<{ accounts: SyncAccount[] }>('sync.accounts_directory').catch(() => null),
    ])
    if (devices) sync$.devices.set(devices.devices)
    if (directory) sync$.accountsDirectory.set(directory.accounts)
  } else {
    sync$.devices.set([])
    sync$.accountsDirectory.set([])
    sync$.forwardingDevice.set(null)
  }
  sync$.loaded.set(true)
  return status
}

export async function enableSync(target: SyncTarget, deviceName: string): Promise<SyncStatus> {
  const status = await invoke<SyncStatus>('sync.enable', {
    ...target,
    device_name: deviceName,
  })
  sync$.status.set(status)
  await loadSyncState()
  return status
}

export async function disableSync(): Promise<SyncStatus> {
  const status = await invoke<SyncStatus>('sync.disable')
  sync$.status.set(status)
  sync$.devices.set([])
  sync$.accountsDirectory.set([])
  sync$.forwardingDevice.set(null)
  sync$.joinSummary.set(null)
  return status
}

export async function joinSync(target: SyncTarget, deviceName: string, joinCode: string): Promise<SyncStatus> {
  awaitingJoinSummary = true
  try {
    const status = await invoke<SyncStatus>('sync.join', {
      ...target,
      device_name: deviceName,
      join_code: joinCode,
    })
    sync$.status.set(status)
    await loadSyncState()
    return status
  } catch (err) {
    awaitingJoinSummary = false
    throw err
  }
}

export async function createSyncInvite(includePassword: boolean): Promise<SyncInvite> {
  return invoke<SyncInvite>('sync.invite', { include_password: includePassword })
}

export async function updateSyncWebDavPassword(password: string): Promise<void> {
  const status = await invoke<SyncStatus>('sync.update_webdav_password', { password })
  sync$.status.set(status)
  await loadSyncState()
}

export async function setSyncWebDavProxy(proxy: WebDavProxy): Promise<void> {
  const status = await invoke<SyncStatus>('sync.set_webdav_proxy', { proxy })
  sync$.status.set(status)
  await loadSyncState()
}

// The core validates the code at join time. This reads the connection details
// for the form without sending the code or password to the bridge yet.
export function syncJoinLocation(code: string) {
  if (!code.startsWith('meron1-') || code.length > 16_391) return null
  try {
    const decoded = atob(code.slice(7).replace(/-/g, '+').replace(/_/g, '/'))
    const payload = JSON.parse(new TextDecoder().decode(Uint8Array.from(decoded, (char) => char.charCodeAt(0))))
    const location = payload?.location
    if (location?.type === 'folder') return { type: 'folder' } as const
    if (location?.type === 'webdav' && typeof location.url === 'string' && typeof location.username === 'string') {
      return {
        type: 'webdav',
        url: location.url,
        username: location.username,
        includesPassword: typeof payload.password === 'string' && payload.password.length > 0,
      } as const
    }
  } catch {
    // A partial or invalid code has no connection details to prefill.
  }
  return null
}

export async function removeSyncDevice(deviceId: string): Promise<SyncStatus> {
  const status = await invoke<SyncStatus>('sync.remove_device', { device_id: deviceId })
  sync$.status.set(status)
  await loadSyncState()
  return status
}

export async function saveSyncChoices(
  choices: SyncChoices,
  forwardingDevice?: string | null,
): Promise<SyncChoicesResponse> {
  const payload: Record<string, unknown> = { choices }
  if (forwardingDevice !== undefined) {
    payload.forwarding_device = forwardingDevice
  }
  const res = await invoke<SyncChoicesResponse>('sync.set_choices', payload)
  sync$.choices.set(res.choices)
  sync$.forwardingDevice.set(res.forwarding_device)
  return res
}

export async function syncNow(): Promise<SyncStatus> {
  const status = await invoke<SyncStatus>('sync.now')
  sync$.status.set(status)
  await loadSyncState()
  return status
}

export async function pickSyncFolder(title?: string, defaultDir?: string): Promise<string | null> {
  const res = await invoke<{ path?: string; cancelled?: boolean }>('sync.pickFolder', {
    title: title || '',
    default_dir: defaultDir || '',
  })
  if (res.cancelled || !res.path) return null
  return res.path
}

export async function defaultSyncDeviceName(): Promise<string> {
  try {
    const res = await invoke<{ name?: string }>('sync.defaultDeviceName')
    return res.name || 'Desktop'
  } catch {
    return 'Desktop'
  }
}

export function dismissJoinSummary() {
  sync$.joinSummary.set(null)
}

/**
 * Reads the accounts again after they changed elsewhere (another device,
 * through device sync or the server). A first account gets the unified view
 * selected, and one no longer there stops being: what it showed goes (its
 * threads, folders and open thread). Each changed one still there has its
 * folders read again. Of reads that overlap, the last one started wins, and
 * takes up the accounts the others were for.
 */
export function reloadAccounts(changedAccounts: string[]): Promise<void> {
  const generation = ++accountsReload
  for (const id of changedAccounts) accountsToReload.add(id)
  return invoke<{ accounts: Account[] }>('account.list')
    .then((res) => {
      if (generation !== accountsReload) return
      const next = res.accounts ?? []
      const ids = new Set(next.map((acc) => acc.id))
      // Those added, removed or reconnected since the list was last read
      // count as changed too, named or not: a reload after events were
      // missed names none.
      const before = new Map(accounts$.peek().map((acc) => [acc.id, !!acc.needs_reconnect]))
      for (const id of before.keys()) if (!ids.has(id)) accountsToReload.add(id)
      for (const acc of next) {
        if (!before.has(acc.id) || before.get(acc.id) !== !!acc.needs_reconnect) accountsToReload.add(acc.id)
      }
      const changed = [...accountsToReload]
      accountsToReload.clear()
      const removed = new Set(changed.filter((id) => !ids.has(id)))
      accounts$.set(next)
      const selected = ui$.selectedAccount.peek()
      if (next.length === 0) {
        // As at startup with none: a first one then selects the unified view
        // afresh, which loads it.
        ui$.selectedAccount.set('')
      } else if (!selected || (!isMergedAccount(selected) && !ids.has(selected))) {
        ui$.selectedAccount.set('unified')
      }
      if (removed.size > 0) forgetAccounts(removed)
      for (const id of changed) {
        if (ids.has(id)) void refreshAccountFoldersCache(id, false)
      }
    })
    .catch(() => {})
}

let accountsReload = 0
// The accounts changed since a reload last landed: a failed one's stay for
// the next.
const accountsToReload = new Set<string>()

/** Drops what removed accounts showed: their threads, folders and open thread. */
function forgetAccounts(removed: Set<string>) {
  const thread = ui$.selectedThread.peek()
  const threads = mail$.threads.peek()
  if (
    thread &&
    (threads.some((row) => row.thread_id === thread && removed.has(row.account_id)) ||
      mail$.messages.peek().some((message) => removed.has(message.account_id)))
  ) {
    ui$.selectedThread.set('')
  }
  mail$.threads.set(threads.filter((row) => !removed.has(row.account_id)))
  const folders = { ...mail$.foldersByAccount.peek() }
  for (const id of removed) delete folders[id]
  mail$.foldersByAccount.set(folders)
}

export async function applySyncChanges(detail: SyncApplied | undefined): Promise<void> {
  if (!detail) return
  const kinds = new Set(detail.kinds ?? [])
  const feedsRefetched = detail.feeds_refetched ?? []
  const changedAccounts = detail.accounts ?? []

  if (awaitingJoinSummary || feedsRefetched.length > 0) {
    awaitingJoinSummary = false
    if (changedAccounts.length > 0 || feedsRefetched.length > 0 || kinds.size > 0) {
      sync$.joinSummary.set({
        accounts: changedAccounts.length,
        feedsRefetched,
        kinds: [...kinds],
      })
    }
  }

  const tasks: Promise<unknown>[] = []

  if (kinds.has('account') || kinds.has('account_prefs') || kinds.has('account_secret') || changedAccounts.length > 0) {
    tasks.push(reloadAccounts(changedAccounts))
  }

  if (kinds.has('setting')) {
    tasks.push(
      invoke<{ prefs?: Record<string, unknown> }>('app.prefsGet', {
        keys: [...SETTINGS_DB_KEYS, ...KANBAN_SESSION_KEYS, ...CONTACTS_PREF_KEYS],
      })
        .then((res) => {
          const prefs = res.prefs ?? {}
          hydrateSettings(prefs)
          restoreKanbanSession(prefs)
          restoreContacts(prefs)
        })
        .catch(() => {}),
    )
    tasks.push(
      invoke<SyncChoicesResponse>('sync.get_choices')
        .then((res) => {
          sync$.choices.set(res.choices)
          sync$.forwardingDevice.set(res.forwarding_device)
        })
        .catch(() => {}),
    )
  }

  if (kinds.has('rule') || kinds.has('rule_order')) {
    sync$.rulesRevision.set(sync$.rulesRevision.peek() + 1)
  }

  if (kinds.has('feed')) {
    const selected = ui$.selectedAccount.peek()
    if (selected) tasks.push(loadFolders(selected, false).catch(() => {}))
    for (const id of changedAccounts) {
      tasks.push(refreshAccountFoldersCache(id, false).catch(() => {}))
    }
  }

  // A calendar removed elsewhere takes its task list along, what was not sent
  // from it going to a list of this device's.
  if (kinds.has('task_list') || kinds.has('task') || kinds.has('dav_account') || kinds.has('dav_calendar')) {
    tasks.push(
      loadTaskLists()
        .then(() => loadTasks())
        .catch(() => {}),
    )
  }

  if (kinds.has('event') || kinds.has('dav_account') || kinds.has('dav_calendar')) {
    tasks.push(
      Promise.all([loadCalendarAccounts(), loadSyncedCalendars()])
        .then(() => loadCalendar())
        .catch(() => {}),
    )
  }

  if (kinds.has('carddav_account') || kinds.has('carddav_book')) {
    sync$.contactsRevision.set(sync$.contactsRevision.peek() + 1)
  }

  if (kinds.has('pgp_peer') || kinds.has('pgp_verified') || kinds.has('pgp_account') || kinds.has('pgp_own')) {
    sync$.pgpRevision.set(sync$.pgpRevision.peek() + 1)
    crypto$.version.set(crypto$.version.peek() + 1)
  }

  await Promise.all(tasks)
}

export function watchSyncEvents(): () => void {
  void loadSyncState().catch(() => {})
  const eventsOn = (window as any).runtime?.EventsOn
  if (typeof eventsOn !== 'function') return () => {}

  const offStatus = eventsOn('sync.status', (status: SyncStatus) => {
    if (!status || typeof status !== 'object') return
    const prev = sync$.status.peek()
    sync$.status.set(status)
    sync$.loaded.set(true)
    if (
      status.enabled &&
      (!prev.enabled ||
        prev.last_sync_ms !== status.last_sync_ms ||
        prev.waiting_for_confirmation !== status.waiting_for_confirmation ||
        prev.removed !== status.removed)
    ) {
      void loadSyncState().catch(() => {})
    }
  })

  const offApplied = eventsOn('sync.applied', (detail: SyncApplied) => {
    void applySyncChanges(detail)
  })

  return () => {
    if (typeof offStatus === 'function') offStatus()
    if (typeof offApplied === 'function') offApplied()
  }
}
