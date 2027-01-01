import { observable } from '@legendapp/state'
import { t } from '../lib/i18n'
import { invoke } from '../lib/bridge'
import { onMeronServer } from '../lib/gateway'
import { boot } from '../boot'
import type {
  Account,
  AccountProxy,
  AccountSignature,
  Alias,
  AliasSmtp,
  ChatWallpaper,
  ComposeDefaults,
} from '../types'
import { forgetThreadViews } from './threadView'
import { chooseAction, confirmAction, ui$, showToast } from './ui'
import { isAccountSynced, isSyncableAccount, saveSyncChoices, sync$, syncNaturalAccountId } from './sync'

// Accounts state — maps 1:1 to the `accounts` DB table. The list is loaded by
// boot()/account flows; the mutations here update it optimistically and persist
// via the sidecar, reverting on failure.
export const accounts$ = observable([] as Account[])

// Accounts that participate in the unified inbox. Excluded accounts still exist
// and are reachable by selecting them directly; they just don't merge in.
export function unifiedAccounts() {
  return accounts$.get().filter((account) => account.included_in_unified !== false)
}

/** In a shared demo, accounts stay as its host set them up (web_demo.go). */
export function accountsLocked() {
  return ui$.system.get()?.accounts_locked === true
}

/** Whether mailboxes can be added, reconnected and removed: on a Meron
 * server, whose other accounts are locked, they are added there. */
export function mailboxesAddable() {
  return !accountsLocked() || ui$.system.get()?.mailboxes_addable === true
}

/** A server's mailbox its users sign in with, which only it changes. */
const SERVER_SIGN_IN_ACCOUNT_ID = 'mail'

/** Whether this mailbox can be reconnected, given other servers and removed.
 * One on a Meron server is where the server lets its users add them; its feeds
 * and folders stay as kept, and so does the mailbox its users sign in with
 * (server/workers.go). */
export function mailboxEditable(account: Account) {
  const isMailbox = account.provider !== 'rss' && account.auth_type !== 'rss' && !isLocalAccountId(account.id)
  return mailboxesAddable() && isMailbox && !(onMeronServer() && account.id === SERVER_SIGN_IN_ACCOUNT_ID)
}

/** Whether an account signs in with Google or Microsoft rather than a password. */
export function isOAuthAccount(account: Pick<Account, 'auth_type'>) {
  return account.auth_type === 'gmail_oauth' || account.auth_type === 'outlook_oauth'
}

/** Whether mailboxes are on a Meron server's own mail servers only: it adds
 * them there, so there is no provider to sign in to and no server to name. */
export function mailServersFixed() {
  return onMeronServer() && ui$.system.get()?.mailbox_hosts === 'configured'
}

/** Whether feed accounts can be added and removed: a Meron server, whose
 * accounts are locked, says so where it keeps them. */
export function offersFeeds() {
  return !accountsLocked() || ui$.system.get()?.feeds === true
}

/** Whether AI assistants can be given access: a Meron server says so. */
export function offersMcp() {
  return !onMeronServer() || ui$.system.get()?.mcp === true
}

export function getActiveAccount() {
  const accounts = accounts$.get()
  const selected = ui$.selectedAccount.get()
  return accounts.find((account) => account.id === selected) ?? accounts[0] ?? null
}

export function isSendableAccount(acc: Account | undefined | null): boolean {
  return (
    !!acc &&
    acc.provider !== 'rss' &&
    acc.auth_type !== 'rss' &&
    !isLocalAccountId(acc.id) &&
    acc.needs_reconnect !== true
  )
}

// Accounts whose folders mail can be moved or copied into: every connected
// mail account, and local folders, which hold mail but cannot send it.
export function isMailFolderAccount(acc: Account | undefined | null): boolean {
  return isSendableAccount(acc) || isLocalAccountId(acc?.id)
}

// The one account whose folders live on this computer instead of a server
// (the core's archive). Its mail reads like any account's, but nothing in it
// syncs, and a delete there is permanent: there is no Trash to move it to.
export const LOCAL_ACCOUNT_ID = 'local'

export function isLocalAccountId(accountId: string | undefined | null): boolean {
  return accountId === LOCAL_ACCOUNT_ID
}

export function hasLocalAccount(): boolean {
  return accounts$.get().some((account) => isLocalAccountId(account.id))
}

// Create the local account (once) and show its settings.
export async function addLocalAccount() {
  try {
    // Starts with one folder, named in the user's language.
    await invoke('account.addLocal', { name: t('accounts.local.name'), folder: t('folders.roles.archive') })
    await boot()
    ui$.accountSettingsId.set(LOCAL_ACCOUNT_ID)
  } catch (error) {
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateSetting'), 'error')
  }
}

// All send-as identities for an account: the primary address first (carrying the
// account's sender name), followed by each configured alias. Blank alias names
// inherit the account sender name, matching the backend send resolver.
export function accountIdentities(acc: Account): Alias[] {
  return [
    { email: acc.email, name: acc.sender_name },
    ...(acc.aliases ?? []).map((alias) => ({
      ...alias,
      name: alias.name?.trim() ? alias.name : acc.sender_name,
    })),
  ]
}

/** The address new mail from `acc` starts with: the alias set as its default
 * From, while it is still one. "" stands for the primary, as in a draft. */
export function defaultSenderFrom(acc: Account | undefined | null): string {
  const from = acc?.compose_defaults?.from ?? ''
  return acc && from ? (aliasOf(acc, from)?.email ?? '') : ''
}

/** The account an alias of `acc` sends through (its `send_via`), when that is
 * another mail account that still exists; null sends through `acc` itself.
 * Mirrors the core's `send_via_account`. */
export function sendsVia(acc: Account, email: string, accounts: Account[]): Account | null {
  const alias = aliasOf(acc, email)
  const via = alias?.send_via?.trim()
  if (!via || via === acc.id || alias?.smtp?.host) return null
  return accounts.find((other) => other.id === via && canSendThrough(other)) ?? null
}

/** Where mail from an address of `acc` goes out when not through `acc`'s own
 * server: the name of the account it is linked to, or the host of the alias's
 * own SMTP server. Empty for `acc`'s own server. */
export function sendsThrough(acc: Account, email: string, accounts: Account[]): string {
  const host = aliasOf(acc, email)?.smtp?.host?.trim()
  if (host) return host
  const via = sendsVia(acc, email, accounts)
  return via ? via.display_name || via.email : ''
}

function aliasOf(acc: Account, email: string): Alias | undefined {
  const addr = email.trim().toLowerCase()
  return (acc.aliases ?? []).find((alias) => alias.email.trim().toLowerCase() === addr)
}

/** Whether an alias can be linked to send through this account: any mail
 * account, including one that needs reconnecting, so the link survives it. */
export function canSendThrough(acc: Account): boolean {
  return acc.provider !== 'rss' && acc.auth_type !== 'rss' && acc.auth_type !== 'local' && !isLocalAccountId(acc.id)
}

// The account an address belongs to, as its own address or one of its aliases.
// Mail from such an address is us, so it is drawn with the account's avatar
// rather than whatever the address resolves to (a Gravatar, or the favicon of
// our own domain). `preferId` settles an address two accounts both send as.
export function accountOwning(accounts: Account[], email: string | undefined, preferId?: string): Account | undefined {
  const addr = email?.trim().toLowerCase()
  if (!addr) return undefined
  const owns = (acc: Account) => accountIdentities(acc).some((identity) => identity.email.trim().toLowerCase() === addr)
  return accounts.find((acc) => acc.id === preferId && owns(acc)) ?? accounts.find(owns)
}

// Optimistically flip a boolean account field in local state, persist it via the
// given bridge method, and revert if the call fails. Backs the per-account
// toggles (images, unified-inbox inclusion, mute, pause).
async function setAccountFlag(
  accountId: string,
  field: 'load_remote_images' | 'conversation_html' | 'included_in_unified' | 'muted' | 'paused',
  method: string,
  enabled: boolean,
) {
  const previous = accounts$.get()
  accounts$.set(previous.map((acc) => (acc.id === accountId ? { ...acc, [field]: enabled } : acc)))
  try {
    await invoke(method, { id: accountId, enabled })
  } catch (error) {
    accounts$.set(previous)
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateSetting'), 'error')
  }
}

// Toggle whether an account renders remote (URL-based) inline images.
export function setAccountImages(accountId: string, enabled: boolean) {
  return setAccountFlag(accountId, 'load_remote_images', 'account.setImages', enabled)
}

// Toggle whether conversation bubbles render original HTML when available.
export function setAccountConversationHtml(accountId: string, enabled: boolean) {
  return setAccountFlag(accountId, 'conversation_html', 'account.setConversationHtml', enabled)
}

// Toggle whether an account's inbox folds into the unified inbox.
export function setAccountUnified(accountId: string, enabled: boolean) {
  return setAccountFlag(accountId, 'included_in_unified', 'account.setUnified', enabled)
}

// Toggle whether an account raises desktop notifications for new mail. When
// muted, messages still arrive and the UI refreshes; only the OS toast is gone.
export function setAccountMuted(accountId: string, enabled: boolean) {
  return setAccountFlag(accountId, 'muted', 'account.setMuted', enabled)
}

// Pause/resume automatic checking for new messages. While paused, the sidecar
// stops the IDLE watcher and skips background syncs for the account.
export function setAccountPaused(accountId: string, enabled: boolean) {
  return setAccountFlag(accountId, 'paused', 'account.setPaused', enabled)
}

export async function setAccountSaveSentCopy(accountId: string, value: boolean | null) {
  const previous = accounts$.get()
  accounts$.set(previous.map((acc) => (acc.id === accountId ? { ...acc, save_sent_copy: value } : acc)))
  try {
    await invoke('account.setSaveSentCopy', { id: accountId, value })
  } catch (error) {
    accounts$.set(previous)
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateSentCopy'), 'error')
  }
}

/** Choose the calendar an account's accepted invitations go in: a synced
 * calendar's id, '' for this device, or null to follow the app-wide choice. */
export async function setAccountInviteCalendar(accountId: string, value: string | null) {
  const previous = accounts$.get()
  accounts$.set(previous.map((acc) => (acc.id === accountId ? { ...acc, invite_calendar: value } : acc)))
  try {
    await invoke('account.setInviteCalendar', { id: accountId, value })
  } catch (error) {
    accounts$.set(previous)
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateInviteCalendar'), 'error')
  }
}

export const NO_COMPOSE_DEFAULTS: ComposeDefaults = { from: '', reply_to: '', cc: '', bcc: '' }

// In order: each edit of a field saves, and an older one must not land last.
let composeDefaultsWrites: Promise<unknown> = Promise.resolve()
// What the core last accepted, for the accounts with edits still being saved.
const savedComposeDefaults = new Map<string, { value: ComposeDefaults | null; pending: number }>()

/** Set the From, Reply-To, Cc and Bcc an account's new mail starts with, or null for
 * none. Resolves to whether they were saved. */
export function setAccountComposeDefaults(accountId: string, defaults: ComposeDefaults | null): Promise<boolean> {
  const saved = savedComposeDefaults.get(accountId) ?? {
    value: accounts$.peek().find((acc) => acc.id === accountId)?.compose_defaults ?? null,
    pending: 0,
  }
  saved.pending++
  savedComposeDefaults.set(accountId, saved)
  const show = (value: ComposeDefaults | null) =>
    accounts$.set(accounts$.peek().map((acc) => (acc.id === accountId ? { ...acc, compose_defaults: value } : acc)))
  show(defaults)
  const write = composeDefaultsWrites.then(async () => {
    try {
      await invoke('account.setComposeDefaults', { id: accountId, ...(defaults ?? NO_COMPOSE_DEFAULTS) })
      saved.value = defaults
      return true
    } catch (error) {
      // Unless a later edit is already shown.
      if (accounts$.peek().find((acc) => acc.id === accountId)?.compose_defaults === defaults) show(saved.value)
      showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateComposeDefaults'), 'error')
      return false
    } finally {
      if (--saved.pending === 0) savedComposeDefaults.delete(accountId)
    }
  })
  composeDefaultsWrites = write
  return write
}

export async function setRSSSyncInterval(accountId: string, minutes: number) {
  const nextMinutes = Math.min(1440, Math.max(5, Math.round(minutes)))
  const previous = accounts$.get()
  accounts$.set(
    previous.map((acc) => (acc.id === accountId ? { ...acc, rss_sync_interval_minutes: nextMinutes } : acc)),
  )
  try {
    await invoke('account.setRSSSyncInterval', { id: accountId, minutes: nextMinutes })
  } catch (error) {
    accounts$.set(previous)
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateSyncInterval'), 'error')
  }
}

export async function setAccountChatWallpaper(accountId: string, wallpaper: ChatWallpaper | null) {
  const previous = accounts$.get()
  accounts$.set(previous.map((acc) => (acc.id === accountId ? { ...acc, chat_wallpaper: wallpaper } : acc)))
  try {
    await invoke('account.setChatWallpaper', { id: accountId, wallpaper })
  } catch (error) {
    accounts$.set(previous)
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateChatBackground'), 'error')
  }
}

export async function writeAccountChatWallpaperFile(
  accountId: string,
  file: { name: string; mime: string; data: string },
) {
  const res = await invoke<{ url: string }>('account.writeChatWallpaperFile', {
    id: accountId,
    filename: file.name,
    mime: file.mime,
    data: file.data,
  })
  return res.url
}

export async function deleteAccount(accountId: string) {
  const local = isLocalAccountId(accountId)
  const account = accounts$.peek().find((acc) => acc.id === accountId)
  const syncStatus = sync$.status.peek()
  const syncChoices = sync$.choices.peek()

  if (!local && account && isAccountSynced(account, syncStatus, syncChoices)) {
    const otherDevices = sync$.devices.peek().filter((device) => !device.this_device && !device.pending).length
    const lines = [
      otherDevices > 0
        ? t('sync.removeAccount.alsoRemovesDevices', { count: otherDevices })
        : t('sync.removeAccount.alsoRemovesStore'),
    ]
    if (syncChoices.scope.all) {
      lines.push(t('sync.removeAccount.switchesToSelected'))
    }
    const choice = await chooseAction({
      title: t('sync.removeAccount.title'),
      message: lines.join('\n'),
      confirmLabel: t('sync.removeAccount.everywhere'),
      alternateLabel: t('sync.removeAccount.onlyThisDevice'),
      cancelLabel: t('buttons.cancel'),
      tone: 'danger',
    })
    if (!choice) return
    if (choice === 'alternate') {
      const naturalId = syncNaturalAccountId(account)
      const nextAccounts = syncChoices.scope.all
        ? [
            ...new Set([
              ...accounts$
                .peek()
                .filter((acc) => acc.id !== accountId && isSyncableAccount(acc))
                .map(syncNaturalAccountId),
              ...sync$.accountsDirectory
                .peek()
                .map((entry) => (entry.engine === 'rss' ? entry.id : entry.email.trim().toLowerCase() || entry.id)),
            ]),
          ].filter((id) => id !== naturalId)
        : syncChoices.scope.accounts.filter((id) => id !== naturalId)
      try {
        await saveSyncChoices({
          ...syncChoices,
          scope: { all: false, accounts: nextAccounts },
        })
      } catch (error) {
        showToast(error instanceof Error ? error.message : t('accounts.toast.failedToRemove'), 'error')
        return
      }
    }
  } else if (
    !(await confirmAction(
      local
        ? {
            title: t('accounts.local.removeTitle'),
            message: t('accounts.local.removeMessage'),
            confirmLabel: t('accounts.local.removeConfirm'),
            tone: 'danger',
          }
        : {
            title: 'Remove account?',
            message: 'This account will be removed from Meron.',
            confirmLabel: 'Remove',
            tone: 'danger',
          },
    ))
  ) {
    return
  }
  try {
    await invoke('account.remove', { id: accountId })
    // Views and reveals are kept by thread and message id, not by account, so
    // the removed account's go the only way they can: all at once.
    forgetThreadViews()
    showToast(t('accounts.toast.accountRemoved'))
    await boot()
  } catch (error) {
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToRemove'), 'error')
  }
}

export async function reorderAccounts(oldIndex: number, newIndex: number) {
  const previous = accounts$.get()
  const accounts = [...previous]
  const [removed] = accounts.splice(oldIndex, 1)
  accounts.splice(newIndex, 0, removed)
  accounts$.set(accounts)
  try {
    await invoke('account.reorder', { accounts: accounts.map((acc) => acc.id) })
  } catch (error) {
    accounts$.set(previous)
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToReorder'), 'error')
  }
}

export async function reorderAccountIds(accountIds: string[]) {
  const previous = accounts$.get()
  const byId = new Map(previous.map((account) => [account.id, account]))
  const next = accountIds.flatMap((id) => {
    const account = byId.get(id)
    return account ? [account] : []
  })
  if (next.length !== previous.length) return
  accounts$.set(next)
  try {
    await invoke('account.reorder', { accounts: accountIds })
  } catch (error) {
    accounts$.set(previous)
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToReorder'), 'error')
  }
}

// Set a friendly name/label for an account.
export async function setAccountName(accountId: string, name: string) {
  const previous = accounts$.get()
  accounts$.set(previous.map((acc) => (acc.id === accountId ? { ...acc, display_name: name } : acc)))
  try {
    await invoke('account.setName', { id: accountId, name })
  } catch (error) {
    accounts$.set(previous)
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateAccountName'), 'error')
  }
}

// Set or clear (null) the colour that marks an account's rows in mixed lists.
export async function setAccountColor(accountId: string, color: string | null) {
  const previous = accounts$.get()
  accounts$.set(previous.map((acc) => (acc.id === accountId ? { ...acc, color } : acc)))
  try {
    await invoke('account.setColor', { id: accountId, color: color ?? '' })
  } catch (error) {
    accounts$.set(previous)
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateSetting'), 'error')
  }
}

// Set the sender name (outgoing mail From display name) for an account.
export async function setAccountSenderName(accountId: string, name: string) {
  const previous = accounts$.get()
  accounts$.set(previous.map((acc) => (acc.id === accountId ? { ...acc, sender_name: name } : acc)))
  try {
    await invoke('account.setSenderName', { id: accountId, name })
  } catch (error) {
    accounts$.set(previous)
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateSenderName'), 'error')
  }
}

export async function writeAccountAvatarFile(accountId: string, file: { name: string; mime: string; data: string }) {
  const res = await invoke<{ url: string }>('account.writeAvatarFile', {
    id: accountId,
    filename: file.name,
    mime: file.mime,
    data: file.data,
  })
  return res.url
}

export async function setAccountAvatar(accountId: string, avatarUrl: string) {
  const previous = accounts$.get()
  const nextUrl = avatarUrl.trim()
  accounts$.set(previous.map((acc) => (acc.id === accountId ? { ...acc, avatar_url: nextUrl } : acc)))
  try {
    await invoke('account.setAvatar', { id: accountId, avatar_url: nextUrl })
    return true
  } catch (error) {
    accounts$.set(previous)
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateAvatar'), 'error')
    return false
  }
}

// Point one account at its own proxy, at the app-wide one, or at a direct
// connection. Takes effect as the account's connections are re-established.
export async function setAccountProxy(accountId: string, proxy: AccountProxy) {
  const previous = accounts$.get()
  accounts$.set(previous.map((acc) => (acc.id === accountId ? { ...acc, proxy } : acc)))
  try {
    await invoke('account.setProxy', { id: accountId, proxy })
  } catch (error) {
    accounts$.set(previous)
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateProxy'), 'error')
  }
}

// Set this account's signature choice. `null` clears the override, so the
// account follows the app-wide signature again.
/**
 * The signature writes still outstanding for one account.
 *
 * They are chained rather than fired in parallel: the settings editor can start
 * two in quick succession (the mode the user picked, then its editor's pending
 * text), and unordered bridge calls would let the older content land last.
 *
 * `persisted` is what the store is known to hold — which is what a failed write
 * rolls back to. The optimistic value is not that: two failures in a row would
 * otherwise leave the screen showing a value that never reached the database.
 * The entry is dropped once the chain drains, so the next edit reads a fresh
 * baseline.
 */
type SignatureWrites = { chain: Promise<void>; persisted: Account['signature'] }
const signatureWrites = new Map<string, SignatureWrites>()

function applyAccountSignature(accountId: string, signature: Account['signature']) {
  accounts$.set(accounts$.peek().map((acc) => (acc.id === accountId ? { ...acc, signature } : acc)))
}

/** Persist an account's signature choice. Resolves false when it did not land. */
export async function setAccountSignature(accountId: string, signature: AccountSignature | null): Promise<boolean> {
  const outstanding = signatureWrites.get(accountId)
  const entry: SignatureWrites = outstanding ?? {
    chain: Promise.resolve(),
    persisted: accounts$.peek().find((acc) => acc.id === accountId)?.signature ?? null,
  }
  applyAccountSignature(accountId, signature)

  let stored = false
  const write = async () => {
    try {
      await invoke('account.setSignature', { id: accountId, signature })
      entry.persisted = signature
      stored = true
    } catch (error) {
      // Roll back to what the store actually holds, and only while the screen
      // still shows the value this call set: a later write that already landed
      // must not be undone by an earlier one failing.
      if (accounts$.peek().find((acc) => acc.id === accountId)?.signature === signature) {
        applyAccountSignature(accountId, entry.persisted)
      }
      showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateSignature'), 'error')
    }
  }

  const chained = entry.chain.then(write, write)
  entry.chain = chained
  signatureWrites.set(accountId, entry)
  await chained
  if (signatureWrites.get(accountId)?.chain === chained) signatureWrites.delete(accountId)
  return stored
}

/** Give an alias its own SMTP server, or take it away with null. The core
 * signs in with `password` before saving anything (an empty one keeps the
 * saved password for an unchanged server), so this throws with the server's
 * answer when the settings don't work. */
export async function setAliasSmtp(accountId: string, email: string, smtp: AliasSmtp | null, password = '') {
  await invoke('account.setAliasSmtp', { id: accountId, email, smtp, password })
  const addr = email.trim().toLowerCase()
  accounts$.set(
    accounts$.get().map((acc) =>
      acc.id !== accountId
        ? acc
        : {
            ...acc,
            aliases: (acc.aliases ?? []).map((alias) =>
              alias.email.trim().toLowerCase() !== addr
                ? alias
                : smtp
                  ? { ...alias, smtp, send_via: undefined }
                  : { ...alias, smtp: undefined },
            ),
          },
    ),
  )
}

// Replace an account's send-as aliases (the whole list). The sidecar normalizes
// entries (trim, drop blank emails, dedupe by email).
export async function setAccountAliases(accountId: string, aliases: Alias[]) {
  const previous = accounts$.get()
  accounts$.set(previous.map((acc) => (acc.id === accountId ? { ...acc, aliases } : acc)))
  try {
    await invoke('account.setAliases', { id: accountId, aliases })
  } catch (error) {
    accounts$.set(previous)
    showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateAliases'), 'error')
  }
}
