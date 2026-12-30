import { batch } from '@legendapp/state'
import type { Chat } from '../generated/protocol'
import { isNarrowWindow } from '../lib/useNarrowWindow'
import type { MessageTab } from '../types'
import { chatText } from '../components/chats/labels'
import { chatKey, chats$, forgetOpenChat, openChat, openChats, returnToChat, titleOf, type ChatRef } from './chats'
import { compose$ } from './composeState'
import { kanban$ } from './kanban'
import { closeMessageTab, closeMessageTabs, conversationTabsEnabled, currentConversationThread } from './messageTabs'
import { ui$ } from './ui'

// Chats in the tab strip of the conversations. A chat tab is of kind 'chat',
// and Current holds a chat while `ui$.chatBeside` is set, or in the chats view.

/** The chat a tab is of, as `chatKey` names it, or empty. */
export const chatOfTab = (tab: MessageTab | undefined) => (tab?.kind === 'chat' ? `${tab.accountId}:${tab.chatId}` : '')

const tabOf = (key: string) => compose$.tabs.peek().find((tab) => chatOfTab(tab) === key)
const activeTab = () => compose$.tabs.get().find((tab) => tab.id === compose$.activeTab.get())

/** Whether Current is for a chat, rather than for mail. */
export const currentIsChat = () => ui$.chatsOpen.get() || ui$.chatBeside.get()

/** The tab on screen, or empty for Current. The chats view has no place for
 *  mail: a tab of it waits there until that is left. */
export function tabOnScreen(): string {
  const tab = activeTab()
  return tab && (tab.kind === 'chat' || !ui$.chatsOpen.get()) ? tab.id : ''
}

/** The chat in the conversation's place, or empty while mail is there. */
export function chatOnScreen(): string {
  const shown = tabOnScreen()
  if (shown) return chatOfTab(activeTab())
  return currentIsChat() ? compose$.currentChat.get() : ''
}

/** Have the chat that is on screen loaded, where it was left. */
export function syncOpenChat() {
  const key = chatOnScreen()
  const selected = chats$.selected.peek()
  if (key) {
    if (key !== selected) returnToChat(key)
  } else if (selected && (ui$.chatsOpen.peek() || (compose$.currentChat.peek() !== selected && !tabOf(selected))))
    forgetOpenChat()
}

/** Show a tab that is open. */
export function activateTab(tab: MessageTab) {
  batch(() => {
    if (tab.kind !== 'chat') ui$.chatsOpen.set(false)
    // Before selectedThread, so that Current keeps its own.
    compose$.activeTab.set(tab.id)
    if (tab.kind === 'thread') ui$.selectedThread.set(tab.threadId)
    if (tab.kind === 'chat') ui$.selectedThread.set('')
    ui$.mobilePane.set('conversation')
  })
  syncOpenChat()
}

/** Show the chat in Current. */
export function activateCurrentChat() {
  if (tabOnScreen()) {
    batch(() => {
      compose$.activeTab.set('')
      ui$.selectedThread.set('')
    })
  }
  syncOpenChat()
}

/** Make a chat Current in the place of mail. */
function takeCurrent(key: string) {
  batch(() => {
    kanban$.paneThreadId.set('')
    kanban$.paneColumnKey.set('')
    compose$.conversationThread.set('')
    compose$.currentChat.set(key)
    ui$.chatBeside.set(true)
    compose$.activeTab.set('')
    ui$.selectedThread.set('')
    ui$.mobilePane.set('conversation')
  })
}

/** Bring a chat that is being opened on screen: in its tab, if it has one, or
 *  in Current. */
export function placeChat(key: string) {
  const tab = tabOf(key)
  if (tab) return activateTab(tab)
  if (ui$.chatsOpen.peek()) {
    compose$.currentChat.set(key)
    activateCurrentChat()
  } else if (chatOnScreen()) takeCurrent(key)
  else compose$.currentChat.set(key)
}

/** Open a chat picked in a list. One kept in a tab is shown as it was left. */
export function pickChat(chat: ChatRef) {
  const tab = tabOf(chatKey(chat))
  if (tab) activateTab(tab)
  else void openChat(chat)
}

/** Have a place for a chat beside a board or a mail list, which stays where it
 *  is. A narrow window has no room for both. */
export function makeRoomBeside(chat: ChatRef) {
  const key = chatKey(chat)
  if (tabOf(key)) return
  if (isNarrowWindow()) openChats(chat.account_id)
  else takeCurrent(key)
}

/** The same as `pickChat`, from a board or a mail list. */
export function openChatBeside(chat: ChatRef) {
  makeRoomBeside(chat)
  pickChat(chat)
}

/** Open a chat in a tab of its own. From Current it moves there. */
export function openChatTab(chat: Chat) {
  if (!conversationTabsEnabled()) return ui$.chatsOpen.peek() ? pickChat(chat) : openChatBeside(chat)
  const key = chatKey(chat)
  batch(() => {
    if (!tabOf(key)) {
      const title = titleOf(chatText, chat)
      const tab: MessageTab = {
        id: `chat-${key}`,
        kind: 'chat',
        messageId: '',
        threadId: '',
        accountId: chat.account_id,
        chatId: chat.id,
        subject: title,
        from: title,
        body: '',
        viewMode: 'plain',
      }
      if (compose$.currentChat.peek() === key) {
        compose$.tabs.unshift(tab)
        compose$.currentChat.set('')
        ui$.chatBeside.set(false)
      } else compose$.tabs.push(tab)
    }
    activateTab(tabOf(key)!)
  })
}

/** Close the chat in Current. */
export function closeCurrentChat() {
  const last = compose$.tabs.peek().at(-1)
  batch(() => {
    compose$.currentChat.set('')
    if (!ui$.chatBeside.peek()) return
    ui$.chatBeside.set(false)
    if (activeTab()) return
    if (last) activateTab(last)
    else ui$.mobilePane.set('threads')
  })
  syncOpenChat()
}

/** Close the chat on screen, with its tab. */
export function closeChat() {
  const tab = tabOnScreen()
  if (tab && chatOnScreen()) void closeMessageTab(tab)
  else closeCurrentChat()
  syncOpenChat()
}

/** In a narrow window, go back from the chat to the list. */
export function leaveChat() {
  if (!ui$.chatsOpen.peek()) return ui$.mobilePane.set('threads')
  compose$.currentChat.set('')
  activateCurrentChat()
}

/** Close chats that are gone, wherever they are open. */
export function dropChats(gone: (key: string) => boolean) {
  const tabs = compose$.tabs.peek().filter((tab) => tab.kind === 'chat' && gone(chatOfTab(tab)))
  closeMessageTabs(tabs.map((tab) => tab.id))
  if (gone(compose$.currentChat.peek())) closeCurrentChat()
  syncOpenChat()
}

/** Once chats make way for mail, show a tab if there is nothing in Current: it
 *  isn't offered then, and a board would hide the tabs along with it. */
function handOver() {
  queueMicrotask(() => {
    if (currentIsChat() || activeTab()) return
    const thread = currentConversationThread()
    const last = compose$.tabs.peek().at(-1)
    if (thread) {
      if (!ui$.selectedThread.peek()) ui$.selectedThread.set(thread)
    } else if (last) {
      // A narrow window stays at the list.
      const pane = ui$.mobilePane.peek()
      activateTab(last)
      ui$.mobilePane.set(pane)
    }
  })
}
ui$.chatsOpen.onChange(({ value }) => value || handOver())
ui$.chatBeside.onChange(({ value }) => value || handOver())
