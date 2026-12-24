import { isNarrowWindow } from '../lib/useNarrowWindow'
import { openChat, openChats, type ChatRef } from './chats'
import { closeCurrentConversation } from './kanban'
import { ui$ } from './ui'

/** Open a chat from a board or a mail list, which stays where it is. A narrow
 *  window has no room for both. */
export function openChatBeside(chat: ChatRef) {
  if (isNarrowWindow()) openChats(chat.account_id)
  else {
    closeCurrentConversation()
    ui$.chatBeside.set(true)
  }
  void openChat(chat)
}
