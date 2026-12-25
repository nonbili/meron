import { afterEach, beforeEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import type { Chat, ChatAccount } from '../../generated/protocol'
import { chatSourceAccount, mixChats } from '../../lib/chatSources'
import { viewAccountId } from '../../lib/customViews'
import { accounts$ } from '../../states/accounts'
import { chats$ } from '../../states/chats'
import { closeChat } from '../../states/chatTabs'
import { mail$ } from '../../states/mail'
import { settings$ } from '../../states/settings'
import { ui$ } from '../../states/ui'
import type { Account, Message } from '../../types'
import { ThreadList } from './ThreadList'

const chat = (id: number, title: string, seconds: number, unread = 0) =>
  ({ account_id: 'a1', id, title, kind: 'direct', unread, avatar: '', last_date: seconds * 1000 }) as Chat
const thread = (id: string, date: number) =>
  ({
    id,
    thread_id: id,
    account_id: 'acc-1',
    folder_id: 'INBOX',
    from_name: id,
    from_addr: 'grace@example.com',
    to: '',
    subject: id,
    preview: '',
    date,
    unread: false,
  }) as Message

const previousGo = (window as any).go
beforeEach(() => {
  ;(window as any).go = { main: { App: { Invoke: async () => ({ messages: [], next: '', chat: null }) } } }
  accounts$.set([{ id: 'acc-1', email: 'ada@example.com', provider: 'imap' } as Account])
  chats$.assign({
    accounts: [{ id: 'a1', service: 'matrix', name: 'Ada', avatar: '' } as ChatAccount],
    list: [chat(1, 'Hike', 200, 1), chat(2, 'Book club', 50), chat(3, 'Not picked', 300)],
    archived: false,
  })
  const accountId = chatSourceAccount('a1')
  const folders = [
    { accountId: 'acc-1', folderId: 'INBOX' },
    { accountId, folderId: 'chat-1' },
    { accountId, folderId: 'chat-2' },
  ]
  settings$.customViews.set([{ id: 'v', name: 'Mixed', folders }])
  ui$.assign({ selectedAccount: viewAccountId('v'), selectedFolder: 'inbox', filterMode: 'all', query: '' })
  mail$.assign({ threads: [thread('Newer mail', 300), thread('Older mail', 100)], threadsCursor: '' })
})
afterEach(() => {
  cleanup()
  closeChat()
  settings$.customViews.set([])
  mail$.threads.set([])
  ui$.assign({ selectedAccount: '', filterMode: 'all' })
  ;(window as any).go = previousGo
})

const order = (text: string) =>
  ['Newer mail', 'Older mail', 'Hike', 'Book club', 'Not picked']
    .filter((title) => text.includes(title))
    .sort((a, b) => text.indexOf(a) - text.indexOf(b))

it('lists the chats of a smart folder among its mail', async () => {
  const view = render(<ThreadList />)
  expect(order(view.container.textContent!)).toEqual(['Newer mail', 'Hike', 'Older mail', 'Book club'])
  await act(async () => void fireEvent.click(view.getByText('Hike')))
  expect(ui$.chatBeside.peek()).toBe(true)
  await act(async () => ui$.filterMode.set('unread'))
  expect(view.queryByText('Book club')).toBeNull()
  expect(view.getByText('Hike')).toBeTruthy()
})

it('has chats older than the mail that is here wait for the rest', () => {
  const mail = [{ date: 300 }, { date: 100 }]
  const chats = [chat(1, 'a', 50), chat(2, 'b', 200)]
  expect(mixChats(mail, chats, true)).toEqual([mail[0], chats[1], mail[1]])
  expect(mixChats(mail, chats, false)).toEqual([mail[0], chats[1], mail[1], chats[0]])
})
