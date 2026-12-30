import { afterEach, beforeEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import type { Chat, ChatAccount, ChatMessage } from '../../generated/protocol'
import {
  chats$,
  confirmLeaveChat,
  leaveChatAt,
  openChat,
  openChats,
  openNotifiedChat,
  placeIn,
  timeline$,
  watchChats,
} from '../../states/chats'
import {
  activateTab,
  chatOnScreen,
  closeChat,
  dropChats,
  openChatBeside,
  openChatTab,
  pickChat,
  tabOnScreen,
} from '../../states/chatTabs'
import { closeMessageTab, openThreadTab, showPickedThread } from '../../states/compose'
import { compose$, COMPOSE_TABS_KEY, loadPersistedTabs } from '../../states/composeState'
import { kanban$ } from '../../states/kanban'
import { settings$ } from '../../states/settings'
import { settleConfirm, ui$ } from '../../states/ui'
import type { Message } from '../../types'
import { ChatPane } from './ChatPane'
import { ChatsList } from './ChatsList'

const chat = (id: number, title: string, unread = 0) =>
  ({
    account_id: 'a1',
    id,
    title,
    unread,
    kind: 'direct',
    last_date: id,
    can_send: true,
    joined: true,
    draft: '',
  }) as Chat
const ada = chat(1, 'Ada')
const bob = chat(2, 'Bob', 3)
const mail = (id: string) => ({ thread_id: id, id, account_id: 'acc-1', folder_id: 'INBOX', subject: id }) as Message
const message = (id: number, text: string): ChatMessage =>
  ({
    id,
    sender_id: 'u5',
    sender_name: 'Bob',
    date: 1_700_000_000_000 + id * 1000,
    state: 'ok',
    runs: [{ text, styles: [], url: '', actor: '' }],
    media: [],
    reactions: [],
    thread: '',
  }) as unknown as ChatMessage

let stop: () => void
let asked: { command: string; params: any }[]
const previousGo = (window as any).go
const settle = () => act(async () => void (await new Promise((resolve) => setTimeout(resolve, 0))))
const names = () => compose$.tabs.peek().map((tab) => tab.subject)

beforeEach(async () => {
  asked = []
  const answers: Record<string, unknown> = {
    'chat.accounts': { services: [], accounts: [{ id: 'a1', service: 'matrix', name: 'Me' } as ChatAccount] },
    'chat.list': { chats: [ada, bob], folders: [] },
  }
  const invoke = async (command: string, params: any) => {
    asked.push({ command, params })
    if (command !== 'chat.messages') return answers[command] ?? { ok: true }
    const older = params.before === 'older'
    return {
      chat: [ada, bob].find(({ id }) => id === params.chat_id),
      messages: older ? [message(1, 'first')] : [message(3, 'newest'), message(2, 'second')],
      next: older ? '' : 'older',
      missing_newest: false,
    }
  }
  ;(window as any).go = { main: { App: { Invoke: invoke } } }
  stop = watchChats()
  await settle()
})

afterEach(async () => {
  cleanup()
  compose$.tabs.set([])
  compose$.activeTab.set('')
  compose$.conversationThread.set('')
  closeChat()
  ui$.selectedThread.set('')
  ui$.chatsOpen.set(false)
  ui$.calendarOpen.set(false)
  kanban$.activeBoardId.set('')
  await settle()
  stop()
  chats$.assign({ accounts: [], list: null, account: '' })
  settings$.conversationTabs.set(true)
  ;(window as any).go = previousGo
})

it('keeps chats and mail open side by side in the strip', async () => {
  showPickedThread('t1')
  openChatTab(ada)
  openThreadTab(mail('t2'))
  openChatTab(bob)
  expect(names()).toEqual(['Ada', 't2', 'Bob'])
  expect(chatOnScreen()).toBe('a1:2')
  // Nothing in the background is taken for the mail on screen.
  expect(ui$.selectedThread.peek()).toBe('')
  expect(compose$.conversationThread.peek()).toBe('t1')

  activateTab(compose$.tabs.peek()[1])
  expect(chatOnScreen()).toBe('')
  expect(ui$.selectedThread.peek()).toBe('t2')

  // Picked again, it shows in its tab.
  openChatBeside(ada)
  expect(chatOnScreen()).toBe('a1:1')
  expect(ui$.chatBeside.peek()).toBe(false)
  expect(chats$.selected.peek()).toBe('a1:1')
  expect(names()).toHaveLength(3)
})

it('opens the chat of a notification beside the board', () => {
  kanban$.activeBoardId.set('board')
  ui$.calendarOpen.set(true)
  expect(openNotifiedChat('meron-chat#a1#1#7')).toBe(true)
  expect(ui$.calendarOpen.peek()).toBe(false)
  expect(ui$.chatsOpen.peek()).toBe(false)
  expect(kanban$.activeBoardId.peek()).toBe('board')
  expect(chatOnScreen()).toBe('a1:1')
  expect(chats$.selected.peek()).toBe('a1:1')

  // The chats view, opened from the board, is not left for it.
  openChats('a1')
  openNotifiedChat('meron-chat#a1#2#7')
  expect(ui$.chatsOpen.peek()).toBe(true)
  expect(chatOnScreen()).toBe('a1:2')
})

it('opens the chat of a notification at its newest message in the tab it has', async () => {
  kanban$.activeBoardId.set('board')
  openChatTab(ada)
  await settle()
  await act(() => openChat(ada, 0, { thread: '$root', id: 2 }))
  expect(timeline$.thread.peek()).toBe('$root')
  openThreadTab(mail('t1'))

  openNotifiedChat('meron-chat#a1#1#7')
  await settle()
  expect(tabOnScreen()).toBe('chat-a1:1')
  expect(timeline$.thread.peek()).toBe('')
  expect(ui$.chatsOpen.peek()).toBe(false)
})

it('opens the chat of a notification in the chats view of a narrow window', () => {
  const previous = window.matchMedia
  window.matchMedia = (() => ({ matches: true })) as any
  try {
    kanban$.activeBoardId.set('board')
    openChatTab(ada)
    openNotifiedChat('meron-chat#a1#1#7')
    expect(ui$.chatsOpen.peek()).toBe(true)
    expect(tabOnScreen()).toBe('chat-a1:1')
  } finally {
    window.matchMedia = previous
  }
})

it('holds a chat or mail in Current, while tabs come and go', async () => {
  openChatBeside(ada)
  openThreadTab(mail('t1'))
  expect(chatOnScreen()).toBe('')
  // Not lost by that.
  expect(compose$.currentChat.peek()).toBe('a1:1')
  await closeMessageTab('thread-t1')
  await settle()
  expect(chatOnScreen()).toBe('a1:1')
  expect(ui$.selectedThread.peek()).toBe('')
  showPickedThread('t2')
  await settle()
  expect(chatOnScreen()).toBe('')
  expect(compose$.conversationThread.peek()).toBe('t2')
})

it('moves the chat in Current to a tab, and hands over to it', async () => {
  openThreadTab(mail('t1'))
  openChatBeside(ada)
  openChatTab(ada)
  expect(names()).toEqual(['Ada', 't1'])
  expect(compose$.currentChat.peek()).toBe('')
  openChatBeside(bob)
  closeChat()
  // Nothing is left in Current: a tab shows.
  expect(tabOnScreen()).toBe('thread-t1')
  expect(ui$.selectedThread.peek()).toBe('t1')
})

it('leaves mail out of the chats view, where its tab waits', async () => {
  openThreadTab(mail('t1'))
  openChats()
  await settle()
  expect(tabOnScreen()).toBe('')
  pickChat(ada)
  expect(chatOnScreen()).toBe('a1:1')
  activateTab(compose$.tabs.peek()[0])
  expect(ui$.chatsOpen.peek()).toBe(false)
  expect(tabOnScreen()).toBe('thread-t1')
  // With a chat in front, leaving brings mail back.
  openChats()
  openChatTab(bob)
  await closeMessageTab('chat-a1:2')
  expect(chatOnScreen()).toBe('a1:1')
  ui$.chatsOpen.set(false)
  await settle()
  expect(tabOnScreen()).toBe('thread-t1')
})

it('shows names and what is new on the tabs, and opens them from the list', async () => {
  openChats()
  const view = render(
    <>
      <ChatsList />
      <ChatPane />
    </>,
  )
  const list = within(view.getByRole('region', { name: 'Chats' }))
  fireEvent.click(await list.findByRole('button', { name: /Bob/ }), { ctrlKey: true })
  fireEvent.click(list.getByRole('button', { name: /Ada/ }))
  await settle()
  const strip = view.container.querySelector<HTMLElement>('[data-tab-id="chat-a1:2"]')!
  expect(within(strip).getByLabelText(/unread/).textContent).toBe('3')
  expect(view.container.querySelector('[data-tab-id=""]')!.textContent).toContain('Ada')
  fireEvent.click(strip)
  await settle()
  expect(chatOnScreen()).toBe('a1:2')
  expect(view.getByRole('region', { name: 'Bob' })).toBeTruthy()
  // Kept from Current with a double click.
  fireEvent.doubleClick(view.container.querySelector('[data-tab-id=""]')!)
  await settle()
  expect(names()).toEqual(['Ada', 'Bob'])
})

it('goes back to where a chat was left, though it is further up', async () => {
  openChatTab(ada)
  await settle()
  openChatTab(bob)
  await settle()
  leaveChatAt('a1:1', { place: { id: 1, top: 40 } })
  asked = []
  activateTab(compose$.tabs.peek()[0])
  await waitFor(() => expect(timeline$.messages.peek().map(({ id }) => id)).toContain(1))
  await settle()
  expect(timeline$.seeking.peek()).toBe(false)
  // Without pointing at it, as at a search result.
  expect(timeline$.target.peek()).toBe(0)
  // Picking it anew in a message search or the like forgets that.
  expect(placeIn('a1:1')).toEqual({ id: 1, top: 40 })
})

it('comes back with the next start, but not without its account', async () => {
  openChatTab(ada)
  expect(loadPersistedTabs(COMPOSE_TABS_KEY)).toMatchObject([{ kind: 'chat', accountId: 'a1', chatId: 1 }])
  dropChats((key) => key.startsWith('a1:'))
  expect(names()).toEqual([])
  expect(chats$.selected.peek()).toBe('')
})

it('closes the tab of a chat that is left', async () => {
  openChatTab(ada)
  openChatTab(bob)
  const leaving = confirmLeaveChat(ada)
  settleConfirm(true)
  await leaving
  await settle()
  expect(names()).toEqual(['Bob'])
  expect(chatOnScreen()).toBe('a1:2')
})

it('stays in Current with conversation tabs off', () => {
  settings$.conversationTabs.set(false)
  openChatTab(ada)
  expect(names()).toEqual([])
  expect(chatOnScreen()).toBe('a1:1')
})

it('closes a tab in favour of another chat, with nothing in Current', async () => {
  openThreadTab(mail('t1'))
  openChatTab(ada)
  openChats()
  // By way of Current, which is empty.
  compose$.activeTab.set('')
  openChatTab(bob)
  expect(compose$.currentChat.peek()).toBe('')
  await act(() => closeMessageTab('chat-a1:2'))
  expect(tabOnScreen()).toBe('chat-a1:1')
  // Mail has no place there.
  await act(() => closeMessageTab('chat-a1:1'))
  expect(chatOnScreen()).toBe('')
  expect(tabOnScreen()).toBe('')
})

it('stays at the open chat when a mail tab waiting behind the chats is closed', async () => {
  openChatTab(bob)
  openThreadTab(mail('t1'))
  openChats()
  pickChat(ada)
  expect(chatOnScreen()).toBe('a1:1')
  await act(() => closeMessageTab('thread-t1'))
  expect(names()).toEqual(['Bob'])
  expect(chatOnScreen()).toBe('a1:1')
  expect(tabOnScreen()).toBe('')
  // Nor does it come back with mail.
  ui$.chatsOpen.set(false)
  await settle()
  expect(ui$.selectedThread.peek()).toBe('')
})

it('returns to the mail in Current after a tab waiting behind the chats is closed', async () => {
  showPickedThread('t0')
  expect(compose$.conversationThread.peek()).toBe('t0')
  openThreadTab(mail('t1'))
  openChats()
  pickChat(ada)
  await act(() => closeMessageTab('thread-t1'))
  ui$.chatsOpen.set(false)
  await settle()
  expect(ui$.selectedThread.peek()).toBe('t0')
})

it('shows a narrow window the tab that was clicked, and the list otherwise', async () => {
  openThreadTab(mail('t1'))
  openChatTab(bob)
  openChats()
  ui$.mobilePane.set('threads')
  activateTab(compose$.tabs.peek().find((tab) => tab.kind === 'thread')!)
  expect(ui$.mobilePane.peek()).toBe('conversation')
  // Left from its list, with nothing in Current.
  openChats()
  compose$.activeTab.set('')
  ui$.mobilePane.set('threads')
  ui$.chatsOpen.set(false)
  await settle()
  expect(ui$.mobilePane.peek()).toBe('threads')
})
