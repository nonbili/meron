import { isMergedAccount, isViewAccount, viewAccountId } from '../lib/customViews'
import { settings$ } from './settings'
import { markChatsRead } from './chats'
import { isPeopleAccount, isSavedSearchAccount, viewFoldersOf, viewSourcesOf } from './customViews'
import { batch } from '@legendapp/state'
import type { Message } from '../types'
import { invoke } from '../lib/bridge'
import { t } from '../lib/i18n'
import { clearBulkSelection, ui$, showToast, showUndoToast, type BulkSelectionItem } from './ui'
import { accounts$, isLocalAccountId, unifiedAccounts } from './accounts'
import { getKanbanColumns, kanban$, kanbanColumnKey, type KanbanColumn } from './kanban'
import { folderMatches as sameFolderId, isUnifiedStarredColumn, loadKanbanColumn } from '../lib/kanbanData'
import { countPeopleUnread, people$, person$, personKey, personPaneShown, type OpenPerson } from './people'
import { isAllFeedsThreadId, isRssAccount } from '../lib/threadActions'
import {
  accountFolderForRole,
  isUnifiedStarred,
  unifiedFolderRole,
  type UnifiedFolderRole,
} from '../lib/unifiedFolders'
import {
  captureKeys,
  findLocalThread,
  getFilteredThreads,
  kanbanKeysWithThread,
  loadThread,
  loadThreads,
  mail$,
  restoreAccountFolders,
  restoreKanbanColumns,
  threadListViewKey,
  listFilterKey,
  uniqueThreadItems,
  updateKanbanThread,
} from './mail'
import {
  applyMutationFolderUnreads,
  captureFolderUnreadVersion,
  decrementFolderUnread,
  folderMatches,
  folderUnread,
  holdFolderUnread,
  inboxUnread,
  loadFolders,
  type MutationResult,
  publishCachedFolders,
  refreshAccountFoldersCache,
  updateCachedFolderUnread,
} from './mailFolders'
import { beginFolderReadChange, beginReadChange, beginThreadReadChange, withFolderRead } from './localReadChanges'

// Read and starred state changes for threads and messages, with optimistic updates.

// After a read/unread toggle, refresh the cached folder unread counts that feed
// the side navigation badges. Refreshing the selected view (`loadFolders`) keeps the
// folder list and the unified/account badge for that view fresh — but it
// only reloads `selectedAccount`'s folders. In a cross-account view (unified,
// Starred) or an open Kanban board, `selectedAccount` is 'unified' or some
// unrelated account, so
// the *thread's own* account never gets reloaded and its side navigation unread badge —
// plus the unified total it sums into — drifts out of sync. Refresh that
// account too. Both calls are cache-only (refresh:false), so no IMAP traffic.
function refreshFoldersAfterFlagChange(accountId: string | undefined) {
  const selectedAcc = ui$.selectedAccount.get()
  if (selectedAcc) void loadFolders(selectedAcc, false)
  if (accountId && accountId !== selectedAcc) {
    void refreshAccountFoldersCache(accountId, false)
  }
  if (accountId && isRssAccount(undefined, accountId)) refreshFeedCards(accountId)
}

// The RSS account a feed thread id (`<account>#rss#<sub>`) belongs to; '' for mail.
function rssAccountOfThread(threadId: string): string {
  const index = threadId.indexOf('#rss#')
  return index > 0 ? threadId.slice(0, index) : ''
}

// An RSS item counts on two cards: its feed's and its account's "All" card. A
// read or star change made in one of them is re-read from the store for both,
// as the list holds no items to count from. Reading the store is cheap: no server.
export function refreshFeedCards(accountId: string) {
  if (ui$.selectedAccount.peek() === accountId) void loadThreads(false)
  // The Starred column lists starred items under their own feed's id, which a
  // change made in the "All" card does not name.
  reloadBoardColumns((column) => column.accountId === accountId || isUnifiedStarredColumn(column))
}

// Re-read the open board's columns that `affected` picks from the store.
export function reloadBoardColumns(affected: (column: KanbanColumn) => boolean) {
  const query = kanban$.searchQuery.peek().trim()
  const scope = kanban$.searchScope.peek()
  for (const column of getKanbanColumns(kanban$.activeBoardId.peek())) {
    if (!affected(column)) continue
    const key = kanbanColumnKey(column)
    void loadKanbanColumn(column, false, query && (scope === 'all' || scope === key) ? query : '')
  }
}

export function markThreadRead(threadId: string) {
  return afterThreadInboxRead(threadId, () => writeThreadRead(threadId))
}

async function writeThreadRead(threadId: string) {
  if (!threadId) return
  const previousThreads = mail$.threads.get()
  const previousMessages = mail$.messages.get()
  const previousFolders = mail$.folders.get()
  const hasUnread =
    previousThreads.some((thread) => thread.thread_id === threadId && thread.unread) ||
    previousMessages.some((message) => message.thread_id === threadId && message.unread) ||
    Object.values(kanban$.threads.get()).some((threads) =>
      threads.some((thread) => thread.thread_id === threadId && thread.unread),
    )
  if (!hasUnread) return

  const localThread = previousThreads.find((thread) => thread.thread_id === threadId)
  const localMessages = previousMessages.filter((message) => message.thread_id === threadId)
  const localMessageUnread = localMessages.filter((message) => message.unread).length
  const unreadCount = Math.max(1, localThread?.unread_count ?? localMessageUnread)
  const accountId = localThread?.account_id || localMessages[0]?.account_id
  const folderId = localThread?.folder_id || localMessages[0]?.folder_id
  const kanbanKeys = kanbanKeysWithThread(threadId)
  const previousAccountFolders = captureKeys(mail$.foldersByAccount.get(), accountId ? [accountId] : [])
  const previousKanbanThreads = captureKeys(kanban$.threads.get(), kanbanKeys)
  const previousKanbanUnreadCounts = captureKeys(kanban$.unreadCounts.get(), kanbanKeys)

  mail$.readThreads[threadId].set(true)
  mail$.threads.set(
    previousThreads.map((thread) =>
      thread.thread_id === threadId ? { ...thread, unread: false, unread_count: 0 } : thread,
    ),
  )
  mail$.messages.set(
    previousMessages.map((message) => (message.thread_id === threadId ? { ...message, unread: false } : message)),
  )
  decrementFolderUnread(accountId, folderId, unreadCount)
  updateKanbanThread(threadId, (thread) => ({ ...thread, unread: false, unread_count: 0 }))

  // The core marks the whole thread, loaded or not.
  const settleChange = beginThreadReadChange(threadId, false)
  try {
    applyMutationFolderUnreads(await invoke<MutationResult>('mail.markRead', { thread_id: threadId }))
    settleChange(true)
  } catch (error) {
    settleChange(false)
    mail$.readThreads[threadId].delete()
    mail$.threads.set(previousThreads)
    mail$.messages.set(previousMessages)
    mail$.folders.set(previousFolders)
    restoreAccountFolders(previousAccountFolders)
    restoreKanbanColumns(previousKanbanThreads, previousKanbanUnreadCounts)
    throw error
  } finally {
    refreshFoldersAfterFlagChange(findLocalThread(threadId)?.account_id)
  }
}

// Flag a thread as unread. The gesture means "bring this back to me", so it
// marks the newest message only — matching the core, which does the same
// server-side. Marking every message unread would reopen the thread at its
// oldest message and shed the count again as the reader scrolls down.
export function markThreadUnread(threadId: string) {
  return afterThreadInboxRead(threadId, () => writeThreadUnread(threadId))
}

async function writeThreadUnread(threadId: string) {
  if (!threadId) return
  const threadMessages = mail$.messages.get().filter((message) => message.thread_id === threadId)
  const newestMessage = threadMessages.reduce<Message | null>(
    (newest, message) => (!newest || message.date >= newest.date ? message : newest),
    null,
  )
  const alreadyUnread =
    !mail$.threads.get().some((thread) => thread.thread_id === threadId && !thread.unread) &&
    (!newestMessage || newestMessage.unread) &&
    !Object.values(kanban$.threads.get()).some((threads) =>
      threads.some((thread) => thread.thread_id === threadId && !thread.unread),
    )
  if (alreadyUnread) return

  mail$.readThreads[threadId].delete()

  mail$.threads.set(
    mail$.threads
      .get()
      .map((thread) => (thread.thread_id === threadId ? { ...thread, unread: true, unread_count: 1 } : thread)),
  )
  if (newestMessage) {
    mail$.messages.set(
      mail$.messages.get().map((message) => (message.id === newestMessage.id ? { ...message, unread: true } : message)),
    )
  }
  updateKanbanThread(threadId, (thread) => ({
    ...thread,
    unread: true,
    unread_count: 1,
  }))

  // The core marks the newest message, loaded here or not.
  const settleChange = beginThreadReadChange(threadId, true, { newestOnly: true })
  try {
    applyMutationFolderUnreads(await invoke<MutationResult>('mail.markRead', { thread_id: threadId, seen: false }))
    settleChange(true)
  } catch (error) {
    settleChange(false)
    throw error
  }

  // The newest mail may be a reaction shown on another message: only the core
  // knows which one it made unread, and which mail reading it has to read.
  if (ui$.selectedThread.peek() === threadId && threadMessages.some((message) => message.reactions?.length)) {
    void loadThread(threadId)
  }
  refreshFoldersAfterFlagChange(findLocalThread(threadId)?.account_id)
}

export async function starThread(threadId: string, starred: boolean, options: { refresh?: boolean } = {}) {
  // Starring every item of every feed at once is not offered (the core refuses it).
  if (isAllFeedsThreadId(threadId)) return false
  try {
    await setThreadStar(threadId, starred, options)
    return true
  } catch (error) {
    showStarError(error, starred)
    return false
  }
}

function showStarError(error: unknown, starred: boolean) {
  showToast(error instanceof Error ? error.message : starred ? 'Star failed' : 'Unstar failed', 'error')
}

async function setThreadStar(threadId: string, starred: boolean, options: { refresh?: boolean } = {}) {
  if (!threadId) return

  const previousThreads = mail$.threads.get()
  const previousMessages = mail$.messages.get()
  const previousKanban = captureKeys(kanban$.threads.get(), kanbanKeysWithThread(threadId))
  const viewKey = () =>
    threadListViewKey(
      ui$.selectedAccount.peek(),
      ui$.selectedFolder.peek(),
      ui$.query.peek(),
      listFilterKey(ui$.filterMode.peek(), ui$.attachmentsOnly.peek()),
      ui$.searchScope.peek(),
    )
  const previousView = viewKey()
  // Restore only this action's stars, preserving concurrent changes to other
  // threads (including successful actions in the same bulk operation).
  const restore = (rows: Message[], before: Message[], missing = false) => {
    const saved = before.filter((row) => row.thread_id === threadId)
    const byId = new Map(saved.map((row) => [row.id, row]))
    const restored = rows.map((row) => (byId.has(row.id) ? { ...row, starred: byId.get(row.id)!.starred } : row))
    if (missing) {
      for (const row of saved) {
        if (!restored.some((item) => item.id === row.id))
          restored.splice(Math.min(before.indexOf(row), restored.length), 0, row)
      }
    }
    return restored
  }

  // Optimistic update
  mail$.threads.set(
    mail$.threads.get().flatMap((thread) => {
      if (thread.thread_id !== threadId) return [thread]
      if (!starred && isUnifiedStarred(ui$.selectedAccount.peek(), ui$.selectedFolder.peek())) return []
      return [{ ...thread, starred }]
    }),
  )
  mail$.messages.set(
    mail$.messages.get().map((message) => (message.thread_id === threadId ? { ...message, starred } : message)),
  )
  updateKanbanThread(threadId, (thread) => ({ ...thread, starred }))

  try {
    applyMutationFolderUnreads(await invoke<MutationResult>('mail.markStarred', { thread_id: threadId, starred }))
  } catch (error) {
    if (viewKey() === previousView) mail$.threads.set(restore(mail$.threads.get(), previousThreads, true))
    mail$.messages.set(restore(mail$.messages.get(), previousMessages))
    for (const [key, rows] of previousKanban) {
      if (rows && kanban$.threads[key].peek()) kanban$.threads[key].set(restore(kanban$.threads[key].get(), rows, true))
    }
    throw error
  }
  if (options.refresh !== false && isUnifiedStarred(ui$.selectedAccount.peek(), ui$.selectedFolder.peek())) {
    await loadThreads(false)
  }
  const accountId = rssAccountOfThread(threadId)
  if (accountId) refreshFeedCards(accountId)
}

// Flip a thread's star and show an undo toast — used by the keyboard shortcut,
// where an accidental press should be trivially recoverable.
export function toggleStarWithUndo(threadId: string) {
  if (!threadId) return
  const thread = findLocalThread(threadId)
  if (!thread) return
  const next = !thread.starred
  void starThread(threadId, next).then((success) => {
    if (success) showUndoToast(next ? 'Starred' : 'Unstarred', () => void starThread(threadId, !next))
  })
}

// Mark a thread unread and show an undo toast (revert = mark read again).
export function markUnreadWithUndo(threadId: string) {
  if (!threadId) return
  // Offer the undo only once the flag has landed, so a failed mark doesn't
  // leave an Undo toast that reverts nothing.
  void markThreadUnread(threadId).then(
    () => showUndoToast('Marked unread', () => void markThreadRead(threadId)),
    (error) => showToast(error instanceof Error ? error.message : 'Mark unread failed', 'error'),
  )
}

export async function bulkMarkSelectedRead(items: BulkSelectionItem[]) {
  const targets = uniqueThreadItems(items)
  await Promise.all(targets.map((item) => markThreadRead(item.threadId)))
  clearBulkSelection()
  showToast(t('mail.toast.markedReadCount', { count: targets.length }))
}

export async function bulkMarkSelectedUnread(items: BulkSelectionItem[]) {
  const targets = uniqueThreadItems(items)
  await Promise.all(targets.map((item) => markThreadUnread(item.threadId)))
  clearBulkSelection()
  showToast(t('mail.toast.markedUnreadCount', { count: targets.length }))
}

export async function bulkStarSelected(items: BulkSelectionItem[], starred: boolean) {
  const targets = uniqueThreadItems(items).filter((item) => !isAllFeedsThreadId(item.threadId))
  if (targets.length === 0) {
    clearBulkSelection()
    return
  }
  try {
    const results = await Promise.allSettled(
      targets.map((item) => setThreadStar(item.threadId, starred, { refresh: false })),
    )
    if (isUnifiedStarred(ui$.selectedAccount.peek(), ui$.selectedFolder.peek())) await loadThreads(false)
    const failure = results.find((result) => result.status === 'rejected')
    if (failure?.status === 'rejected') throw failure.reason
    showToast(starred ? t('mail.toast.starredSelected') : t('mail.toast.unstarredSelected'))
  } catch (error) {
    showStarError(error, starred)
  } finally {
    clearBulkSelection()
  }
}

// Mark the current folder/view as read. Mail accounts are marked folder-wide, so
// unread messages outside the loaded page are cleared too; RSS feeds are marked
// per visible thread because they do not have an IMAP-style folder flag, and so
// is unified Starred, which is a flag rather than a mailbox.
export function markAllRead() {
  const accountId = ui$.selectedAccount.peek()
  const folderId = ui$.selectedFolder.peek()
  if (isPeopleAccount(accountId)) return markPeopleRead(accountId)
  if (isViewAccount(accountId)) return markViewRead(accountId)
  const accounts = accountId === 'unified' ? unifiedAccounts().map(({ id }) => id) : [accountId]
  const threads = mail$.threads.peek()
  return afterPendingInboxReads(accounts, () => writeAllRead(accountId, folderId, threads))
}

/** Mark every folder of the custom view `viewAccount` addresses read, and its chats. */
export function markViewRead(viewAccount: string) {
  void markChatsRead(viewSourcesOf(viewAccount))
  const folders = viewFoldersOf(viewAccount)
  const savedSearch = isSavedSearchAccount(viewAccount)
  const accounts = [...new Set(folders.map((folder) => folder.accountId))]
  return afterPendingInboxReads(accounts, async () => {
    // It can wait for an earlier write. The core marks what the view holds by
    // then, which after an edit is not what was asked for.
    if (JSON.stringify(viewFoldersOf(viewAccount)) !== JSON.stringify(folders)) return
    // Nor is a saved search marked folder-wide once its query is gone.
    if (isSavedSearchAccount(viewAccount) !== savedSearch) return
    await writeAllRead(viewAccount, 'inbox', [])
    // The rail offers this over an open board, whose columns can show the same mail.
    reloadBoardColumns((column) => column.accountId === 'unified' || accounts.includes(column.accountId))
  })
}

/** Mark read the mail counted in a smart folder that lists people, and its
 *  chats; or that of one of them, or one message with its copies. The rest of
 *  the mail in its folders isn't shown there, and stays. */
export function markPeopleRead(viewAccount: string, only: { person?: OpenPerson; message?: Message } = {}) {
  const { person, message } = only
  if (!person) void markChatsRead(viewSourcesOf(viewAccount))
  // All of it: what is counted depends on the grouping as well as the folders.
  const view = () => {
    const stored = settings$.customViews.peek().find((candidate) => viewAccountId(candidate.id) === viewAccount)
    return JSON.stringify([viewFoldersOf(viewAccount), isPeopleAccount(viewAccount), stored?.groupBy, stored?.include])
  }
  const asked = view()
  // The mail counted can have copies in any folder, but not in another account.
  const accounts = [...new Set(viewFoldersOf(viewAccount).map((folder) => folder.accountId))]
  return afterPendingInboxReads(accounts, async () => {
    // As in markViewRead: it can wait, and be edited meanwhile.
    if (view() !== asked) return
    const row = person && personKey(person)
    const mails = message ? unreadMailsOf(message) : []
    // What the user wrote isn't counted, though it can be marked unread.
    const counted = message?.outgoing && !message.unread_mails?.length ? 0 : mails.length
    const open = person$.account.peek() === viewAccount ? person$.open.peek() : null
    // Older messages aren't read again below, so they are put right here.
    const cleared = new Map(
      open && (!row || personKey(open) === row)
        ? person$.messages
            .peek()
            .filter((item) => item.unread && (!message || item.id === message.id))
            .map((item) => [item.id, item.unread_mails])
        : [],
    )
    const showUnread = (unread: boolean) =>
      person$.messages.set(
        person$.messages
          .peek()
          .map((item) =>
            cleared.has(item.id) ? { ...item, unread, unread_mails: unread ? cleared.get(item.id) : undefined } : item,
          ),
      )
    batch(() => {
      showUnread(false)
      if (!people$.key.peek().startsWith(`${viewAccount}\n`)) return
      let read = 0
      people$.list.set(
        people$.list.peek().map((item) => {
          if (row && personKey(item) !== row) return item
          const unread = message ? Math.max(0, item.unread - counted) : 0
          read += item.unread - unread
          return { ...item, unread }
        }),
      )
      people$.unread[viewAccount].set(row ? Math.max(0, (people$.unread[viewAccount].peek() ?? 0) - read) : 0)
    })
    try {
      const result = await invoke<MutationResult & { failures?: Array<{ message: string }> }>('mail.markPeopleRead', {
        account_id: viewAccount,
        ...(person ? { addr: person.addr, only_account: person.account_id } : {}),
        // The reactions shown on it are read with it.
        ...(message ? { message_ids: mails.map((mail) => mail.id) } : {}),
      })
      // Those of the accounts that didn't fail.
      applyMutationFolderUnreads(result)
      if (result?.failures?.length) throw new Error(result.failures.map((failure) => failure.message).join('; '))
    } catch (error) {
      console.error('markPeopleRead failed:', error)
      showUnread(true)
      showToast((error instanceof Error && error.message) || t('notification.markReadFailed'), 'error')
    }
    // What the server has by now, if it failed too.
    await Promise.all(accounts.map((accountId) => refreshAccountFoldersCache(accountId, false)))
    reloadBoardColumns((column) => column.accountId === 'unified' || accounts.includes(column.accountId))
    const shown = ui$.selectedAccount.peek()
    if (isMergedAccount(shown) || accounts.includes(shown)) await loadThreads(false)
    // Only the core knows which of its messages were counted.
    const thread = ui$.selectedThread.peek()
    if (accounts.some((accountId) => thread.startsWith(`${accountId}#`))) await loadThread(thread)
    if (shown !== viewAccount) await countPeopleUnread(viewAccount)
  })
}

async function writeAllRead(selectedAcc: string, selectedFolder: string, initialThreads: Message[]) {
  const activeView = ui$.selectedAccount.peek() === selectedAcc && ui$.selectedFolder.peek() === selectedFolder
  // A view is marked from the rail over any list, and that can hold its rows on
  // pages a reload would not fetch again.
  // A saved search marks only its matches read, never its whole folders, so it
  // goes thread by thread like Starred, and only with its own rows on screen.
  const savedSearch = isSavedSearchAccount(selectedAcc)
  // Its own rows: until its search has answered, the list still holds the last one's.
  const ownRows =
    !savedSearch ||
    mail$.threadsLoadedKey.peek() ===
      threadListViewKey(
        selectedAcc,
        selectedFolder,
        ui$.query.peek(),
        listFilterKey(ui$.filterMode.peek(), ui$.attachmentsOnly.peek()),
        ui$.searchScope.peek(),
      )
  const showsRows = (activeView && ownRows) || (isViewAccount(selectedAcc) && !savedSearch)
  const threads = showsRows ? mail$.threads.get() : savedSearch ? [] : initialThreads
  const viewFolders = viewFoldersOf(selectedAcc)
  // A saved search marks what it shows: its filter chips hide part of its hits.
  const shown = savedSearch ? new Set(getFilteredThreads().map((thread) => thread.thread_id)) : null
  // A search in a view lists mail from outside its folders, which stays unread.
  const covered = (message: Message) =>
    message.unread &&
    (!shown || shown.has(message.thread_id)) &&
    (!isViewAccount(selectedAcc) ||
      viewFolders.some(
        ({ accountId, folderId }) => accountId === message.account_id && sameFolderId(folderId, message.folder_id),
      ))
  const unread = threads.filter(covered)

  const accounts = accounts$.get()
  const starred = isUnifiedStarred(selectedAcc, selectedFolder)
  const folder = selectedAcc === 'unified' ? unifiedFolderRole(selectedFolder) : selectedFolder
  const activeAccount = accounts.find((account) => account.id === selectedAcc)
  const mailAccountIds =
    starred || savedSearch
      ? []
      : viewFolders.length > 0
        ? [...new Set(viewFolders.map((target) => target.accountId))]
        : selectedAcc === 'unified'
          ? unifiedAccounts()
              .filter((account) => !isRssAccount(account, account.id))
              .map((account) => account.id)
          : selectedAcc && !isRssAccount(activeAccount, selectedAcc)
            ? [selectedAcc]
            : []

  if (mailAccountIds.length === 0 && unread.length === 0) return

  // Every mailbox the write clears: a view can name several of one account.
  const targets = savedSearch
    ? []
    : viewFolders.length
      ? viewFolders
      : mailAccountIds.flatMap((accountId) => {
          const folderId =
            selectedAcc === 'unified'
              ? accountFolderForRole(mail$.foldersByAccount[accountId].get(), folder as UnifiedFolderRole)
              : folder
          return folderId ? [{ accountId, folderId }] : []
        })

  // A view holds no feeds; feed rows on hand are another list's, not loaded over yet.
  const itemUnread =
    starred || savedSearch
      ? unread
      : isViewAccount(selectedAcc)
        ? []
        : unread.filter((thread) =>
            isRssAccount(
              accounts.find((account) => account.id === thread.account_id),
              thread.account_id,
            ),
          )
  const affectedAccountIds = Array.from(
    new Set([...mailAccountIds, ...unread.map((thread) => thread.account_id)].filter(Boolean)),
  )
  const viewKey = () =>
    threadListViewKey(
      ui$.selectedAccount.peek(),
      ui$.selectedFolder.peek(),
      ui$.query.peek(),
      listFilterKey(ui$.filterMode.peek(), ui$.attachmentsOnly.peek()),
      ui$.searchScope.peek(),
    )
  const previousView = viewKey()
  const previousMessages = showsRows ? mail$.messages.get() : []
  // What a failure puts back: only the rows and folder counts cleared here, by
  // id, so a view or conversation opened while the write was pending keeps its
  // own state.
  const clearedThreads = new Map(showsRows ? unread.map((thread) => [thread.id, thread]) : [])
  // Reactions shown on a message are read with the folder they are in; a list
  // with no folder of its own is marked thread by thread, so all of them.
  const inTargets = (mail: Message) =>
    targets.length === 0 ||
    targets.some(({ accountId, folderId }) => accountId === mail.account_id && sameFolderId(folderId, mail.folder_id))
  const readMessage = (message: Message) => {
    if (message.unread_mails?.length)
      return !shown || shown.has(message.thread_id) ? withFolderRead(message, inTargets) : message
    return covered(message) ? { ...message, unread: false } : message
  }
  const readMessages = previousMessages.map(readMessage)
  const clearedMessages = new Map(
    previousMessages
      .filter((message, index) => readMessages[index] !== message)
      .map((message) => [message.id, message]),
  )
  const clearedFolders = new Map<string, { accountId: string; folderId: string; previous: number }>()
  const noteFolder = (accountId: string, folderId: string | undefined) => {
    if (!folderId) return
    const resolved = mail$.foldersByAccount[accountId]
      .get()
      ?.find((candidate) => folderMatches(candidate, accountId, folderId))
    if (!resolved) return
    const key = `${accountId}\n${resolved.id}`
    if (!clearedFolders.has(key))
      clearedFolders.set(key, { accountId, folderId: resolved.id, previous: resolved.unread })
  }

  // Optimistic clear for currently loaded rows, and for the side navigation
  // badges they sum into — those read the folder cache, so leaving them to the
  // refresh below left the nav counts stale until the server answered. A mail
  // account's folder goes to zero (its write is folder-wide); a folder marked
  // item by item loses only the items marked here.
  let settleChange: ((took: boolean) => void) | undefined
  if (showsRows) {
    mail$.threads.set(
      threads.map((thread) => (covered(thread) ? { ...thread, unread: false, unread_count: 0 } : thread)),
    )
    mail$.messages.set(readMessages)
    settleChange = beginReadChange(
      readMessages.filter((message) => clearedMessages.has(message.id) && !message.unread).map((message) => message.id),
      false,
    )
  }
  for (const { accountId, folderId } of targets) {
    const accountFolders = mail$.foldersByAccount[accountId].get()
    const resolved = accountFolders?.find((candidate) => folderMatches(candidate, accountId, folderId))
    noteFolder(accountId, resolved?.id)
    if (resolved) updateCachedFolderUnread(accountId, resolved.id, 0)
  }
  for (const thread of itemUnread) {
    noteFolder(thread.account_id, thread.folder_id)
    decrementFolderUnread(thread.account_id, thread.folder_id, 1)
  }
  // Each write covers messages not loaded here, in threads a load may be fetching.
  const settleFolders = targets.map(({ accountId, folderId }) =>
    beginFolderReadChange(
      accountId,
      folderId,
      false,
      (message) =>
        message.folder_id === folderId ||
        (folderId.toLowerCase() === 'inbox' && message.folder_id.toLowerCase() === 'inbox'),
    ),
  )
  const settleThreads = itemUnread.map((thread) => beginThreadReadChange(thread.thread_id, false))

  const results = await Promise.allSettled([
    ...(isMergedAccount(selectedAcc) && mailAccountIds.length > 0 ? [selectedAcc] : mailAccountIds).map(
      async (accountId) => {
        const result = await invoke<MutationResult & { ok?: boolean; failures?: Array<{ message: string }> }>(
          'mail.markAllRead',
          { account_id: accountId, folder_id: folder },
        )
        // A unified write that failed for some accounts still reports the ones
        // it did mark, so take those counts before treating it as a failure.
        applyMutationFolderUnreads(result)
        if (result?.ok === false || result?.failures?.length) {
          throw new Error(
            result.failures?.map((failure) => failure.message).join('; ') || t('notification.markReadFailed'),
          )
        }
      },
    ),
    ...itemUnread.map((thread) => invoke('mail.markRead', { thread_id: thread.thread_id })),
  ])
  const failure = results.find((result) => result.status === 'rejected')
  settleChange?.(!failure)
  for (const settle of [...settleFolders, ...settleThreads]) settle(!failure)
  if (failure?.status === 'rejected') {
    console.error('markAllRead failed:', failure.reason)
    mail$.threads.set(
      mail$.threads.get().map((thread) => {
        const before = clearedThreads.get(thread.id)
        return before ? { ...thread, unread: before.unread, unread_count: before.unread_count } : thread
      }),
    )
    mail$.messages.set(
      mail$.messages.get().map((message) => {
        const before = clearedMessages.get(message.id)
        return before ? { ...message, unread: true, unread_mails: before.unread_mails } : message
      }),
    )
    for (const target of clearedFolders.values()) {
      updateCachedFolderUnread(target.accountId, target.folderId, target.previous, 'local')
    }
    showToast(failure.reason instanceof Error ? failure.reason.message : t('notification.markReadFailed'), 'error')
    // Some writes may have landed; reload so the rows show what the server has.
    // The folder refresh below reconciles the badges either way.
    if (activeView && viewKey() === previousView) void loadThreads(false)
  }

  // The visible list can span multiple accounts (unified inbox, Starred, a
  // Kanban board), so refresh each affected account's folder cache — not just
  // the selected view — to keep every side navigation badge in sync. These are
  // cache-only: the active folder list is republished from the cache only if
  // the user is still on this account, so a view opened meanwhile keeps its own.
  await Promise.all(affectedAccountIds.map((accountId) => refreshAccountFoldersCache(accountId, false)))
  if (selectedAcc) publishCachedFolders(selectedAcc)
  // A queued write can start after navigation. Refresh any mailbox now showing
  // its results, since its rows were not part of the optimistic update.
  const currentAccount = ui$.selectedAccount.peek()
  if (!activeView && (isMergedAccount(currentAccount) || affectedAccountIds.includes(currentAccount))) {
    await loadThreads(false)
  }
}

type InboxRead = {
  write: Promise<void>
  flagWrites?: Promise<void>
}
const pendingInboxReads = new Map<string, InboxRead>()

function matchesInbox(folderId: string, inboxId: string) {
  return folderId === inboxId || folderId.toLowerCase() === 'inbox'
}

function afterThreadInboxRead(threadId: string, action: () => Promise<void>) {
  const accountId = pendingInboxReads.size ? findLocalThread(threadId)?.account_id : undefined
  return afterInboxRead(accountId, action)
}

function afterInboxRead(accountId: string | undefined, action: () => Promise<void>): Promise<void> {
  const pending = accountId ? pendingInboxReads.get(accountId) : undefined
  return pending ? enqueueInboxAction([pending], action) : action()
}

export function afterPendingInboxReads(accountIds: string[], action: () => Promise<void>): Promise<void> {
  if (!accountIds.some((id) => pendingInboxReads.has(id))) return action()
  // A deferred unified or board action also reserves its other accounts.
  // A later flag change on one of them must wait even if that account was idle.
  const pending = Array.from(new Set(accountIds), (id) => {
    const existing = pendingInboxReads.get(id)
    if (existing) return existing
    const read: InboxRead = { write: Promise.resolve() }
    pendingInboxReads.set(id, read)
    void finishInboxRead(id, read)
    return read
  })
  return enqueueInboxAction(pending, action)
}

function enqueueInboxAction(pending: InboxRead[], action: () => Promise<void>): Promise<void> {
  // Start the whole action after the Inbox write settles, so it snapshots
  // the reconciled flags and the core receives the writes in click order.
  const next = Promise.allSettled(pending.map((read) => read.flagWrites ?? read.write)).then(action)
  const settled = next.then(
    () => {},
    () => {},
  )
  for (const read of pending) read.flagWrites = settled
  return next
}

export async function markUnifiedInboxRead() {
  const writes: Promise<void>[] = []
  batch(() => {
    for (const { id } of unifiedAccounts()) {
      if (!isLocalAccountId(id)) writes.push(markAccountInboxRead(id))
    }
  })
  await Promise.all(writes)
}

// Mark one account's Inbox (or its synthetic RSS Inbox) read from account-level
// chrome such as the side navigation menu. This deliberately does not depend on
// the currently selected account/folder.
export async function markAccountInboxRead(accountId: string) {
  if (!accountId || accountId === 'unified') return
  const pending = pendingInboxReads.get(accountId)
  if (pending && !pending.flagWrites) return pending.write

  const folderId = accountFolderForRole(mail$.foldersByAccount[accountId].get(), 'inbox') ?? 'inbox'
  const read: InboxRead = { write: Promise.resolve() }
  const write = () => writeAccountInboxRead(accountId, folderId)
  batch(() => {
    // An intervening flag action makes this a new request, even if the earlier
    // Inbox write is still running.
    read.write = pending?.flagWrites ? pending.flagWrites.then(write) : write()
    pendingInboxReads.set(accountId, read)
  })
  void finishInboxRead(accountId, read)
  return read.write
}

async function finishInboxRead(accountId: string, read: InboxRead) {
  await read.write.catch(() => {})
  let writes = read.flagWrites
  while (writes) {
    await writes
    if (writes === read.flagWrites) break
    writes = read.flagWrites
  }
  if (pendingInboxReads.get(accountId) === read) pendingInboxReads.delete(accountId)
}

// A feed account's read covers every feed, filed in a folder or not, as its
// badge counts them all; a mail account's covers its Inbox.
function readsWholeAccount(accountId: string) {
  return isRssAccount(
    accounts$.peek().find((account) => account.id === accountId),
    accountId,
  )
}

// Zero the unread count of every folder but the Inbox, which the caller settles.
// Returns the counts it replaced, for a failed write to put back.
function clearOtherFolderUnreads(accountId: string, source: 'local' | 'mutation') {
  const previous = new Map<string, number>()
  for (const folder of mail$.foldersByAccount[accountId].peek() ?? []) {
    if (folderMatches(folder, accountId, 'inbox')) continue
    previous.set(folder.id, folder.unread)
    updateCachedFolderUnread(accountId, folder.id, 0, source)
  }
  return previous
}

async function writeAccountInboxRead(accountId: string, folderId: string) {
  const previousUnread = mail$.foldersByAccount[accountId]
    .get()
    ?.find((folder) => folderMatches(folder, accountId, 'inbox'))?.unread
  const wholeAccount = readsWholeAccount(accountId)
  const inScope = (row: Message) => wholeAccount || matchesInbox(row.folder_id, folderId)
  // Only restore rows this write changed and that are still loaded.
  const cleared = new WeakMap<Message, Message>()
  const markRead = (row: Message) => {
    if (!row.unread || row.account_id !== accountId) return row
    const byMail = !!row.unread_mails?.length
    if (!byMail && !inScope(row)) return row
    const read = byMail ? withFolderRead(row, inScope) : { ...row, unread: false, unread_count: 0 }
    if (read === row) return row
    cleared.set(read, row)
    return read
  }
  const settleCount = previousUnread === undefined ? undefined : holdFolderUnread(accountId, folderId)
  // Covers the inbox's threads a load may be fetching, not only those loaded.
  const settleChange = beginFolderReadChange(accountId, folderId, false, inScope)
  let previousOtherUnreads = new Map<string, number>()
  batch(() => {
    if (settleCount) updateCachedFolderUnread(accountId, folderId, 0, 'local')
    if (wholeAccount) previousOtherUnreads = clearOtherFolderUnreads(accountId, 'local')
    updateInboxReadRows(accountId, folderId, markRead)
  })

  let result: MutationResult & { ok?: boolean }
  try {
    result = await invoke<typeof result>('mail.markAllRead', {
      account_id: accountId,
      folder_id: folderId,
    })
    if (result?.ok === false) throw new Error(t('notification.markReadFailed'))
    settleChange(true)
  } catch (error) {
    settleChange(false)
    showToast(error instanceof Error ? error.message : t('notification.markReadFailed'), 'error')
    // A refresh held during the write may have seen new mail. Read the cache
    // again before restoring the count, so that update is not lost.
    const version = captureFolderUnreadVersion()
    const refreshed = await refreshAccountFoldersCache(accountId, false)
    const refreshedInbox = refreshed.find((folder) => folderMatches(folder, accountId, 'inbox'))
    batch(() => {
      if (settleCount) settleCount(refreshedInbox?.unread ?? previousUnread ?? 0, !!refreshedInbox, version)
      else {
        publishCachedFolders(accountId)
        publishCachedFolders('unified')
      }
      // Without a fresh list, put back the feed folders' counts cleared above,
      // unless a refresh during the write has set a newer one.
      if (!refreshedInbox) {
        const current = mail$.foldersByAccount[accountId].peek() ?? []
        for (const [id, count] of previousOtherUnreads) {
          if (folderUnread(current, id) === 0) updateCachedFolderUnread(accountId, id, count, 'local')
        }
      }
      const folders = mail$.foldersByAccount[accountId].get()
      // A feed account's Inbox ("All feeds") counts every feed already.
      const unread = inboxUnread(folders)
      const restore = (row: Message) => {
        const previous = cleared.get(row)
        return previous
          ? { ...row, unread: true, unread_count: previous.unread_count, unread_mails: previous.unread_mails }
          : row
      }
      updateInboxReadRows(accountId, folderId, refreshedInbox && unread === 0 ? markRead : restore)
    })
    return
  }

  batch(() => {
    if (result?.folder_unreads?.[accountId]) applyMutationFolderUnreads(result)
    else updateCachedFolderUnread(accountId, folderId, 0, 'mutation')
    if (wholeAccount) clearOtherFolderUnreads(accountId, 'mutation')
    const unread = inboxUnread(mail$.foldersByAccount[accountId].get())
    settleCount?.(unread, true)
    // A page loaded while the write was pending can still have the old flags.
    updateInboxReadRows(accountId, folderId, unread === 0 ? markRead : undefined)
  })
  void refreshAccountFoldersCache(accountId, false)
}

function updateInboxReadRows(accountId: string, folderId: string, update?: (row: Message) => Message) {
  if (update) {
    mail$.threads.set(mail$.threads.get().map(update))
    mail$.messages.set(mail$.messages.get().map(update))
  }
  const foldersByAccount = mail$.foldersByAccount.get()
  const accountUnread = inboxUnread(foldersByAccount[accountId])
  const participants = unifiedAccounts()
  const includedInUnified = participants.some(({ id }) => id === accountId)
  const unifiedUnread = participants.reduce((total, { id }) => total + inboxUnread(foldersByAccount[id]), 0)
  const columnKeys = new Set([...Object.keys(kanban$.threads.get()), ...Object.keys(kanban$.unreadCounts.get())])
  for (const key of columnKeys) {
    const threads = kanban$.threads[key].get()
    let delta = 0
    let changed = false
    const nextThreads =
      update &&
      threads?.map((row) => {
        const next = update(row)
        if (next !== row) {
          changed = true
          delta += next.unread ? (next.unread_count ?? 1) : -(row.unread_count ?? 1)
        }
        return next
      })
    if (changed && nextThreads) kanban$.threads[key].set(nextThreads)

    const [columnAccountId, columnFolderId = ''] = key.split('\n')
    if (
      includedInUnified &&
      columnAccountId === 'unified' &&
      columnFolderId &&
      unifiedFolderRole(columnFolderId) === 'inbox'
    ) {
      kanban$.unreadCounts[key].set(unifiedUnread)
    } else if (columnAccountId === accountId && matchesInbox(columnFolderId, folderId)) {
      kanban$.unreadCounts[key].set(accountUnread)
    } else if (columnAccountId === accountId && columnFolderId && readsWholeAccount(accountId)) {
      kanban$.unreadCounts[key].set(folderUnread(foldersByAccount[accountId], columnFolderId))
    } else if (delta) {
      const unread = kanban$.unreadCounts[key].get()
      if (unread !== undefined) kanban$.unreadCounts[key].set(Math.max(0, unread + delta))
    }
  }
}

/** The mails that reading an unread message reads: itself, or with unread
 *  reactions shown on it, those too (see meron-core/src/reaction.rs). */
function unreadMailsOf(message: Message): { id: string; folder_id: string }[] {
  return message.unread_mails?.length ? message.unread_mails : [message]
}

export function markMessagesRead(threadId: string, messageIds: string[]) {
  return afterThreadInboxRead(threadId, () => writeMessagesRead(threadId, messageIds))
}

async function writeMessagesRead(threadId: string, messageIds: string[]) {
  const uniqueIds = Array.from(new Set(messageIds.filter(Boolean)))
  if (!threadId || uniqueIds.length === 0) return

  const previousThreads = mail$.threads.get()
  const previousMessages = mail$.messages.get()
  const previousFolders = mail$.folders.get()
  const previousReadThread = mail$.readThreads[threadId].get()
  const unreadIds = new Set(
    previousMessages
      .filter((message) => message.thread_id === threadId && message.unread && uniqueIds.includes(message.id))
      .map((message) => message.id),
  )
  if (unreadIds.size === 0) return

  const localThread = findLocalThread(threadId)
  const localMessage = previousMessages.find((message) => unreadIds.has(message.id))
  const unreadAccountId = localThread?.account_id || localMessage?.account_id
  const kanbanKeys = kanbanKeysWithThread(threadId)
  const previousAccountFolders = captureKeys(mail$.foldersByAccount.get(), unreadAccountId ? [unreadAccountId] : [])
  const previousKanbanThreads = captureKeys(kanban$.threads.get(), kanbanKeys)
  const previousKanbanUnreadCounts = captureKeys(kanban$.unreadCounts.get(), kanbanKeys)

  // Re-runs the optimistic update from the pre-change snapshots for an arbitrary
  // subset of ids, so a partial failure can keep the folders that succeeded.
  const applyOptimisticRead = (readIds: Set<string>) => {
    // A thread can span folders (an INBOX message and its reply in Sent), and
    // both a card's unread_count and a folder badge count only their own
    // mailbox, so every decrement below is tallied per folder.
    const fallbackFolder = localThread?.folder_id || localMessage?.folder_id
    const readByFolder = new Map<string, number>()
    for (const message of previousMessages) {
      if (!readIds.has(message.id)) continue
      for (const mail of unreadMailsOf(message)) {
        const folderId = mail.folder_id || fallbackFolder
        if (!folderId) continue
        readByFolder.set(folderId, (readByFolder.get(folderId) ?? 0) + 1)
      }
    }
    // A card with no folder of its own falls back to the whole batch.
    const readInFolder = (folderId: string | undefined) => (folderId ? (readByFolder.get(folderId) ?? 0) : readIds.size)
    const cardAfterRead = (thread: Message) => {
      const read = readInFolder(thread.folder_id)
      if (read <= 0) return thread
      const unreadCount = Math.max(0, (thread.unread_count ?? (thread.unread ? 1 : 0)) - read)
      return { ...thread, unread: unreadCount > 0, unread_count: unreadCount }
    }

    mail$.messages.set(
      previousMessages.map((message) => (readIds.has(message.id) ? { ...message, unread: false } : message)),
    )
    mail$.threads.set(previousThreads.map((thread) => (thread.thread_id === threadId ? cardAfterRead(thread) : thread)))
    updateKanbanThread(threadId, cardAfterRead)
    const stillUnread =
      mail$.threads.get().some((thread) => thread.thread_id === threadId && thread.unread) ||
      mail$.messages.get().some((message) => message.thread_id === threadId && message.unread) ||
      Object.values(kanban$.threads.get()).some((threads) =>
        threads.some((thread) => thread.thread_id === threadId && thread.unread),
      )
    if (!stillUnread) mail$.readThreads[threadId].set(true)
    // The account stays the thread's: `previousAccountFolders` snapshots only
    // that one, so a rollback can still undo every decrement made here.
    for (const [folderId, count] of readByFolder) decrementFolderUnread(unreadAccountId, folderId, count)
  }
  // Restores every snapshot taken above, undoing an applyOptimisticRead call.
  const restoreSnapshots = () => {
    mail$.threads.set(previousThreads)
    mail$.messages.set(previousMessages)
    mail$.folders.set(previousFolders)
    restoreAccountFolders(previousAccountFolders)
    restoreKanbanColumns(previousKanbanThreads, previousKanbanUnreadCounts)
    if (previousReadThread === undefined) {
      mail$.readThreads[threadId].delete()
    } else {
      mail$.readThreads[threadId].set(previousReadThread)
    }
  }

  applyOptimisticRead(unreadIds)
  const settleChange = beginReadChange(unreadIds, false)

  const accountId = findLocalThread(threadId)?.account_id
  let failedIds = new Set<string>()
  try {
    // A thread can span folders, and IMAP UIDs are mailbox-local, so each folder
    // gets its own call.
    const messagesByFolder = new Map<string, string[]>()
    const unreadMessages = previousMessages.filter((item) => unreadIds.has(item.id))
    for (const mail of unreadMessages.flatMap(unreadMailsOf)) {
      const ids = messagesByFolder.get(mail.folder_id) ?? []
      ids.push(mail.id)
      messagesByFolder.set(mail.folder_id, ids)
    }
    const folders = Array.from(messagesByFolder)
    const results = await Promise.allSettled(
      folders.map(([folder, message_ids]) => invoke('mail.markRead', { thread_id: threadId, folder, message_ids })),
    )
    const failed = results.flatMap((result, index) => (result.status === 'rejected' ? [index] : []))
    if (failed.length > 0) {
      const failedMails = new Set(failed.flatMap((index) => folders[index][1]))
      failedIds = new Set(
        unreadMessages
          .filter((message) => unreadMailsOf(message).some((mail) => failedMails.has(mail.id)))
          .map((message) => message.id),
      )
      restoreSnapshots()
      // Only the folders that failed go back to unread.
      const readIds = new Set(Array.from(unreadIds).filter((id) => !failedIds.has(id)))
      if (readIds.size > 0) applyOptimisticRead(readIds)
      throw (results[failed[0]] as PromiseRejectedResult).reason
    }
  } finally {
    // The folders that failed went back to unread; the rest took.
    settleChange((id) => !failedIds.has(id))
    refreshFoldersAfterFlagChange(accountId)
  }
}

export async function markMessageReadState(message: Message, seen: boolean) {
  if (!message?.id || !message.thread_id) return
  return afterInboxRead(message.account_id, () =>
    writeMessageReadState(
      // In a person's conversation, those are left from a thread open before.
      (!personPaneShown() && mail$.messages.peek().find((item) => item.id === message.id)) || message,
      seen,
    ),
  )
}

async function writeMessageReadState(message: Message, seen: boolean) {
  if (message.unread === !seen) return

  const previousThreads = mail$.threads.get()
  const previousMessages = mail$.messages.get()
  const kanbanKeys = kanbanKeysWithThread(message.thread_id)
  const previousKanbanThreads = captureKeys(kanban$.threads.get(), kanbanKeys)
  const previousKanbanUnreadCounts = captureKeys(kanban$.unreadCounts.get(), kanbanKeys)
  const mails = seen ? unreadMailsOf(message) : [message]
  // A message without reactions counts on its card whatever folder it is in.
  const deltaFor = (thread: Message) => {
    if (!seen) return 1
    if (!message.unread_mails?.length) return -1
    return -mails.filter((mail) => sameFolderId(mail.folder_id, thread.folder_id)).length
  }

  // Marked unread by hand, it is unread itself, and its reactions stay read.
  const marked = seen ? { unread: false } : { unread: true, unread_mails: undefined }
  mail$.messages.set(previousMessages.map((item) => (item.id === message.id ? { ...item, ...marked } : item)))
  mail$.threads.set(
    previousThreads.map((thread) => {
      if (thread.thread_id !== message.thread_id) return thread
      const unreadCount = Math.max(0, (thread.unread_count ?? (thread.unread ? 1 : 0)) + deltaFor(thread))
      return { ...thread, unread: unreadCount > 0, unread_count: unreadCount }
    }),
  )
  updateKanbanThread(message.thread_id, (thread) => {
    const unreadCount = Math.max(0, (thread.unread_count ?? (thread.unread ? 1 : 0)) + deltaFor(thread))
    return { ...thread, unread: unreadCount > 0, unread_count: unreadCount }
  })

  const settleChange = beginReadChange([message.id], !seen)
  try {
    for (const folder of new Set(mails.map((mail) => mail.folder_id))) {
      applyMutationFolderUnreads(
        await invoke<MutationResult>('mail.markRead', {
          thread_id: message.thread_id,
          folder,
          message_ids: mails.filter((mail) => mail.folder_id === folder).map((mail) => mail.id),
          seen,
        }),
      )
    }
    settleChange(true)
  } catch (error) {
    settleChange(false)
    mail$.threads.set(previousThreads)
    mail$.messages.set(previousMessages)
    restoreKanbanColumns(previousKanbanThreads, previousKanbanUnreadCounts)
    throw error
  } finally {
    refreshFoldersAfterFlagChange(message.account_id)
  }
}

export async function starMessage(message: Message, starred: boolean) {
  if (!message?.id || !message.thread_id) return

  const nextMessages = mail$.messages.get().map((item) => (item.id === message.id ? { ...item, starred } : item))
  // A message starred from outside its conversation (a reader tab that outlived
  // it, a starred-list row) has no loaded siblings to count: starring it stars
  // the thread, and clearing it is taken as clearing the thread's last star.
  const messageLoaded = nextMessages.some((item) => item.id === message.id)
  const threadStarred = messageLoaded
    ? nextMessages.some((item) => item.thread_id === message.thread_id && item.starred)
    : starred

  mail$.messages.set(nextMessages)
  // The starred folder lists a thread only while some message in it is starred,
  // so a row leaves as soon as the last star is cleared and appears the moment
  // the first one is set — including when starring from the open conversation,
  // where the thread isn't listed yet.
  if (isUnifiedStarred(ui$.selectedAccount.peek(), ui$.selectedFolder.peek())) {
    const rows = mail$.threads.get()
    const listed = rows.some((item) => item.thread_id === message.thread_id)
    if (!threadStarred) {
      mail$.threads.set(rows.filter((item) => item.thread_id !== message.thread_id))
    } else if (listed) {
      mail$.threads.set(
        rows.map((item) => (item.thread_id === message.thread_id ? { ...item, starred: threadStarred } : item)),
      )
    } else {
      mail$.threads.set([...rows, { ...message, starred: threadStarred }].sort((a, b) => b.date - a.date))
    }
  } else {
    mail$.threads.set(
      mail$.threads
        .get()
        .map((thread) => (thread.thread_id === message.thread_id ? { ...thread, starred: threadStarred } : thread)),
    )
  }
  updateKanbanThread(message.thread_id, (thread) => ({ ...thread, starred: threadStarred }))

  await invoke('mail.markStarred', {
    thread_id: message.thread_id,
    folder: message.folder_id,
    message_ids: [message.id],
    starred,
  })
  if (rssAccountOfThread(message.thread_id)) refreshFeedCards(message.account_id)
}
