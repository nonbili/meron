import { afterEach, beforeEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import type { Chat, ChatAccount } from '../../generated/protocol'
import { chatsIn, chatSourceAccount } from '../../lib/chatSources'
import { KANBAN_DROP_REASONS, resolveKanbanMove } from '../../lib/kanbanData'
import { accounts$ } from '../../states/accounts'
import { chats$, chatsUnread } from '../../states/chats'
import { chatOnScreen, closeChat, openChatBeside } from '../../states/chatTabs'
import { compose$ } from '../../states/composeState'
import { getKanbanColumns, kanban$, kanbanBoardColumnKey, markBoardAllRead } from '../../states/kanban'
import { closeMessageTab, openMessageTab, showPickedThread } from '../../states/messageTabs'
import { settings$ } from '../../states/settings'
import { ui$ } from '../../states/ui'
import type { Account, Message } from '../../types'
import { KanbanView } from '../kanban/KanbanView'

const chat = (account_id: string, id: number, title: string, more: Partial<Chat> = {}) =>
  ({ account_id, id, title, kind: 'direct', unread: 0, avatar: '', last_date: 0, joined: true, ...more }) as Chat

const all = { accountId: chatSourceAccount('a1'), folderId: 'all' }
const space = { accountId: chatSourceAccount('a1'), folderId: 'space-7' }
const calls: string[] = []
const marked: unknown[] = []
const previousGo = (window as any).go

beforeEach(() => {
  calls.length = 0
  marked.length = 0
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: unknown) => {
          calls.push(command)
          if (command === 'chat.markRead') marked.push(payload)
          if (command === 'chat.list') return { chats: [chat('a1', 1, 'Grace', { unread: 2 })], folders: [] }
          if (command === 'chat.messages')
            return {
              messages: [
                { id: 32, state: 'sending' },
                { id: 31, state: 'ok' },
              ],
              next: '',
              missing_newest: false,
              chat: null,
            }
          return { threads: [], folders: [], messages: [], next: '', missing_newest: false, chat: null }
        },
      },
    },
  }
  accounts$.set([{ id: 'acc-1', email: 'ada@example.com', provider: 'imap' } as Account])
  chats$.assign({
    accounts: [{ id: 'a1', service: 'matrix', name: 'Ada', avatar: '' } as ChatAccount],
    list: [chat('a1', 1, 'Grace', { unread: 2 }), chat('a1', 2, 'Hike'), chat('a2', 1, 'Elsewhere', { unread: 5 })],
    folders: [{ account_id: 'a1', id: 7, title: 'Trips', chat_ids: [2] }],
    archived: false,
  })
  settings$.kanbanBoards.set([{ id: 'b', name: 'Board', columns: [all, space] }])
})

afterEach(() => {
  cleanup()
  closeChat()
  kanban$.searchQuery.set('')
  settings$.kanbanBoards.set([])
  ;(window as any).go = previousGo
})

it('lists an account or a space, and opens a chat beside the board', async () => {
  const view = render(<KanbanView boardId="b" />)
  const whole = within(view.getByRole('region', { name: 'Matrix · Ada' }))
  // The mark on the avatar tells the service.
  expect(whole.getByRole('heading').textContent).toBe('Ada')
  expect(whole.getByText('Grace')).toBeTruthy()
  expect(whole.getByText('Hike')).toBeTruthy()
  expect(whole.queryByText('Elsewhere')).toBeNull()
  const trips = within(view.getByRole('region', { name: 'Trips' }))
  expect(trips.queryByText('Grace')).toBeNull()
  await act(async () => void fireEvent.click(trips.getByText('Hike')))
  expect(ui$.chatBeside.peek()).toBe(true)
  expect(chats$.selected.peek()).toBe('a1:2')
  // Mail opened from another column takes its place.
  act(() => void showPickedThread('t1'))
  expect(ui$.chatBeside.peek()).toBe(false)
  // The core knows no such mail account.
  expect(calls).not.toContain('mail.threadList')
})

it('narrows with the board search, and goes when hidden', () => {
  const view = render(<KanbanView boardId="b" />)
  const whole = within(view.getByRole('region', { name: 'Matrix · Ada' }))
  act(() => kanban$.searchQuery.set('gra'))
  expect(whole.getByText('Grace')).toBeTruthy()
  expect(whole.queryByText('Hike')).toBeNull()
  fireEvent.click(whole.getByRole('button', { name: 'Remove column' }))
  expect(getKanbanColumns('b')).toEqual([space])
})

it('says its service by the avatar, minimized too', () => {
  settings$.kanbanMinimizedColumns.set({ [kanbanBoardColumnKey('b', all)]: true })
  const view = render(<KanbanView boardId="b" />)
  expect(view.queryByRole('region', { name: 'Matrix · Ada' })).toBeNull()
  const marks = view.getAllByRole('img', { name: 'Matrix' })
  expect(marks.map((mark) => mark.title)).toEqual(['Matrix · Ada', 'Matrix · Ada'])
  settings$.kanbanMinimizedColumns.set({})
})

it('takes no mail', () => {
  const inbox = { accountId: 'acc-1', folderId: 'INBOX' }
  const thread = { account_id: 'acc-1', folder_id: 'INBOX' }
  expect(resolveKanbanMove(inbox, all, thread, [])).toEqual({
    kind: 'blocked',
    reasonKey: KANBAN_DROP_REASONS.chatTarget,
  })
})

it('counts each chat once, however many sources list it', () => {
  const hike = { ...all, folderId: 'chat-1' }
  expect(chatsIn(hike, chats$.list.peek()!, []).map((one) => one.title)).toEqual(['Grace'])
  expect(chatsUnread([all, hike])).toBe(2)
})

it('gives way to a message opened in a tab, and waits behind it', () => {
  act(() => openChatBeside(chats$.list.peek()![0]))
  const open = chatOnScreen()
  expect(open).not.toBe('')
  act(() => openMessageTab({ id: 'm1', account_id: 'acc-1', from_addr: 'ada@example.com' } as Message))
  expect(chatOnScreen()).toBe('')
  act(() => void closeMessageTab('m1'))
  expect(chatOnScreen()).toBe(open)
})

it('is marked read with the rest of the board', async () => {
  await markBoardAllRead('b')
  await waitFor(() => expect(marked).toHaveLength(1))
  expect(JSON.stringify(marked[0])).toContain('31')
  expect(calls).not.toContain('mail.markAllRead')
})

it('is marked read though the archived chats are the ones shown', async () => {
  chats$.assign({ archived: true, list: [] })
  await markBoardAllRead('b')
  await waitFor(() => expect(marked).toHaveLength(1))
})
