import { invoke } from '../lib/bridge'
import {
  isPeopleView,
  isSavedSearch,
  keepsAccountsApart,
  viewIdOf,
  type CustomView,
  type CustomViewFolder,
} from '../lib/customViews'
import type { Chat } from '../generated/protocol'
import { accounts$ } from './accounts'
import { chatsOf } from './chats'
import { mail$ } from './mail'
import { hasOnlyBootstrapInbox } from './mailFolders'
import { hydrateSettings, settings$, settingSaved } from './settings'

// Custom views: the user's own merged lists of folders.

/** The folders the view `accountId` addresses shows; none when it is not a view.
 *  Leaves out accounts this device does not have and folders their server no
 *  longer lists, as the core does. */
export function viewFoldersOf(accountId: string): CustomViewFolder[] {
  const id = viewIdOf(accountId)
  if (!id) return []
  const known = new Set(accounts$.get().map((account) => account.id))
  const view = settings$.customViews.get().find((item) => item.id === id)
  return view?.folders.filter((folder) => known.has(folder.accountId) && !folderGone(folder)) ?? []
}

/** What the view `accountId` addresses lists chats of. A saved search is one of mail. */
export function viewSourcesOf(accountId: string): CustomViewFolder[] {
  const id = viewIdOf(accountId)
  const view = id ? settings$.customViews.get().find((item) => item.id === id) : undefined
  return view && !isSavedSearch(view) ? view.folders : []
}

/** The chats that view lists. */
export const viewChatsOf = (accountId: string): Chat[] => chatsOf(viewSourcesOf(accountId))

/** Whether `accountId` addresses a view that is a saved search. */
export function isSavedSearchAccount(accountId: string): boolean {
  const id = viewIdOf(accountId)
  return !!id && isSavedSearch(settings$.customViews.get().find((view) => view.id === id))
}

/** The search `accountId` addresses when it is a saved one, else ''. */
export function savedSearchQuery(accountId: string): string {
  const id = viewIdOf(accountId)
  return (id && settings$.customViews.peek().find((view) => view.id === id)?.query) || ''
}

/** Whether `accountId` addresses a view that lists people. */
export function isPeopleAccount(accountId: string): boolean {
  const id = viewIdOf(accountId)
  return !!id && isPeopleView(settings$.customViews.get().find((view) => view.id === id))
}

/** Whether it can list someone for the mail in `mailAccount`; without one, for
 *  the mail in all its accounts. */
export function listsPeopleOf(accountId: string, mailAccount: string | undefined): boolean {
  const id = viewIdOf(accountId)
  const view = settings$.customViews.get().find((item) => item.id === id)
  if (!isPeopleView(view)) return false
  if (!mailAccount) return !keepsAccountsApart(view)
  return keepsAccountsApart(view) && view!.folders.some((folder) => folder.accountId === mailAccount)
}

/** Whether the account's folders are known and `folder` is not one of them. */
export function folderGone({ accountId, folderId }: CustomViewFolder): boolean {
  const folders = mail$.foldersByAccount[accountId].get()
  if (!folders?.length || hasOnlyBootstrapInbox(folders)) return false
  return folderId.toLowerCase() !== 'inbox' && !folders.some((folder) => folder.id === folderId)
}

/** Create a view, or replace the one with the same id. Settles once the core
 *  has it, as the core resolves a view's folders from its own store. Rejects,
 *  with the view as it was, when it could not be saved. */
export async function saveCustomView(view: CustomView): Promise<void> {
  const query = view.query?.trim() ?? ''
  const avatarUrl = view.avatarUrl?.trim() ?? ''
  const next: CustomView = {
    id: view.id,
    name: view.name.trim(),
    folders: view.folders,
    ...(query ? { query } : {}),
    ...(view.groupBy ? { groupBy: view.groupBy } : {}),
    ...(view.include?.length ? { include: view.include } : {}),
    ...(avatarUrl ? { avatarUrl } : {}),
  }
  const views = settings$.customViews.peek()
  const previous = views.find((item) => item.id === view.id)
  settings$.customViews.set(previous ? views.map((item) => (item === previous ? next : item)) : [...views, next])
  try {
    await settingSaved('customViews')
  } catch (error) {
    // Only this edit: the list may have changed again meanwhile.
    const current = settings$.customViews.peek()
    if (current.includes(next)) {
      settings$.customViews.set(current.flatMap((item) => (item !== next ? [item] : previous ? [previous] : [])))
    }
    throw error
  }
}

/** Delete a view. One on screen gives way to the unified inbox (useAppEffects). */
export function removeCustomView(id: string) {
  settings$.customViews.set(settings$.customViews.peek().filter((view) => view.id !== id))
}

export function moveCustomView(from: number, to: number) {
  const views = [...settings$.customViews.peek()]
  if (from < 0 || to < 0 || from >= views.length || to >= views.length) return
  views.splice(to, 0, ...views.splice(from, 1))
  settings$.customViews.set(views)
}

/** Read the views again after the core edited them: it follows folder renames
 *  and deletions and account removals itself, and a later edit here writes the
 *  whole list, so it must start from what the core has. */
export async function reloadCustomViews() {
  if (settings$.customViews.peek().length === 0) return
  const { prefs } = await invoke<{ prefs?: Record<string, unknown> }>('app.prefsGet', { keys: ['custom_views'] })
  hydrateSettings(prefs ?? {})
}
