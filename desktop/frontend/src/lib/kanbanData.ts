import { isViewAccount } from './customViews'
import { chatAccountOf, isChatSource, spaceOf } from './chatSources'
import { chatText, serviceName } from '../components/chats/labels'
import { chats$ } from '../states/chats'
import type { StarredPage, SyncResult } from '../generated/protocol'
import { useRef } from 'react'
import { useValue } from '@legendapp/state/react'
import { invoke } from './bridge'
import { folderLeafName } from './folderTree'
import { feedInboxName, labelThreads, newestThreadFirst } from './threadActions'
import { accounts$, isLocalAccountId, unifiedAccounts } from '../states/accounts'
import {
  getAllKanbanColumns,
  getKanbanColumns,
  kanbanBoardColumnKey,
  kanbanColumnKey,
  kanban$,
  narrowKanbanQuery,
  type KanbanColumn,
} from '../states/kanban'
import { beginThreadListRead, mail$, nextSelectedAfterRefresh } from '../states/mail'
import { updateCachedFolderUnread } from '../states/mailFolders'
import { showToast, ui$ } from '../states/ui'
import { compose$ } from '../states/composeState'
import type { FilterMode, SearchScope } from '../states/ui'
import { accountFolderForRole, unifiedFolderLabel, unifiedFolderRole, type UnifiedFolderRole } from './unifiedFolders'
import type { Account, Folder, Message, ThreadListPage } from '../types'
import type { ThreadContextAction, ThreadContextActionDetail } from '../components/threads/ThreadContextMenu'

export const COLUMN_LIMIT = 50
// How deep a reload re-reads a scrolled column (mobile's MAILBOX_MAX_RELOAD_DEPTH).
const COLUMN_MAX_RELOAD_DEPTH = 500
// How many further pages a reload may read to get back to the oldest card shown.
const COLUMN_RELOAD_TOP_UP_PAGES = 10
export const KANBAN_COLUMN_MINIMIZED_WIDTH = 48
export const SEARCH_DEBOUNCE_MS = 300

const columnLoadVersions = new Map<string, number>()
// The query and filters each column's stored cursor was issued for. A cursor only
// continues the listing that produced it, so the next page is asked for with this
// view rather than whatever the search box or filters say by then.
const columnCursorViews = new Map<string, ColumnView>()
// The limit each column's listing has been read with so far, page by page. The
// core's limit counts message headers, which group into fewer threads, so a
// reload re-reads this many rather than the number of cards on screen.
const columnReadDepths = new Map<string, number>()
const KANBAN_SYNC_TIMEOUT_MS = 130_000
// A first look at a folder that was never synced answers from an empty cache, so
// the column waits this long for the background sync the read kicked off rather
// than claiming the folder is empty.
const KANBAN_FIRST_SYNC_TIMEOUT_MS = 20_000

type MailSyncEvent = {
  account?: string
  folder?: string
  message?: string
}

function waitForKanbanSync(
  accountIds: string[],
  folderId: string,
  timeoutMs = KANBAN_SYNC_TIMEOUT_MS,
  // A unified column asks each account for its *own* mailbox, so one folder id
  // cannot match every event it is waiting on. When given, any of these counts.
  folderIds?: Set<string>,
) {
  const eventsOn = (window as any).runtime?.EventsOn
  if (typeof eventsOn !== 'function') {
    return {
      promise: Promise.resolve(),
      cancel: () => {},
    }
  }

  const pending = new Set(accountIds)
  let settled = false
  let resolvePromise: () => void
  let rejectPromise: (error: Error) => void
  const promise = new Promise<void>((resolve, reject) => {
    resolvePromise = resolve
    rejectPromise = reject
  })
  const subscriptions: unknown[] = []
  let timeout: number | undefined

  const cleanup = () => {
    if (timeout !== undefined) window.clearTimeout(timeout)
    for (const unsubscribe of subscriptions) {
      if (typeof unsubscribe === 'function') unsubscribe()
    }
  }
  const finish = (error?: Error) => {
    if (settled) return
    settled = true
    cleanup()
    if (error) rejectPromise(error)
    else resolvePromise()
  }
  const folderAccepted = (synced: string) =>
    folderIds ? [...folderIds].some((wanted) => folderMatches(wanted, synced)) : folderMatches(folderId, synced)
  const matches = (detail: MailSyncEvent) =>
    !!detail?.account && pending.has(detail.account) && (!detail.folder || folderAccepted(detail.folder))
  const completeAccount = (detail: MailSyncEvent) => {
    if (!matches(detail)) return
    pending.delete(detail.account!)
    if (pending.size === 0) finish()
  }
  const failAccount = (detail: MailSyncEvent) => {
    if (!detail?.account || !pending.has(detail.account)) return
    // Reject even on a bare budget expiry: the core has already dropped this
    // folder's sync future by the time it emits, so no mail.synced for this
    // mailbox can follow; waiting would only stall until our own
    // timeoutMs. Whether the banner shows the error is a separate question.
    finish(new Error(detail.message || 'Sync failed'))
  }

  subscriptions.push(eventsOn('mail.synced', completeAccount))
  subscriptions.push(eventsOn('mail.newMessages', completeAccount))
  subscriptions.push(eventsOn('mail.syncError', failAccount))
  timeout = window.setTimeout(() => finish(new Error('Sync timed out')), timeoutMs)

  return {
    promise,
    cancel: () => {
      if (settled) return
      settled = true
      cleanup()
    },
  }
}

export function searchScopeColumn(scope: string): KanbanColumn | null {
  if (!scope || scope === 'all') return null
  const [accountId, folderId] = scope.split('\n')
  if (!accountId || !folderId) return null
  return { accountId, folderId }
}

// The columns the board search reads. A saved search column is one of them: the
// search narrows its own query (see narrowKanbanQuery). The scope is matched on
// the whole key, which only a saved search's query sets apart from its folder.
export function searchTargets(columns: KanbanColumn[], scope: string): KanbanColumn[] {
  if (!searchScopeColumn(scope)) return columns
  return columns.filter((column) => kanbanColumnKey(column) === scope)
}

// The full folder list used for column/scope labels: an account's own folders
// plus every account's folders (so a column can name a folder for an account
// other than the currently selected one).
export function mergeLabelFolders(folders: Folder[], foldersByAccount: Record<string, Folder[]>): Folder[] {
  return [...folders, ...Object.values(foldersByAccount).flat()]
}

// Read the per-account folder cache in a way memoization can trust. Legend-State
// mutates the raw object in place when a child node is set, so
// `useValue(mail$.foldersByAccount)` keeps handing back the *same* object
// reference after one account's list is replaced. The change does bubble up, so
// the component re-renders — but anything memoized on that reference (the column
// picker's folder tree, the label lookups) keeps its stale value, which is why a
// folder created in the app only showed up after a restart. Every write replaces
// an account's array wholesale, so comparing array identities is enough to know
// when to mint a fresh object.
export function useFoldersByAccount(): Record<string, Folder[]> {
  const byAccount = useValue(mail$.foldersByAccount)
  const snapshot = useRef<Record<string, Folder[]>>({})
  snapshot.current = nextFoldersSnapshot(snapshot.current, byAccount)
  return snapshot.current
}

// The comparison behind `useFoldersByAccount`, split out so it can be tested
// without a DOM renderer: a fresh object when any account's list was replaced (or
// an account came or went), the previous one otherwise so memos still hold.
export function nextFoldersSnapshot(
  previous: Record<string, Folder[]>,
  current: Record<string, Folder[]>,
): Record<string, Folder[]> {
  const keys = Object.keys(current)
  const changed = keys.length !== Object.keys(previous).length || keys.some((key) => previous[key] !== current[key])
  return changed ? { ...current } : previous
}

export function accountLabel(accountId: string, accounts: { id: string; email: string; display_name: string }[]) {
  if (accountId === 'unified') return 'Unified'
  if (isChatSource(accountId)) return chatAccountLabel(accountId)
  const account = accounts.find((item) => item.id === accountId)
  return account?.display_name || account?.email || accountId
}

/** A chat account by its service and name. */
export function chatAccountLabel(accountId: string): string {
  const account = chats$.accounts.get().find(({ id }) => id === chatAccountOf(accountId))
  return account ? `${serviceName(account.service)} · ${account.name}` : chatText('title')
}

/** The heading of a column of chats. The mark on its avatar tells the service. */
export function chatColumnTitle(column: KanbanColumn): string {
  const account = chats$.accounts.get().find(({ id }) => id === chatAccountOf(column.accountId))
  return spaceOf(column, chats$.folders.get())?.title || account?.name || chatText('title')
}

/** What a column of chats lists: a space, or all of an account's. */
function chatSourceLabel(column: KanbanColumn): string {
  return spaceOf(column, chats$.folders.get())?.title || chatAccountLabel(column.accountId)
}

export function isUnifiedStarredColumn(column: KanbanColumn): boolean {
  return column.accountId === 'unified' && column.folderId.toLowerCase() === 'starred'
}

export function folderLabel(column: KanbanColumn, folders: Folder[], accounts: Account[], t: (key: string) => string) {
  if (isChatSource(column.accountId)) return chatSourceLabel(column)
  const isInbox = column.folderId.toLowerCase() === 'inbox'
  // The unified view's synthetic folders are named after their role alone
  // ("Sent", "Archive") for the side nav, where the selected account already
  // says whose mail it is. Anywhere a column or header stands beside a single
  // account's, the qualified name is the one that reads unambiguously.
  if (column.accountId === 'unified') return unifiedFolderLabel(column.folderId, t)
  const isRSS = isRSSAccount(column.accountId, accounts)
  const found = folders.find((folder) => folder.account_id === column.accountId && folder.id === column.folderId)
  // Local folders have no Inbox: a view opened before any folder exists (or
  // after the last one went) is named after the account, not a missing Inbox.
  if (isLocalAccountId(column.accountId)) {
    return found?.name ? folderLeafName(found) : accountLabel(column.accountId, accounts)
  }
  if (isInbox) return isRSS ? feedInboxName() : t('folders.roles.inbox')
  if (!found?.name) return column.folderId
  // A column names its folder without the path above it ("Now", not
  // "[Gmail]/Now"); the folder switcher's tree still shows where it sits. Feed
  // titles are not paths, so a "/" in one stays.
  return isRSS ? found.name : folderLeafName(found)
}

export function searchColumnLabel(
  column: KanbanColumn,
  folders: Folder[],
  accounts: Account[],
  t: (key: string) => string = (key) => key,
) {
  if (column.accountId === 'unified') return unifiedFolderLabel(column.folderId, t)
  return `${accountLabel(column.accountId, accounts)} / ${folderLabel(column, folders, accounts, t)}`
}

/**
 * Display name for a thread's real folder when it differs from the folder
 * currently being viewed (e.g. an account-wide or `tag:` search surfacing mail
 * from Archive or Sent). Returns `undefined` when the thread already lives in
 * the viewed folder (or in Starred / RSS views).
 *
 * For unified views, compares against the thread's own account's folder for
 * the viewed role.
 */
export function foreignFolderLabel(
  thread: Pick<Message, 'account_id' | 'folder_id' | 'folder_role'>,
  viewedAccountId: string,
  viewedFolderId: string,
  folders: Folder[],
  foldersByAccount: Record<string, Folder[]>,
  accounts: Account[],
  t: (key: string) => string,
): string | undefined {
  if (!thread.folder_id || !viewedFolderId) return undefined
  if (viewedAccountId === 'unified' && viewedFolderId.toLowerCase() === 'starred') return undefined
  if (isRSSAccount(thread.account_id, accounts)) return undefined

  if (viewedAccountId === 'unified') {
    const role = unifiedFolderRole(viewedFolderId)
    const accountFolders = foldersByAccount[thread.account_id]
    const expected = accountFolderForRole(accountFolders, role) ?? (role === 'inbox' ? 'INBOX' : undefined)
    if (expected) {
      if (folderMatches(expected, thread.folder_id)) return undefined
    } else if (thread.folder_role === role || folderMatches(role, thread.folder_id)) {
      return undefined
    }
  } else if (!isViewAccount(viewedAccountId) && folderMatches(viewedFolderId, thread.folder_id)) {
    return undefined
  }

  return folderLabel(
    { accountId: thread.account_id, folderId: thread.folder_id },
    [...(foldersByAccount[thread.account_id] ?? []), ...folders],
    accounts,
    t,
  )
}

/// Every column an account-wide cache change can touch. `mail.sentCopyCached`
/// names no folder — the reply that landed sits in whichever mailbox holds its
/// conversation — so folder matching has nothing to work with and each of the
/// account's columns has to re-read. Unified columns match any account, exactly
/// as `kanbanColumnMatchesMailEvent` assumes for its own event.
export function kanbanColumnCoversAccount(column: KanbanColumn, accountId: string): boolean {
  return column.accountId === 'unified' || column.accountId === accountId
}

export function kanbanColumnMatchesMailEvent(
  column: KanbanColumn,
  accountId: string,
  folderId: string | undefined,
  foldersByAccount: Record<string, Folder[]>,
): boolean {
  // A tag search reads the whole account, whatever folder anchors it.
  if (columnReadsTags(column)) return kanbanColumnCoversAccount(column, accountId)
  if (column.accountId !== 'unified') {
    return column.accountId === accountId && folderMatches(column.folderId, folderId)
  }
  if (isUnifiedStarredColumn(column)) return true
  const role = unifiedFolderRole(column.folderId)
  if (!folderId) return role === 'inbox'
  const accountFolder = accountFolderForRole(foldersByAccount[accountId], role) ?? (role === 'inbox' ? 'inbox' : '')
  return !!accountFolder && folderMatches(accountFolder, folderId)
}

type EventsOn = (name: string, callback: (detail: { account?: string; folder?: string }) => void) => unknown

export function subscribeKanbanMailReloads(eventsOn: EventsOn): () => void {
  // Coalesce reloads. At startup each account is synced separately, so a board
  // showing N accounts gets N mail.synced events back-to-back — and each event
  // would otherwise re-fetch every matching column once. Collect the columns to
  // reload (keyed by column key, latest query wins) and flush them once after a
  // short quiet window so a burst of syncs costs one threadList per column.
  const pending = new Map<string, { column: KanbanColumn; query: string }>()
  let flushTimer: number | undefined
  const flush = () => {
    flushTimer = undefined
    const jobs = [...pending.values()]
    pending.clear()
    for (const job of jobs) {
      void loadKanbanColumn(job.column, false, job.query)
    }
  }
  const reload = (detail: { account?: string; folder?: string }, accountWide = false) => {
    const account = detail?.account
    if (!account) return
    const query = kanban$.searchQuery.peek().trim()
    const scope = kanban$.searchScope.peek()
    const folders = mail$.foldersByAccount.peek()
    // Only the open board renders, and its columns are the only ones whose
    // cache anything reads; a board opened later reloads its columns on mount
    // (with a real refresh). Read the active board here rather than closing
    // over the prop so the effect can stay mounted for the session.
    for (const column of getKanbanColumns(kanban$.activeBoardId.peek())) {
      const key = kanbanColumnKey(column)
      const columnQuery = query && (scope === 'all' || scope === key) ? query : ''
      // A feed account syncs as one "inbox", but its folders list feeds too.
      const matches =
        accountWide || account.startsWith('rss-')
          ? kanbanColumnCoversAccount(column, account)
          : kanbanColumnMatchesMailEvent(column, account, detail?.folder, folders)
      if (matches) {
        pending.set(key, { column, query: columnQuery })
      }
    }
    // Leading-window collect: the first event arms the flush; later events in
    // the window just add to the pending set, bounding latency at ~250ms.
    if (pending.size > 0 && flushTimer === undefined) {
      flushTimer = window.setTimeout(flush, 250)
    }
  }
  const offSynced = eventsOn('mail.synced', reload)
  const offNew = eventsOn('mail.newMessages', reload)
  const offSentCopy = eventsOn('mail.sentCopyCached', (detail) => reload(detail, true))
  return () => {
    if (flushTimer !== undefined) window.clearTimeout(flushTimer)
    if (typeof offSynced === 'function') offSynced()
    if (typeof offNew === 'function') offNew()
    if (typeof offSentCopy === 'function') offSentCopy()
  }
}

// Whether a column is in the active search's scope ("all" or this column's key).
export function columnSearchActive(key: string, searchQuery: string, searchScope: string): boolean {
  return !!searchQuery.trim() && (searchScope === 'all' || searchScope === key)
}

// Over a board wallpaper the usual translucent dark surface lets the image
// bleed through the column, so it swaps to a more opaque, blurred one.
export function columnSearchHighlightClass(active: boolean, overWallpaper = false): string {
  if (active) return 'border-accent/70 ring-2 ring-accent/20 bg-chats dark:bg-black/35'
  return overWallpaper
    ? 'border-border bg-chats/95 backdrop-blur-sm dark:bg-black/45'
    : 'border-border bg-chats dark:bg-black/20'
}

// A column a drag can't land in is drawn as refused rather than inviting, so the
// user sees the "no" before letting go; the reason itself is shown on hover and
// repeated as a toast if they drop anyway.
export function columnDropTargetClass(isOver: boolean, blocked = false): string {
  if (blocked) {
    return isOver
      ? 'border-red-400 bg-red-500/10 ring-2 ring-red-400/40 dark:border-red-900/70'
      : 'border-dashed opacity-60'
  }
  return isOver ? 'border-accent bg-accent/10 ring-2 ring-accent/35 dark:bg-accent/15' : ''
}

// A column only ever changes slots sideways. Left free, a column dragged past
// the board's bottom edge grows the scroll area and auto-scroll chases it. Cards
// share the DndContext and still move freely.
export function restrictColumnDragToHorizontal<T extends { x: number; y: number }>(args: {
  transform: T
  active: { data: { current?: Record<string, unknown> } } | null
}): T {
  if (args.active?.data.current?.type !== 'column') return args.transform
  return { ...args.transform, y: 0 }
}

/**
 * Why a drop was refused, as locale keys — the reason is shown on the column
 * while dragging and toasted if the card is dropped anyway, so it is translated
 * where it is rendered rather than here (this stays pure and testable).
 */
export const KANBAN_DROP_REASONS = {
  unifiedTarget: 'kanban.drop.unifiedTarget',
  savedSearchTarget: 'kanban.drop.savedSearchTarget',
  unknownOrigin: 'kanban.drop.unknownOrigin',
  feedToMail: 'kanban.drop.feedToMail',
  mailToFeed: 'kanban.drop.mailToFeed',
  chatTarget: 'kanban.drop.chatTarget',
} as const

/**
 * The locale keys the kanban move path toasts once a drop is under way. Kept
 * beside the refusal keys so both sets are covered by the same catalogue test.
 */
export const KANBAN_MOVE_MESSAGES = {
  moved: 'kanban.move.moved',
  failed: 'kanban.move.failed',
  copyFailed: 'kanban.move.copyFailed',
  noMatchingMessages: 'kanban.move.noMatchingMessages',
  copiedNotRemoved: 'kanban.move.copiedNotRemoved',
  copiedNotRemovedReason: 'kanban.move.copiedNotRemovedReason',
} as const

/** The tag a column lists, when its saved search is exactly one `tag:` term. */
export function columnTag(column: KanbanColumn): string | undefined {
  // The unified Starred view filters its own list: a tag alone can't join it.
  if (isUnifiedStarredColumn(column)) return undefined
  return column.query?.match(/^tag:([^\s"]+)$/)?.[1]?.toLowerCase()
}

/** Whether a column's saved search uses tags at all, alone or among other terms. */
export function columnReadsTags(column: KanbanColumn): boolean {
  return /(^|\s)tag:\S/i.test(column.query ?? '')
}

/**
 * What dropping `thread` from `source` onto `target` would do: the move and the
 * mailbox it leaves from, nothing, or a refusal to explain. A unified column
 * names a role across accounts rather than one mailbox, so a thread dragged out
 * of one takes its origin from the card itself; every other column is its own
 * origin. Pure, so the drop handler and the drag-time column styling agree.
 *
 * With `copy` (a Ctrl/Option drag) the thread stays where it is: a folder
 * target gets a copy, and a tag column adds its tag without taking the source
 * column's. Feeds have no copies, so a feed drag still moves.
 */
export type KanbanMoveResolution =
  | { kind: 'move'; origin: KanbanColumn; removeTag?: string }
  | { kind: 'copy'; origin: KanbanColumn }
  | { kind: 'tag'; add?: string; remove?: string }
  | { kind: 'noop' }
  | { kind: 'blocked'; reasonKey: string }

export function resolveKanbanMove(
  source: KanbanColumn,
  target: KanbanColumn,
  thread: (Pick<Message, 'account_id' | 'folder_id'> & Partial<Pick<Message, 'folder_role'>>) | undefined,
  accounts: { id: string; provider: string; auth_type: string; included_in_unified?: boolean }[],
  copy = false,
): KanbanMoveResolution {
  // Before any refusal: a card let go over its own column, unified and saved
  // search columns included, was never going anywhere.
  if (kanbanColumnKey(source) === kanbanColumnKey(target)) return { kind: 'noop' }
  if (isChatSource(target.accountId)) return { kind: 'blocked', reasonKey: KANBAN_DROP_REASONS.chatTarget }
  const sameColumn = (a: KanbanColumn, b: KanbanColumn) =>
    a.accountId === b.accountId && folderMatches(a.folderId, b.folderId)
  const sourceTag = columnTag(source)
  const targetTag = columnTag(target)
  // A tag column is a state rather than a place: dropping on it tags the thread
  // and leaves the mail where it is, taking the tag of the column it came from.
  if (targetTag) {
    if (targetTag === sourceTag) return { kind: 'noop' }
    if (!thread) return { kind: 'blocked', reasonKey: KANBAN_DROP_REASONS.unknownOrigin }
    if (isRSSAccount(thread.account_id, accounts)) {
      return { kind: 'blocked', reasonKey: KANBAN_DROP_REASONS.feedToMail }
    }
    // A column that would never list it: another account's, a unified one this
    // account stays out of, or any of them for mail thrown away, which tag
    // searches skip.
    const discarded = thread.folder_role === 'trash' || thread.folder_role === 'junk'
    const listed =
      target.accountId === 'unified'
        ? accounts.find((account) => account.id === thread.account_id)?.included_in_unified !== false
        : target.accountId === thread.account_id
    if (!listed || discarded) return { kind: 'blocked', reasonKey: KANBAN_DROP_REASONS.savedSearchTarget }
    return copy ? { kind: 'tag', add: targetTag } : { kind: 'tag', add: targetTag, remove: sourceTag }
  }
  if (target.accountId === 'unified') return { kind: 'blocked', reasonKey: KANBAN_DROP_REASONS.unifiedTarget }
  // A saved search only lists matches; a card dropped on it might not be one.
  if (target.query) return { kind: 'blocked', reasonKey: KANBAN_DROP_REASONS.savedSearchTarget }
  // A tag column spans folders, so like a unified one it leaves the origin to
  // the card. Dropped on its own folder, leaving the column is all that's left.
  if (sourceTag) {
    if (!thread) return { kind: 'blocked', reasonKey: KANBAN_DROP_REASONS.unknownOrigin }
    const origin = { accountId: thread.account_id, folderId: thread.folder_id }
    if (sameColumn(origin, target)) return copy ? { kind: 'noop' } : { kind: 'tag', remove: sourceTag }
    if (isRSSAccount(target.accountId, accounts)) {
      return { kind: 'blocked', reasonKey: KANBAN_DROP_REASONS.mailToFeed }
    }
    return copy ? { kind: 'copy', origin } : { kind: 'move', origin, removeTag: sourceTag }
  }
  if (source.accountId === 'unified' && !thread) {
    return { kind: 'blocked', reasonKey: KANBAN_DROP_REASONS.unknownOrigin }
  }
  // A card can come from a folder other than the column's (unified views, or
  // account-wide / tag searches), so the card's own account and folder are
  // always the real move origin when present.
  const origin: KanbanColumn =
    thread?.account_id && thread?.folder_id ? { accountId: thread.account_id, folderId: thread.folder_id } : source
  // The card's own mailbox can be the column it was dropped on — dragging out of
  // Unified Inbox onto that same account's Inbox column, or dragging a search
  // hit from Archive onto the Archive column.
  if (sameColumn(origin, target)) return { kind: 'noop' }
  const originRSS = isRSSAccount(origin.accountId, accounts)
  const targetRSS = isRSSAccount(target.accountId, accounts)
  if (originRSS && !targetRSS) return { kind: 'blocked', reasonKey: KANBAN_DROP_REASONS.feedToMail }
  if (!originRSS && targetRSS) return { kind: 'blocked', reasonKey: KANBAN_DROP_REASONS.mailToFeed }
  return copy && !originRSS ? { kind: 'copy', origin } : { kind: 'move', origin }
}

// Placeholder text for an empty column, branching on the active filter and
// whether a search hid otherwise-present threads.
export function columnEmptyText(
  filterMode: string,
  searchActive: boolean,
  hasRawThreads: boolean,
  isRss = false,
  attachmentsOnly = false,
): string {
  // RSS columns list feed subscriptions rather than mail threads, so the noun
  // shifts to match the user's mental model of the column.
  const noun = isRss ? 'feeds' : 'threads'
  // The attachments toggle narrows whatever the read-state filter shows.
  const withFiles = attachmentsOnly ? ' with attachments' : ''
  if (searchActive) {
    if (hasRawThreads && (filterMode !== 'all' || attachmentsOnly)) {
      if (filterMode === 'unread') return 'Matches hidden by Unread filter'
      if (filterMode === 'starred') return 'Matches hidden by Starred filter'
      return 'Matches hidden by Attachments filter'
    }
    if (filterMode === 'unread') return `No unread matches${withFiles}`
    if (filterMode === 'starred') return `No starred matches${withFiles}`
    return `No matches${withFiles}`
  }
  if (filterMode === 'unread') return `No unread ${noun}${withFiles}`
  if (filterMode === 'starred') return `No starred ${noun}${withFiles}`
  return `No ${noun}${withFiles}`
}

// The sidecar reports the canonical IMAP folder ("INBOX", actual name); match it
// against a stored column folderId, treating the inbox role case-insensitively.
export function folderMatches(folderId: string, synced: string | undefined): boolean {
  if (!synced) return false
  const norm = (value: string) => (value.toLowerCase() === 'inbox' ? 'inbox' : value)
  return norm(folderId) === norm(synced)
}

export function isRSSAccount(accountId: string, accounts: { id: string; provider: string; auth_type: string }[]) {
  const account = accounts.find((item) => item.id === accountId)
  return accountId.startsWith('rss-') || account?.provider === 'rss' || account?.auth_type === 'rss'
}

export function loadedUnreadCount(threads: Message[]): number {
  return threads.reduce((count, thread) => count + (thread.unread ? (thread.unread_count ?? 1) : 0), 0)
}

export function kanbanColumnUnreadCount(
  column: KanbanColumn,
  folderUnread: number | undefined,
  loadedThreads: Message[] = [],
): number {
  // The folder's total says nothing about how many of its matches are unread.
  if (isUnifiedStarredColumn(column) || column.query) return loadedUnreadCount(loadedThreads)
  return folderUnread ?? loadedUnreadCount(loadedThreads)
}

// Whether an empty first page for this column should wait for the background
// sync the read spawned. Only a single-account IMAP folder gets one: unified and
// starred columns aggregate folders, RSS syncs feeds, and a paused account never
// reports back.
function awaitsFirstSync(column: KanbanColumn): boolean {
  if (column.accountId === 'unified' || isUnifiedStarredColumn(column)) return false
  const account = accounts$.get().find((item) => item.id === column.accountId)
  if (!account || account.paused) return false
  return !isRSSAccount(column.accountId, accounts$.get())
}

type ColumnPage = {
  threads: Message[]
  folderUnread?: number
  folderUnreadByAccount?: Record<string, number>
  /** False when the core has no completed header sync recorded for this folder. */
  folderSynced?: boolean
  // Opaque next-page cursor for either a single-account or unified column.
  nextSingle: string
  // Legacy per-account cursors retained in state while persisted boards migrate.
  nextUnified: Record<string, string>
}

export function activeKanbanColumnFilter(column: KanbanColumn): FilterMode {
  return kanban$.filters[kanbanColumnKey(column)].peek() ?? kanban$.globalFilter.peek()
}

export function activeKanbanColumnAttachmentsOnly(column: KanbanColumn): boolean {
  return kanban$.attachmentsOnly[kanbanColumnKey(column)].peek() ?? kanban$.globalAttachmentsOnly.peek()
}

// The board search as it applies to this column: the query when the column is in
// the search's scope, '' otherwise. A reload triggered by anything other than the
// search itself (a filter toggle, the next page) must keep the column searched.
export function activeKanbanColumnQuery(column: KanbanColumn): string {
  const key = kanbanColumnKey(column)
  const query = kanban$.searchQuery.peek()
  return columnSearchActive(key, query, kanban$.searchScope.peek()) ? query.trim() : ''
}

type ColumnView = { query: string; scope: SearchScope; filter: FilterMode; attachments: boolean }

// `query` is the board search as it applies to the column; a saved search column
// is read with its own query narrowed by it.
function currentColumnView(column: KanbanColumn, query: string): ColumnView {
  const narrowed = narrowKanbanQuery(column.query, query)
  return {
    query: narrowed,
    // Scope only shapes a search; an unsearched column is the same either way.
    scope: narrowed ? kanban$.searchFolderScope.peek() : 'folder',
    filter: activeKanbanColumnFilter(column),
    attachments: activeKanbanColumnAttachmentsOnly(column),
  }
}

function sameColumnView(a: ColumnView | undefined, b: ColumnView): boolean {
  return !!a && a.query === b.query && a.scope === b.scope && a.filter === b.filter && a.attachments === b.attachments
}

// Fetch one page of a column's threads. `before` carries the cursors from the
// previous page; omit it for the first page. Unified columns page each account's
// inbox independently and only re-request accounts that still have a cursor.
async function fetchColumnThreads(
  column: KanbanColumn,
  refresh: boolean,
  view: ColumnView,
  before?: { single?: string; unified?: Record<string, string> },
  limit = COLUMN_LIMIT,
): Promise<ColumnPage> {
  const { query: trimmedQuery, scope, filter, attachments } = view
  if (isUnifiedStarredColumn(column)) {
    const result = await invoke<StarredPage>('mail.starredItems', {
      query: trimmedQuery,
      filter,
      attachments,
      limit,
      before_cursor: before?.single,
    })
    return {
      threads: result.items ?? [],
      folderUnread: undefined,
      folderUnreadByAccount: undefined,
      folderSynced: undefined,
      nextSingle: result.next_cursor ?? '',
      nextUnified: {},
    }
  }
  if (column.accountId === 'unified') {
    // The column names a role, not a folder: the core resolves each account's
    // own Sent/Archive/… and leaves out the ones whose server has none.
    const role = unifiedFolderRole(column.folderId)
    const result = await invoke<ThreadListPage>('mail.threadList', {
      account_id: 'unified',
      folder_id: role,
      folder_role: role,
      query: trimmedQuery,
      scope,
      filter,
      attachments,
      refresh,
      limit,
      before_cursor: before?.single,
    })
    return {
      threads: labelThreads(result.threads),
      folderUnread: result.folder_unread,
      folderUnreadByAccount: result.folder_unreads,
      folderSynced: undefined,
      nextSingle: result.next_cursor ?? '',
      nextUnified: {},
    }
  }

  const result = await invoke<ThreadListPage>('mail.threadList', {
    account_id: column.accountId,
    folder_id: column.folderId,
    query: trimmedQuery,
    scope,
    filter,
    attachments,
    refresh,
    limit,
    before_cursor: before?.single,
  })
  return {
    threads: labelThreads(result.threads),
    folderUnread: result.folder_unread,
    folderUnreadByAccount:
      typeof result.folder_unread === 'number' ? { [column.accountId]: result.folder_unread } : undefined,
    folderSynced: result.folder_synced,
    nextSingle: result.next_cursor ?? '',
    nextUnified: {},
  }
}

// Reading a thread marks it read on the backend, which fires `mail.synced` and
// reloads the column. Under the Unread filter the now-read thread drops out of
// the fresh fetch, so re-append any thread we just marked read (tracked in
// mail$.readThreads) that was showing before but the server no longer returns —
// the render-time filter (filterThreads) then keeps it pinned in place. Without
// this the just-read card vanishes the instant it's read.
function keepReadThreads(column: KanbanColumn, key: string, fetched: Message[]): Message[] {
  const filter = activeKanbanColumnFilter(column)
  if (filter === 'all') return fetched
  const readThreads = mail$.readThreads.peek()
  if (Object.keys(readThreads).length === 0) return fetched
  const fetchedIds = new Set(fetched.map((thread) => thread.thread_id))
  const tag = columnTag(column)
  const kept = (kanban$.threads[key].peek() ?? []).filter(
    (thread) =>
      readThreads[thread.thread_id] &&
      !fetchedIds.has(thread.thread_id) &&
      // Staying put for having been read is no reason to outlive the tag.
      (!tag || thread.tags?.includes(tag)),
  )
  if (kept.length === 0) return fetched
  return [...fetched, ...kept].sort(newestThreadFirst)
}

function oldestThreadDate(threads: Message[]): number | undefined {
  return threads.length > 0 ? Math.min(...threads.map((thread) => thread.date)) : undefined
}

// A background reload of the open column can drop the card the pane just moved
// to. Follow the next card still in that column. A reload the user started
// (search, filter) leaves the pane alone.
function followOpenKanbanCard(column: KanbanColumn, previous: Message[], visible: Message[], refresh: boolean) {
  if (refresh) return
  const paneId = kanban$.paneThreadId.peek()
  if (!paneId || visible.some((thread) => thread.thread_id === paneId)) return
  if (!previous.some((thread) => thread.thread_id === paneId)) return
  const boardId = kanban$.activeBoardId.peek()
  if (kanban$.paneColumnKey.peek() !== kanbanBoardColumnKey(boardId, column)) return
  const next = nextSelectedAfterRefresh(previous, visible, paneId)
  if (next === paneId) return
  // A next card kept in a tab shows there, never twice (see spec/tabs.json),
  // and Current, whose card left, closes.
  const kept = compose$.tabs.peek().some((tab) => tab.kind === 'thread' && tab.threadId === next)
  kanban$.paneThreadId.set(kept ? '' : next)
  if (ui$.selectedThread.peek() === paneId) ui$.selectedThread.set(next)
  if (kept && compose$.conversationThread.peek() === paneId) compose$.conversationThread.set('')
}

function showColumnThreads(
  column: KanbanColumn,
  key: string,
  threads: Message[],
  previous: Message[],
  refresh: boolean,
  read: ReturnType<typeof beginThreadListRead>,
) {
  const visible = read.filter(threads)
  followOpenKanbanCard(column, previous, visible, refresh)
  kanban$.threads[key].set(visible)
}

export async function loadKanbanColumn(column: KanbanColumn, refresh = false, query = '') {
  // Those of chats show what `chats$` holds.
  if (isChatSource(column.accountId)) return
  const key = kanbanColumnKey(column)
  const view = currentColumnView(column, query)
  const trimmedQuery = view.query
  const version = (columnLoadVersions.get(key) ?? 0) + 1
  columnLoadVersions.set(key, version)
  // Reloading the view already on screen (after a move, a sync, new mail) keeps
  // every page scrolled in so far; cutting back to the first page would shrink
  // the list under the reader and throw the scroll position. A new query or
  // filter starts over at one page.
  const sameView = sameColumnView(columnCursorViews.get(key), view)
  const depth = sameView ? (columnReadDepths.get(key) ?? 0) : 0
  const limit = Math.min(Math.max(COLUMN_LIMIT, depth), COLUMN_MAX_RELOAD_DEPTH)
  const shown = sameView ? (kanban$.threads[key].peek() ?? []) : []
  const oldestShown = oldestThreadDate(shown)
  const read = beginThreadListRead()
  kanban$.loading[key].set(true)
  try {
    const page = await fetchColumnThreads(column, refresh, view, undefined, limit)
    if (columnLoadVersions.get(key) !== version) return
    const { folderUnread, folderUnreadByAccount, folderSynced } = page
    let { threads, nextSingle, nextUnified } = page
    let readDepth = limit
    // The depth is only a first guess at how far the reader had scrolled: the
    // core may read past it (an attachments-filtered page skips empty stretches),
    // and the reload cap stops short of a very deep column. Read on until the
    // oldest card that was on screen is reached again.
    for (
      let extra = 0;
      oldestShown !== undefined &&
      nextSingle &&
      extra < COLUMN_RELOAD_TOP_UP_PAGES &&
      (oldestThreadDate(threads) ?? Infinity) > oldestShown;
      extra++
    ) {
      const more = await fetchColumnThreads(column, false, view, { single: nextSingle, unified: nextUnified })
      if (columnLoadVersions.get(key) !== version) return
      const seen = new Set(threads.map((thread) => thread.thread_id))
      threads = [...threads, ...more.threads.filter((thread) => !seen.has(thread.thread_id))]
      if (column.accountId === 'unified') threads.sort((a, b) => b.date - a.date)
      nextSingle = more.nextSingle
      nextUnified = more.nextUnified
      readDepth += COLUMN_LIMIT
    }
    // Only Inbox totals back the side-nav badges. A unified column on another
    // role reports that role's per-account unreads, which must not be written
    // to the cache under 'inbox' — that would overwrite the badge with, say,
    // the unread count of Trash.
    const unreadCacheFolder =
      column.accountId === 'unified' ? (unifiedFolderRole(column.folderId) === 'inbox' ? 'inbox' : '') : column.folderId
    if (unreadCacheFolder) {
      for (const [accountId, unread] of Object.entries(folderUnreadByAccount ?? {})) {
        updateCachedFolderUnread(accountId, unreadCacheFolder, unread)
      }
    }
    showColumnThreads(column, key, keepReadThreads(column, key, threads), shown, refresh, read)
    if (folderUnread !== undefined) kanban$.unreadCounts[key].set(folderUnread)
    kanban$.cursors[key].set(nextSingle)
    kanban$.accountCursors[key].set(nextUnified)
    columnCursorViews.set(key, view)
    columnReadDepths.set(key, readDepth)

    // A folder nobody has opened yet has nothing cached, so this read served an
    // empty page and only kicked off the background sync. Stay in the loading
    // state until that sync lands instead of flashing "no threads", then take
    // the freshly stored page.
    if (folderSynced === false && threads.length === 0 && refresh && !trimmedQuery && awaitsFirstSync(column)) {
      const completion = waitForKanbanSync([column.accountId], column.folderId, KANBAN_FIRST_SYNC_TIMEOUT_MS)
      try {
        await completion.promise
      } catch {
        return
      } finally {
        completion.cancel()
      }
      if (columnLoadVersions.get(key) !== version) return
      const synced = await fetchColumnThreads(column, false, view, undefined, limit)
      if (columnLoadVersions.get(key) !== version) return
      showColumnThreads(column, key, keepReadThreads(column, key, synced.threads), shown, refresh, read)
      if (synced.folderUnread !== undefined) kanban$.unreadCounts[key].set(synced.folderUnread)
      kanban$.cursors[key].set(synced.nextSingle)
      kanban$.accountCursors[key].set(synced.nextUnified)
    }
  } finally {
    read.dispose()
    if (columnLoadVersions.get(key) === version) {
      kanban$.loading[key].set(false)
    }
  }
}

// Sync one folder and resolve once it has landed, not once it is queued, so a
// caller going through several holds one mailbox session at a time. Failures are
// the caller's to ignore: this is for background refreshes.
export async function syncFolderAndWait(accountId: string, folder: string) {
  const completion = waitForKanbanSync([accountId], folder)
  try {
    await Promise.all([
      invoke<SyncResult>('mail.sync', { account_id: accountId, folder }).then((result) => {
        if (result?.online === false) throw new Error('Mail engine unavailable')
      }),
      completion.promise,
    ])
  } finally {
    completion.cancel()
  }
}

// Manually pull a single column's folder from the server, then reload it. Unlike
// the chat-view sync (which always targets the selected account's inbox), this is
// column-scoped: it syncs the exact account + folder the column shows. Unified
// columns sync each member account's inbox; the unified starred column has no
// remote folder to pull, so it just reloads. The reload keeps the board search
// that covers the column.
export async function syncKanbanColumn(column: KanbanColumn) {
  if (isChatSource(column.accountId)) return
  mail$.readThreads.set({})
  if (isUnifiedStarredColumn(column)) {
    await loadKanbanColumn(column, false, activeKanbanColumnQuery(column))
    return
  }

  // A sync names a real mailbox, so a unified column resolves its role against
  // each account's own folder list first. Accounts whose server has no such
  // folder are simply not synced — the same accounts the listing leaves out.
  const role = unifiedFolderRole(column.folderId)
  const targets =
    column.accountId === 'unified'
      ? unifiedAccounts().flatMap((account) => {
          // Inbox needs no lookup — every server has one and the core
          // canonicalises the name — so a cold folder cache still syncs it.
          // The other roles have no safe guess and sit the round out.
          const folder =
            accountFolderForRole(mail$.foldersByAccount[account.id].peek(), role) ??
            (role === 'inbox' ? 'inbox' : undefined)
          return folder ? [{ id: account.id, folder }] : []
        })
      : [{ id: column.accountId, folder: column.folderId }]
  if (targets.length === 0) {
    await loadKanbanColumn(column, false, activeKanbanColumnQuery(column))
    return
  }
  // The sync events name each account's own folder, so a unified column waits
  // on whichever folder it asked that account for.
  const completion = waitForKanbanSync(
    targets.map((target) => target.id),
    targets[0].folder,
    KANBAN_SYNC_TIMEOUT_MS,
    new Set(targets.map((target) => target.folder)),
  )
  try {
    const requests = targets.map((target) =>
      invoke<SyncResult>('mail.sync', { account_id: target.id, folder: target.folder }).then((result) => {
        if (result?.online === false) throw new Error('Mail engine unavailable')
      }),
    )
    await Promise.all([Promise.all(requests), completion.promise])
    await loadKanbanColumn(column, false, activeKanbanColumnQuery(column))
  } catch (error) {
    console.error('Kanban column sync failed:', error)
  } finally {
    completion.cancel()
  }
}

function columnHasMore(key: string, _unified: boolean): boolean {
  return !!(kanban$.cursors[key].get() ?? '')
}

// Append the next page of older threads to a column, de-duping by thread id. The
// scroll handler drives this; it no-ops once the cursors are exhausted. The page
// is asked for with the query and filters the stored cursor was issued for, and
// not at all while a reload is replacing the list (and the cursor with it).
export async function loadMoreKanbanColumn(column: KanbanColumn) {
  const key = kanbanColumnKey(column)
  const unified = column.accountId === 'unified'
  if (kanban$.loadingMore[key].get() || kanban$.loading[key].peek() || !columnHasMore(key, unified)) return
  const version = columnLoadVersions.get(key) ?? 0
  const view = columnCursorViews.get(key) ?? currentColumnView(column, activeKanbanColumnQuery(column))
  const read = beginThreadListRead()
  kanban$.loadingMore[key].set(true)
  try {
    const { threads, folderUnreadByAccount, nextSingle, nextUnified } = await fetchColumnThreads(column, false, view, {
      single: kanban$.cursors[key].get(),
      unified: kanban$.accountCursors[key].get(),
    })
    // A reload (new query, filter or sync) replaced the list meanwhile; this page
    // continues the old one and must not be appended to it.
    if ((columnLoadVersions.get(key) ?? 0) !== version) return
    const existing = kanban$.threads[key].get() ?? []
    const seen = new Set(existing.map((thread) => thread.thread_id))
    const merged = read.filter([...existing, ...threads.filter((thread) => !seen.has(thread.thread_id))])
    // As in loadKanbanColumn: only Inbox totals belong in the badge cache.
    const unreadCacheFolder = unified
      ? unifiedFolderRole(column.folderId) === 'inbox'
        ? 'inbox'
        : ''
      : column.folderId
    if (unreadCacheFolder) {
      for (const [accountId, unread] of Object.entries(folderUnreadByAccount ?? {})) {
        updateCachedFolderUnread(accountId, unreadCacheFolder, unread)
      }
    }
    if (unified) merged.sort((a, b) => b.date - a.date)
    followOpenKanbanCard(column, existing, merged, false)
    kanban$.threads[key].set(merged)
    columnReadDepths.set(key, (columnReadDepths.get(key) ?? COLUMN_LIMIT) + COLUMN_LIMIT)
    kanban$.cursors[key].set(nextSingle)
    kanban$.accountCursors[key].set(nextUnified)
  } finally {
    read.dispose()
    kanban$.loadingMore[key].set(false)
  }
}

export async function refreshKanbanContextAction(
  source: KanbanColumn,
  action: ThreadContextAction,
  detail: ThreadContextActionDetail | undefined,
  sourceQuery: string,
) {
  const columns = [source]
  if ((action === 'move' || action === 'copy') && detail?.targetFolderId) {
    const targetAccountId = detail.targetAccountId ?? source.accountId
    // A feed is listed in its folder and in its account's All feeds, so moving
    // one changes lists the source and target columns may not be: every column
    // of either feed account is read again.
    const feedAccounts = [source.accountId, targetAccountId].filter((id) => id.startsWith('rss-'))
    for (const column of getAllKanbanColumns()) {
      const target = column.accountId === targetAccountId && column.folderId === detail.targetFolderId
      if (!target && !feedAccounts.includes(column.accountId)) continue
      if (columns.some((item) => kanbanColumnKey(item) === kanbanColumnKey(column))) continue
      columns.push(column)
    }
  }
  await Promise.all(
    columns.map((column) =>
      loadKanbanColumn(
        column,
        false,
        kanbanColumnKey(column) === kanbanColumnKey(source) ? sourceQuery : activeKanbanColumnQuery(column),
      ),
    ),
  )
}
