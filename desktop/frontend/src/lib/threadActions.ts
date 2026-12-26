import { invoke } from './bridge'
import type { Account, Folder, Message } from '../types'
import type { FilterMode } from '../states/ui'
import { t } from './i18n'
import { UNIFIED_ACCOUNT } from './unifiedFolders'

export function isRssAccount(account: Account | undefined, accountId: string): boolean {
  return account?.provider === 'rss' || account?.auth_type === 'rss' || accountId.startsWith('rss-')
}

// What an RSS account's Inbox is called: it lists every feed of the account,
// whatever folder it is in, and cannot be renamed.
export function feedInboxName(): string {
  return t('feeds.allFeeds')
}

/** What a folder menu calls `folder`: an account's Inbox as the header and the
 * side navigation do, not by the server's "INBOX". `name` is the folder's own;
 * the unified view's say whose mail they list. */
export function folderMenuName(folder: Folder | undefined, name: string, feeds = false): string {
  if (folder?.role !== 'inbox' || folder.account_id === UNIFIED_ACCOUNT) return name
  return feeds ? feedInboxName() : t('folders.roles.inbox')
}

// An RSS account's "All articles" card (`<account>#rss#all`), or one of its
// folders' (`<account>#rss#all.<folder, base64url>`): every feed's items as one
// timeline. It is no feed, so feed actions (edit, move, delete) stay off it.
export function isAllFeedsThreadId(threadId: string): boolean {
  return /#rss#all(\.[A-Za-z0-9_-]+)?$/.test(threadId)
}

// Newest first, with an RSS account's "All" card leading: it is as new as its
// newest feed, and above it, as the core lists it.
export function newestThreadFirst(a: Message, b: Message): number {
  return Number(!!b.all_feeds) - Number(!!a.all_feeds) || b.date - a.date
}

// The core names the "All" card in English; show it in the app's language.
export function labelThreads(threads: Message[] | undefined): Message[] {
  if (!threads) return []
  if (!threads.some((thread) => thread.all_feeds)) return threads
  const label = t('feeds.allArticles')
  return threads.map((thread) => (thread.all_feeds ? { ...thread, from_name: label, subject: label } : thread))
}

// Pure thread filter shared by the chat thread list and kanban columns. `keepId`
// is an open thread to keep visible even when it no longer matches the filter
// (e.g. selecting an unread thread marks it read but it shouldn't vanish).
// `attachmentsOnly` is the independent attachments toggle, applied on top of
// the read-state `mode`.
export function filterThreads(
  threads: Message[],
  mode: FilterMode,
  keepId?: string,
  keepIds?: Record<string, boolean>,
  attachmentsOnly = false,
): Message[] {
  const matchesMode = (thread: Message) =>
    mode === 'unread' ? thread.unread : mode === 'starred' ? thread.starred || !!thread.has_starred_items : true
  if (mode === 'all' && !attachmentsOnly) return threads
  return threads.filter(
    (thread) =>
      thread.thread_id === keepId ||
      !!keepIds?.[thread.thread_id] ||
      (matchesMode(thread) && (!attachmentsOnly || thread.has_attachments)),
  )
}

// Mark a set of threads read on the backend. Mail accounts are marked folder-wide
// in one call each; RSS feeds (no folder-wide flag) are marked per-thread. The
// caller owns the optimistic local-state update.
export async function markThreadsReadRemote(threads: Message[], accounts: Account[], folderId: string): Promise<void> {
  const mailAccounts = new Set<string>()
  const rssThreadIds: string[] = []
  for (const thread of threads) {
    const account = accounts.find((acc) => acc.id === thread.account_id)
    if (isRssAccount(account, thread.account_id)) {
      rssThreadIds.push(thread.thread_id)
    } else {
      mailAccounts.add(thread.account_id)
    }
  }

  await Promise.all([
    ...Array.from(mailAccounts).map((accountId) =>
      invoke('mail.markAllRead', { account_id: accountId, folder_id: folderId }).catch((err) =>
        console.error('markAllRead failed:', err),
      ),
    ),
    ...rssThreadIds.map((threadId) =>
      invoke('mail.markRead', { thread_id: threadId }).catch((err) => console.error('markAllRead (rss) failed:', err)),
    ),
  ])
}
