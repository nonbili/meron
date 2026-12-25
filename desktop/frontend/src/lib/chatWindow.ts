import { chatKey, chats$, timeline$, titleOf, type ChatRef } from '../states/chats'
import { chatText } from '../components/chats/labels'
import { handOverDrafts } from '../states/chatDrafts'
import { attached$ } from '../states/chatFiles'
import { dropChats } from '../states/chatTabs'
import { showToast } from '../states/ui'
import type { ComposerAttachment } from '../types'
import { invoke } from './bridge'
import { errorMessage } from './errors'

/** What a window is opened with. */
export type ChatWindowRef = { account_id: string; chat_id: number; files?: ComposerAttachment[] }

/** Open a chat in a window of its own, with what is being written in it.
 *  Whether it is there. */
export async function openChatWindow(chat: ChatRef): Promise<boolean> {
  const key = chatKey(chat)
  const known =
    chats$.list.peek()?.find((one) => chatKey(one) === key) ??
    (timeline$.key.peek() === key ? timeline$.chat.peek() : null)
  const files = attached$.files[key].peek() ?? []
  try {
    // The window asks the core for the draft.
    await handOverDrafts()
    await invoke('threadWindow.open', {
      chat: { account_id: chat.account_id, chat_id: chat.id, files: JSON.parse(JSON.stringify(files)) },
      subject: known ? titleOf(chatText, known) : '',
    })
  } catch (error) {
    showToast(errorMessage(error, ''), 'error')
    return false
  }
  // They are the window's now. One attached meanwhile stays.
  if (files.length) attached$.files[key].set((now) => (now ?? []).filter((file) => !files.includes(file)))
  return true
}

/** The same, and close it here. */
export async function moveChatToWindow(key: string) {
  const at = key.lastIndexOf(':')
  const chat = { account_id: key.slice(0, at), id: Number(key.slice(at + 1)) }
  if (await openChatWindow(chat)) dropChats((one) => one === key)
}
