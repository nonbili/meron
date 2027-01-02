import type { Folder } from '../types'

/** One mailbox a custom view lists. */
export type CustomViewFolder = { accountId: string; folderId: string }

/** A named list of folders, from any mail accounts, read as one list. With a
 *  query it is a saved search: only the mail of those folders that matches. */
export type CustomView = {
  id: string
  name: string
  folders: CustomViewFolder[]
  query?: string
  /** `person`: list the people of one-to-one mail, each with all of it exchanged
   *  with them, rather than threads. `personAccount`: list them once for each account,
   *  with the mail in it. Another value is a newer version's, and kept. */
  groupBy?: string
  /** What a list of people takes in of senders never written to, beyond
   *  personal mail: `automated`, `newsletters`. Others are a newer version's, and kept. */
  include?: string[]
  /** Its own image on the rail, an upload under /media/avatars/, as a board's. */
  avatarUrl?: string
}

/** What an account id starts with when it addresses a view; the core reads it too. */
const VIEW_ACCOUNT_PREFIX = 'view:'

export function viewAccountId(viewId: string): string {
  return VIEW_ACCOUNT_PREFIX + viewId
}

/** The view an account id addresses, or '' for anything else. */
export function viewIdOf(accountId: string): string {
  return accountId.startsWith(VIEW_ACCOUNT_PREFIX) ? accountId.slice(VIEW_ACCOUNT_PREFIX.length) : ''
}

export function isViewAccount(accountId: string): boolean {
  return viewIdOf(accountId) !== ''
}

/** A pseudo-account whose list merges several mailboxes: unified, or a view. */
export function isMergedAccount(accountId: string): boolean {
  return accountId === 'unified' || isViewAccount(accountId)
}

export function sanitizeCustomViews(raw: unknown): CustomView[] | null {
  if (!Array.isArray(raw)) return null
  const seen = new Set<string>()
  return raw.flatMap((item): CustomView[] => {
    if (!item || typeof item.id !== 'string' || !item.id || seen.has(item.id)) return []
    if (typeof item.name !== 'string' || !item.name.trim()) return []
    seen.add(item.id)
    const folders = (Array.isArray(item.folders) ? item.folders : []).flatMap(
      (folder: Partial<CustomViewFolder> | null): CustomViewFolder[] =>
        folder &&
        typeof folder.accountId === 'string' &&
        typeof folder.folderId === 'string' &&
        folder.accountId &&
        folder.folderId
          ? [{ accountId: folder.accountId, folderId: folder.folderId }]
          : [],
    )
    const query = typeof item.query === 'string' ? item.query.trim() : ''
    const groupBy = typeof item.groupBy === 'string' ? item.groupBy : ''
    const include = (Array.isArray(item.include) ? item.include : []).filter(
      (kind: unknown): kind is string => typeof kind === 'string' && !!kind,
    )
    const avatarUrl =
      typeof item.avatarUrl === 'string' && item.avatarUrl.startsWith('/media/avatars/') ? item.avatarUrl : ''
    return [
      {
        id: item.id,
        name: item.name.trim(),
        folders,
        ...(query ? { query } : {}),
        ...(groupBy ? { groupBy } : {}),
        ...(include.length ? { include } : {}),
        ...(avatarUrl ? { avatarUrl } : {}),
      },
    ]
  })
}

/** A folder's cached row. The inbox answers to "inbox" whatever its id. */
function cachedFolder(folders: Folder[] | undefined, folderId: string): Folder | undefined {
  const inbox = folderId.toLowerCase() === 'inbox'
  return folders?.find(
    (folder) => folder.id === folderId || (inbox && (folder.role === 'inbox' || folder.id.toLowerCase() === 'inbox')),
  )
}

/** Whether the view is a saved search, which lists only part of its folders. */
export function isSavedSearch(view: CustomView | undefined): boolean {
  return !!view?.query
}

/** Whether the view lists people rather than threads. A saved search lists the
 *  mail that matches, whatever else is set. */
export function isPeopleView(view: CustomView | undefined): boolean {
  return (view?.groupBy === 'person' || keepsAccountsApart(view)) && !isSavedSearch(view!)
}

/** Whether a view that lists people lists them once for each account. */
export function keepsAccountsApart(view: CustomView | undefined): boolean {
  return view?.groupBy === 'personAccount'
}

/** `include` with each of `chosen` in it or not, and the rest as it was. */
export function editedInclude(include: string[] | undefined, chosen: Record<string, boolean>): string[] {
  const kept = (include ?? []).filter((kind) => !(kind in chosen))
  return [...kept, ...Object.keys(chosen).filter((kind) => chosen[kind])]
}

/** Unread mail across a view's folders, from the cached folder counts. A saved
 *  search has none to tell: its folders' counts include mail it does not list. */
export function viewUnread(view: CustomView, foldersByAccount: Record<string, Folder[] | undefined>): number {
  if (isSavedSearch(view)) return 0
  return view.folders.reduce(
    (sum, { accountId, folderId }) => sum + (cachedFolder(foldersByAccount[accountId], folderId)?.unread ?? 0),
    0,
  )
}
