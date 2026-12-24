import { useValue } from '@legendapp/state/react'
import { useMemo } from 'react'
import { chatSourceAccount, chatSourceFolders } from '../../lib/chatSources'
import { mediaUrl } from '../../lib/composerMedia'
import type { AccountGroup } from '../../lib/folderTree'
import { chats$ } from '../../states/chats'
import { titleOf } from './ChatsList'
import { serviceName, useChatLabels } from './labels'

/** The chat accounts as the folder pickers show mail accounts, `withChats` with
 *  each chat to pick on its own. */
export function useChatSourceGroups(withChats = false): AccountGroup[] {
  const label = useChatLabels()
  const accounts = useValue(chats$.accounts)
  const folders = useValue(chats$.folders)
  const list = useValue(chats$.list)
  return useMemo(
    () =>
      accounts.map((account) => ({
        accountId: chatSourceAccount(account.id),
        label: `${serviceName(account.service)} · ${account.name}`,
        avatarUrl: account.avatar ? mediaUrl(account.avatar) : undefined,
        isRSS: false,
        folders: chatSourceFolders(
          account,
          folders,
          label('allChats'),
          withChats
            ? list
                ?.filter((chat) => chat.account_id === account.id)
                .map((chat) => ({ id: chat.id, title: titleOf(label, chat) }))
            : [],
        ),
      })),
    [accounts, folders, list, withChats],
  )
}
