import { invoke } from '../lib/bridge'
import { t } from '../lib/i18n'
import { isRssAccount } from '../lib/threadActions'
import { boot } from '../boot'
import type { Account, Message } from '../types'
import { errorMessage } from '../lib/errors'
import { accounts$ } from './accounts'
import { confirmAction, ui$, showToast, type EditFeed } from './ui'
import { getKanbanColumns, kanban$ } from './kanban'
import { activeKanbanColumnQuery, loadKanbanColumn } from '../lib/kanbanData'
import { loadThread, loadThreads, mail$ } from './mail'
import { loadFolders } from './mailFolders'

// RSS/feed management. RSS accounts hold feeds; each feed surfaces as a thread.
// These drive the add-feed / edit-feed dialogs and OPML import/export.
export const RSS_FEED_DRAG_TYPE = 'application/x-meron-rss-feed'

// Default name for a new RSS account, so adding one is a single click: "RSS",
// then "RSS1", "RSS2"… for the first name not already taken by a feed account.
export function nextRssAccountDisplayName(accounts: Account[]): string {
  const taken = new Set(
    accounts
      .filter((account) => isRssAccount(account, account.id))
      .map((account) => (account.display_name || account.email || '').trim().toLowerCase()),
  )
  for (let suffix = 0; ; suffix += 1) {
    const candidate = suffix === 0 ? 'RSS' : `RSS${suffix}`
    if (!taken.has(candidate.toLowerCase())) return candidate
  }
}

// Open the in-app "Add feed" dialog for an RSS account.
/** `folderId` is the list it is added from: the feed is filed in that folder
 *  (in none from the Inbox). */
export function openAddFeed(accountId: string, folderId = '') {
  if (!accountId || accountId === 'unified') return
  ui$.addFeedFolder.set(folderId.toLowerCase() === 'inbox' ? '' : folderId)
  ui$.addFeedAccount.set(accountId)
}

export type FeedSettings = {
  title_allowlist: string
  title_blocklist: string
  fetch_full_article: boolean
  /** How many of the newest articles to keep: 0 keeps all, null follows the
   *  account's `rss_retention_limit`. */
  retention_limit: number | null
}

// Add a feed to an existing RSS account, then refresh the account's threads
// (each feed shows as a thread) and its folder unread count. Throws on failure
// so the dialog can surface the error inline. Adding a feed sends no sync
// event, and the mail list doesn't load under a board, so the open board's
// columns for the account are reloaded here too.
export async function submitFeed(accountId: string, url: string, folder = '', settings?: FeedSettings) {
  await invoke('rss.addFeed', { account_id: accountId, feed_url: url.trim(), folder, settings })
  if (settings?.fetch_full_article) void invoke('mail.sync', { account_id: accountId }).catch(() => {})
  const columns = getKanbanColumns(kanban$.activeBoardId.peek()).filter((column) => column.accountId === accountId)
  await Promise.all([
    loadThreads(false),
    loadFolders(accountId, false),
    ...columns.map((column) => loadKanbanColumn(column, false, activeKanbanColumnQuery(column))),
  ])
}

// Open the feed edit modal for a single RSS feed (thread).
export function openFeedEdit(feed: EditFeed) {
  if (!feed.threadId) return
  ui$.editFeed.set(feed)
}

export function getFeedSettings(threadId: string) {
  return invoke<FeedSettings>('rss.feedSettings', { thread_id: threadId })
}

// The open thread, when it is one of the account's feeds or its "All" views:
// new settings can filter or prune the articles any of them shows.
function reloadOpenFeedThread(accountId: string) {
  const open = ui$.selectedThread.peek()
  return open && open.startsWith(`${accountId}#rss#`) ? loadThread(open) : Promise.resolve()
}

// Everything showing the account's articles, after a change that may have
// filtered or removed some.
async function reloadRssAccount(accountId: string) {
  const columns = getKanbanColumns(kanban$.activeBoardId.peek()).filter((column) => column.accountId === accountId)
  await Promise.all([
    loadThreads(true),
    reloadOpenFeedThread(accountId),
    loadFolders(accountId, false),
    ...columns.map((column) => loadKanbanColumn(column, false, activeKanbanColumnQuery(column))),
  ])
}

export async function saveFeedSettings(threadId: string, settings: FeedSettings) {
  await invoke('rss.feedSettings', { thread_id: threadId, settings })
  const accountId = rssAccountFromThreadId(threadId)
  await reloadRssAccount(accountId)
  void invoke('mail.sync', { account_id: accountId }).catch(() => {})
}

/**
 * Sets how many articles the account's feeds keep unless they set their own (0
 * keeps all). The core applies it at once, so lowering it asks first. Resolves
 * to whether it was set.
 */
export async function setRssRetention(accountId: string, limit: number): Promise<boolean> {
  const previous = accounts$.peek().find((account) => account.id === accountId)?.rss_retention_limit ?? 0
  if (limit === previous) return true
  const narrows = limit > 0 && (previous === 0 || limit < previous)
  if (
    narrows &&
    !(await confirmAction({
      title: t('settings.account.rssRetentionConfirmTitle'),
      message: t('settings.account.rssRetentionConfirmMessage'),
      confirmLabel: t('settings.account.rssRetentionConfirm'),
      tone: 'danger',
    }))
  ) {
    return false
  }
  try {
    const result = await invoke<{ removed?: number }>('account.setRSSRetention', { id: accountId, limit })
    accounts$.set(
      accounts$
        .peek()
        .map((account) => (account.id === accountId ? { ...account, rss_retention_limit: limit } : account)),
    )
    const removed = result?.removed ?? 0
    if (removed > 0) {
      showToast(t('settings.account.rssRetentionRemoved', { count: removed }))
      await reloadRssAccount(accountId)
    }
    // Entries removed under the old limit may come back: fetch them now.
    if (!narrows) void invoke('mail.sync', { account_id: accountId }).catch(() => {})
    return true
  } catch (error) {
    showToast(errorMessage(error, t('settings.account.rssRetentionFailed')), 'error')
    return false
  }
}

// Remove a single feed (RSS subscription) by its thread id, then refresh the
// account's threads and unread count. The parent RSS account stays in place.
// Confirmation happens in the feed edit modal, so no native prompt here.
export async function removeFeed(threadId: string) {
  if (!threadId) return
  try {
    await invoke('rss.removeFeed', { thread_id: threadId })
    if (ui$.selectedThread.get() === threadId) {
      ui$.selectedThread.set('')
    }
    ui$.editFeed.set(null)
    showToast(t('feeds.toast.feedRemoved'))
    // A feed removal is an explicit list mutation, so replace the current list.
    // Background loads merge missing first-page rows back in to preserve pages
    // loaded by scrolling, which would keep the removed feed visible.
    await Promise.all([loadThreads(true), loadFolders(ui$.selectedAccount.get(), false)])
  } catch (error) {
    showToast(error instanceof Error ? error.message : t('feeds.toast.failedToRemove'), 'error')
  }
}

// Name a feed in the list; an empty name hands it back to the feed's own
// title. The core keeps the name across syncs.
export async function renameFeed(threadId: string, title: string) {
  if (!threadId) return
  try {
    const res = await invoke<{ title?: string }>('rss.renameFeed', { thread_id: threadId, title })
    ui$.editFeed.set(null)
    if (res?.title) showFeedName(threadId, res.title)
    await loadThreads(false)
    showToast(t('feeds.toast.feedRenamed'))
  } catch (error) {
    showToast(error instanceof Error ? error.message : t('feeds.toast.failedToRename'), 'error')
  }
}

// Put the feed's new name on every cached row that lists it. The mail list
// reloads anyway, but Kanban columns and an inactive mail list would otherwise
// keep the old name until their next load. A starred article shares its feed's
// thread id but keeps its own subject; only the feed's own row (id = thread id)
// is titled by the feed's name.
function showFeedName(threadId: string, title: string) {
  const renameRow = (row: Message): Message =>
    row.id === threadId ? { ...row, from_name: title, subject: title } : { ...row, from_name: title }
  const rename = (rows: Message[]) =>
    rows.some((row) => row.thread_id === threadId)
      ? rows.map((row) => (row.thread_id === threadId ? renameRow(row) : row))
      : rows
  mail$.threads.set(rename(mail$.threads.peek()))
  for (const [key, rows] of Object.entries(kanban$.threads.peek())) {
    const next = rename(rows)
    if (next !== rows) kanban$.threads[key].set(next)
  }
}

// File a feed under a folder of its account; an empty one leaves it in none.
// The feed leaves the folder lists it was in and joins the new one's, in the
// mail view and on the open board. `quiet` leaves both outcomes to the caller:
// no toast, and a failure throws.
export async function setFeedFolder(threadId: string, folder: string, { quiet = false } = {}) {
  if (!threadId) return
  const accountId = rssAccountFromThreadId(threadId)
  try {
    await invoke('rss.setFeedFolder', { thread_id: threadId, folder: folder.trim() })
    // A quiet caller closes its own dialog once all its saving is done.
    if (!quiet) ui$.editFeed.set(null)
    const columns = getKanbanColumns(kanban$.activeBoardId.peek()).filter((column) => column.accountId === accountId)
    await Promise.all([
      // Replaced, not merged: a feed filed elsewhere leaves the folder's list.
      loadThreads(true),
      accountId ? loadFolders(accountId, false) : Promise.resolve(),
      ...columns.map((column) => loadKanbanColumn(column, false, activeKanbanColumnQuery(column))),
    ])
    leaveEmptiedFolder(accountId)
    if (!quiet) showToast(t('feeds.toast.folderChanged'))
  } catch (error) {
    if (quiet) throw error
    showToast(error instanceof Error ? error.message : t('feeds.toast.failedToChangeFolder'), 'error')
  }
}

// A folder lasts until it is deleted, but one gone from the account's list
// (deleted on another device) sends the mail view showing it back to the
// Inbox. Call after the folder list of `accountId` is read again.
function leaveEmptiedFolder(accountId: string) {
  const folders = mail$.foldersByAccount[accountId].peek() ?? []
  if (
    ui$.selectedAccount.peek() === accountId &&
    folders.length > 0 &&
    !folders.some((row) => row.id === ui$.selectedFolder.peek())
  ) {
    ui$.selectedFolder.set('inbox')
  }
}

function rssAccountFromThreadId(threadId: string) {
  const marker = '#rss#'
  const index = threadId.indexOf(marker)
  return index > 0 ? threadId.slice(0, index) : ''
}

// Move a feed subscription between RSS accounts while preserving its cached
// items and item read/starred state.
/** `quiet` leaves both outcomes to the caller: no toast, and a failure throws.
 *  `folder` files the feed there in the same write (empty: in none); without
 *  it, the feed arrives in another account in no folder. */
export async function moveFeed(
  threadId: string,
  targetAccountId: string,
  { quiet = false, folder }: { quiet?: boolean; folder?: string } = {},
) {
  if (!threadId || !targetAccountId) return
  const sourceAccountId = rssAccountFromThreadId(threadId)
  if (sourceAccountId && sourceAccountId === targetAccountId && folder === undefined) return
  try {
    await invoke('rss.moveFeed', {
      thread_id: threadId,
      target_account_id: targetAccountId,
      ...(folder === undefined ? {} : { folder }),
    })
    if (ui$.selectedThread.get() === threadId) {
      ui$.selectedThread.set('')
    }
    ui$.editFeed.set(null)
    await Promise.all([
      loadThreads(false),
      sourceAccountId ? loadFolders(sourceAccountId, false) : Promise.resolve(),
      loadFolders(targetAccountId, false),
    ])
    if (sourceAccountId) leaveEmptiedFolder(sourceAccountId)
    if (!quiet) showToast(t('feeds.toast.feedMoved'))
  } catch (error) {
    if (quiet) throw error
    showToast(error instanceof Error ? error.message : t('feeds.toast.failedToMove'), 'error')
  }
}

// Export one RSS account's feeds to an OPML file the user picks via a native save
// dialog. The bridge gathers the feeds and writes the file; we surface the result.
export async function exportOpml(account: string) {
  try {
    const res = await invoke<{ saved: boolean; path?: string }>('rss.exportOpml', { account })
    if (res?.saved) showToast(t('feeds.toast.feedsExported'))
  } catch (error) {
    showToast(error instanceof Error ? error.message : t('feeds.toast.exportFailed'), 'error')
  }
}

// Import feeds from an OPML file the user picks via a native open dialog into the
// given RSS account. On a successful import, refresh that account's feeds and kick
// a sync so the new feeds populate.
export async function importOpml(account: string) {
  try {
    const res = await invoke<{ imported: number; cancelled?: boolean }>('rss.importOpml', { account })
    if (res?.cancelled) return
    const count = res?.imported ?? 0
    if (count === 0) {
      showToast(t('feeds.toast.noNewFeedsToImport'))
      return
    }
    await boot()
    await Promise.all([loadThreads(false), loadFolders(ui$.selectedAccount.get(), false)])
    // Kick a background sync so the new feeds populate; the sidecar emits sync
    // events that refresh the UI as items arrive.
    void invoke('mail.sync', { account_id: account }).catch(() => {})
    showToast(t('feeds.toast.importedFeeds', { count }))
  } catch (error) {
    showToast(error instanceof Error ? error.message : t('feeds.toast.importFailed'), 'error')
  }
}
