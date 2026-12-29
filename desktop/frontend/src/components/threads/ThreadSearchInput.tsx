import { useEffect, useRef, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import { isViewAccount, type CustomView, type CustomViewFolder } from '../../lib/customViews'
import { useTranslation } from '../../lib/i18n'
import { isRssAccount } from '../../lib/threadActions'
import { accountFolderForRole, isUnifiedStarred, unifiedFolderRole } from '../../lib/unifiedFolders'
import { accounts$, unifiedAccounts } from '../../states/accounts'
import { isPeopleAccount, isSavedSearchAccount, viewFoldersOf } from '../../states/customViews'
import { mail$ } from '../../states/mail'
import { ui$, type SearchScope } from '../../states/ui'
import { SearchBox } from '../search/SearchBox'
import { CustomViewDialog } from '../sidenav/CustomViewDialog'

/** `folderId` as `accountId` lists it: the inbox answers to "inbox" whatever its id. */
function wireFolderId(accountId: string, folderId: string): string {
  if (folderId.toLowerCase() !== 'inbox') return folderId
  return mail$.foldersByAccount[accountId].peek()?.find((folder) => folder.role === 'inbox')?.id ?? folderId
}

/** The folders an account-wide search of `folderId` reads, as the core's
 *  `query_folders` picks them: on an account with All Mail, a text search reads
 *  the folder, Inbox, Sent and All Mail; any other, and a tag search, every
 *  folder but Trash, Junk and those that hold no mail of their own. The saved
 *  search lists a message in several of them once. */
function accountSearchFolders(accountId: string, folderId: string, tagged: boolean): CustomViewFolder[] {
  const folders = mail$.foldersByAccount[accountId].peek() ?? []
  const current = wireFolderId(accountId, folderId)
  const allMail = folders.find((folder) => folder.special_use === 'all')
  const ids =
    allMail && !tagged
      ? [
          current,
          ...['inbox', 'sent'].flatMap((role) => folders.find((folder) => folder.role === role)?.id ?? []),
          allMail.id,
        ]
      : [
          current,
          ...folders
            .filter(
              (folder) =>
                folder.role !== 'trash' &&
                folder.role !== 'junk' &&
                folder.special_use !== 'flagged' &&
                folder.special_use !== 'noselect',
            )
            .map((folder) => folder.id),
        ]
  return [...new Set(ids)].map((id) => ({ accountId, folderId: id }))
}

/** The mailboxes a search for `query` of the list on screen reads, for the
 *  search saved from it to keep to. Tags, and an all-folders search, span each
 *  account the list reads. */
function listedFolders(accountId: string, folderId: string, query: string, scope: SearchScope): CustomViewFolder[] {
  const tagged = /(^|[\s(])-?tag:/i.test(query)
  const spans = scope === 'all' || tagged
  const searched = (folders: CustomViewFolder[]) =>
    spans
      ? folders.flatMap((folder) => accountSearchFolders(folder.accountId, folder.folderId, tagged))
      : folders.map((folder) => ({ ...folder, folderId: wireFolderId(folder.accountId, folder.folderId) }))
  const unique = (folders: CustomViewFolder[]) => [
    ...new Map(folders.map((folder) => [`${folder.accountId}\n${folder.folderId}`, folder])).values(),
  ]
  if (isViewAccount(accountId)) return unique(searched(viewFoldersOf(accountId)))
  if (accountId === 'unified') {
    const role = unifiedFolderRole(folderId)
    return unique(
      searched(
        unifiedAccounts()
          .filter((account) => !isRssAccount(account, account.id))
          .flatMap((account) => {
            const folder = accountFolderForRole(mail$.foldersByAccount[account.id].peek(), role)
            return folder ? [{ accountId: account.id, folderId: folder }] : []
          }),
      ),
    )
  }
  return accountId && folderId ? unique(searched([{ accountId, folderId }])) : []
}

type ThreadSearchInputProps = {
  /** The title bar's smaller box, sized to fit its row. */
  compact?: boolean
  onFocusChange?: (focused: boolean) => void
}

/**
 * The thread list's search box. It sits in the title bar when Meron draws one,
 * and in the thread list's header otherwise.
 */
export function ThreadSearchInput({ compact = false, onFocusChange }: ThreadSearchInputProps) {
  const { t } = useTranslation()
  const query = useValue(ui$.query)
  const searchScope = useValue(ui$.searchScope)
  const selectedAccount = useValue(ui$.selectedAccount)
  const selectedFolder = useValue(ui$.selectedFolder)
  const accounts = useValue(accounts$)
  const rss = isRssAccount(
    accounts.find((account) => account.id === selectedAccount),
    selectedAccount,
  )
  const starred = isUnifiedStarred(selectedAccount, selectedFolder)
  // A saved search narrowed by a search isn't saved again, as on a board.
  const savedSearch = useValue(() => isSavedSearchAccount(ui$.selectedAccount.get()))
  const people = useValue(() => isPeopleAccount(ui$.selectedAccount.get()))
  const [saving, setSaving] = useState<Omit<CustomView, 'id'> | null>(null)
  // Focus the search box when ⌘/Ctrl+Shift+F (or the palette) bumps the signal.
  const inputRef = useRef<HTMLInputElement | null>(null)
  const globalSearchFocus = useValue(ui$.globalSearchFocus)
  useEffect(() => {
    if (globalSearchFocus === 0) return
    const input = inputRef.current
    input?.focus()
    input?.select()
  }, [globalSearchFocus])

  return (
    <>
      <SearchBox
        value={query}
        onChange={(next) => ui$.query.set(next)}
        placeholder={people ? t('people.search') : rss ? t('threads.searchFeeds') : t('threads.searchMessages')}
        compact={compact}
        className="flex-1"
        inputRef={inputRef}
        onFocusChange={onFocusChange}
        // Feed search is plain text, and people are found by name or address;
        // the operators are mail's.
        options={
          rss || people
            ? undefined
            : {
                onSearch: (next) => {
                  ui$.query.set(next)
                  inputRef.current?.focus()
                },
                // A saved search keeps to its own folders, whatever the scope.
                folderScope:
                  starred || savedSearch
                    ? undefined
                    : {
                        value: searchScope,
                        onChange: (scope) => ui$.searchScope.set(scope),
                      },
                onSaveView:
                  starred || savedSearch
                    ? undefined
                    : (next) =>
                        setSaving({
                          name: next,
                          query: next,
                          folders: listedFolders(selectedAccount, selectedFolder, next, searchScope),
                        }),
              }
        }
      />
      {saving && <CustomViewDialog initial={saving} onClose={() => setSaving(null)} />}
    </>
  )
}
