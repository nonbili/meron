import type { Chat, ChatAccount, ChatFolder } from '../generated/protocol'
import type { Folder } from '../types'

/** Chats in a place made for mail folders, a Kanban column or a smart folder:
 *  the account is named `chat:<id>`, and the folder is all of its chats, a
 *  space or a single chat. */
export type ChatSource = { accountId: string; folderId: string }

const PREFIX = 'chat:'
export const ALL_CHATS = 'all'
const SPACE = 'space-'
const ONE = 'chat-'

export const chatSourceAccount = (accountId: string) => PREFIX + accountId
export const isChatSource = (accountId: string) => accountId.startsWith(PREFIX)
/** The chat account a source is of, or empty for one of mail. */
export const chatAccountOf = (accountId: string) => (isChatSource(accountId) ? accountId.slice(PREFIX.length) : '')

/** Whether a source's folder is one chat, rather than all of them or a space. */
export const isSingleChat = (folderId: string) => folderId.startsWith(ONE)

/** What a source lists, in the order of `chats`. */
export function chatsIn({ accountId, folderId }: ChatSource, chats: Chat[], folders: ChatFolder[]): Chat[] {
  const account = chatAccountOf(accountId)
  const own = chats.filter((chat) => chat.account_id === account)
  if (folderId === ALL_CHATS) return own
  if (isSingleChat(folderId)) return own.filter((chat) => `${ONE}${chat.id}` === folderId)
  const space = folders.find((folder) => folder.account_id === account && `${SPACE}${folder.id}` === folderId)
  return own.filter((chat) => space?.chat_ids.includes(chat.id))
}

/** What can be picked of an account, as the folder pickers list folders.
 *  `single` are the chats that can be picked on their own. */
export function chatSourceFolders(
  account: ChatAccount,
  folders: ChatFolder[],
  allChats: string,
  single: { id: number; title: string }[] = [],
): Folder[] {
  const row = (id: string, name: string): Folder => ({
    id,
    account_id: chatSourceAccount(account.id),
    name,
    role: 'folder',
    unread: 0,
    delimiter: '',
    notify: false,
  })
  return [
    row(ALL_CHATS, allChats),
    ...folders.filter(({ account_id }) => account_id === account.id).map(({ id, title }) => row(SPACE + id, title)),
    ...single.map(({ id, title }) => row(ONE + id, title)),
  ]
}

/** The space a source lists, if that is what it is. */
export const spaceOf = ({ accountId, folderId }: ChatSource, folders: ChatFolder[]) =>
  folders.find(({ account_id, id }) => account_id === chatAccountOf(accountId) && SPACE + id === folderId)

/** Mail and chats as one list, newest first; each is in that order already.
 *  With more mail to load, chats older than what is here wait for it. */
export function mixChats<T extends { date: number }>(threads: T[], chats: Chat[], hasMore: boolean): (T | Chat)[] {
  const dateOf = (chat: Chat) => chat.last_date / 1000
  const left = [...chats].sort((a, b) => b.last_date - a.last_date)
  const rows: (T | Chat)[] = []
  for (const thread of threads) {
    while (left.length && dateOf(left[0]) >= thread.date) rows.push(left.shift()!)
    rows.push(thread)
  }
  return hasMore ? rows : [...rows, ...left]
}
