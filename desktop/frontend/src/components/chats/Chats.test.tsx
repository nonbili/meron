import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { isMac } from '../../lib/shortcuts'
import { useValue } from '@legendapp/state/react'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import type { Chat, ChatHits, ChatMessage, ChatPage } from '../../generated/protocol'
import {
  addChatAccount,
  chatKey,
  chats$,
  openChats,
  openNotifiedChat,
  signOutOfChat,
  timeline$,
  watchChats,
  openChat,
  openChatSearch,
} from '../../states/chats'
import { closeChat } from '../../states/chatTabs'
import { drafts$, forgetDrafts, keepDraft, SAVE_AFTER_MS } from '../../states/chatDrafts'
import { attached$, detachFromChat, downloads$, fileKey } from '../../states/chatFiles'
import { accounts$ } from '../../states/accounts'
import { moveRailAccount, railAccounts, railItems, railOffersAllChats } from '../../states/rail'
import { settings$ } from '../../states/settings'
import { ui$ } from '../../states/ui'
import type { Account } from '../../types'
import { SideNav } from '../sidenav/SideNav'
import { AccountDialog } from '../dialog/AccountDialog'
import { AppConfirm } from '../dialog/AppConfirm'
import { SettingsDialog } from '../dialog/SettingsDialog'
import { ChatAccountPanel } from './ChatAccountPanel'
import { ChatDialogs } from './ChatDialogs'
import { ChatPane } from './ChatPane'
import { ChatsList } from './ChatsList'

const account = {
  id: 'a1',
  service: 'telegram',
  name: 'Ada',
  unread: 1,
  problem: '',
  signed_out: false,
  muted: false,
  paused: false,
  can_download: true,
  can_join: false,
  can_mute: false,
  can_pin: false,
  can_archive: false,
  can_leave: false,
  can_leave_direct: false,
  can_quote: true,
  trust: '',
  locked: false,
  avatar: '',
  wallpaper: null,
}

const chat = (id: number, title: string, more: Partial<Chat> = {}): Chat => ({
  account_id: 'a1',
  id,
  kind: 'direct',
  title,
  avatar: '',
  unread: 0,
  muted: false,
  mentions_only: false,
  unread_mentions: 0,
  invited: false,
  invited_by: '',
  request: false,
  to_self: false,
  pinned: false,
  archived: false,
  last_date: 1_700_000_000_000,
  last_message: null,
  draft: '',
  can_send: true,
  can_send_files: true,
  can_reply: true,
  can_react: true,
  can_edit: true,
  can_delete: true,
  can_delete_others: false,
  can_delete_for_me: true,
  can_start_threads: false,
  joined: true,
  ...more,
})

const message = (id: number, text: string, more: Partial<ChatMessage> = {}): ChatMessage => ({
  id,
  sender_id: 'u5',
  sender_name: 'Bob',
  sender_avatar: '',
  outgoing: false,
  date: 1_700_000_000_000 + id * 1000,
  edited: false,
  state: 'ok',
  error: '',
  seen: false,
  runs: text ? [{ text, styles: [], url: '', actor: '' }] : [],
  source: '',
  media: [],
  preview: null,
  notice: null,
  unsupported: '',
  forwarded: false,
  forwarded_from: '',
  can_forward: true,
  edit_until: null,
  delete_until: null,
  reply_to: null,
  reactions: [],
  thread: '',
  in_thread: false,
  replies: 0,
  missing_before: false,
  ...more,
})

type Answer = (params: any) => unknown
let answers: Record<string, Answer>
let calls: { command: string; params: any }[]
let events: Record<string, (detail: any) => void>
let stop: (() => void) | undefined

const called = (command: string) => calls.filter((call) => call.command === command).map((call) => call.params)
/** Without its chat, which is taken from the list. */
const page = (messages: ChatMessage[], more: Partial<ChatPage> = {}): Partial<ChatPage> => ({
  messages,
  next: '',
  missing_newest: false,
  ...more,
})

const originalObserver = globalThis.IntersectionObserver

beforeEach(() => {
  // Everything counts as in view.
  globalThis.IntersectionObserver = undefined as unknown as typeof IntersectionObserver
  calls = []
  events = {}
  answers = {
    'chat.accounts': () => ({ services: ['telegram'], accounts: [account] }),
    'chat.list': () => ({ chats: [chat(1, 'Bob', { unread: 1 }), chat(2, 'Garden', { kind: 'group' })] }),
    'chat.messages': () => page([message(11, 'See you there'), message(10, 'Hello')]),
  }
  const w = window as any
  w.runtime = {
    ...w.runtime,
    EventsOn: (name: string, listener: (detail: any) => void) => {
      events[name] = listener
      return () => delete events[name]
    },
  }
  w.go = {
    main: {
      App: {
        Invoke: async (command: string, params: any) => {
          calls.push({ command, params })
          const answer: any = (await answers[command]?.(params)) ?? { ok: true }
          if (command !== 'chat.messages' || 'chat' in answer) return answer
          const { chats } = answers['chat.list']({}) as { chats: Chat[] }
          return { ...answer, chat: chats.find(({ id }) => id === params.chat_id) ?? null }
        },
      },
    },
  }
  document.hasFocus = () => true
})

afterEach(() => {
  globalThis.IntersectionObserver = originalObserver
  stop?.()
  stop = undefined
  cleanup()
  closeChat()
  chats$.set({
    services: [],
    accounts: [],
    list: null,
    folders: [],
    folder: '',
    verifying: '',
    joining: false,
    archived: false,
    requests: false,
    loadError: '',
    selected: '',
    account: '',
    adding: null,
    person: null,
    forwarding: null,
    members: '',
    searching: '',
    searchFocus: 0,
    markingAll: false,
    returning: false,
    leaving: {},
    changes: 0,
    typing: {},
  })
  forgetDrafts('a1')
  attached$.set({ files: {}, reading: {} })
  downloads$.set({})
  ui$.chatsOpen.set(false)
  ui$.setupOpen.set(false)
  accounts$.set([])
  settings$.hiddenSideNavAccounts.set([])
  settings$.sideNavAccountOrder.set([])
  settings$.showAllChatsInSideNav.set(true)
  settings$.showUnreadAccountBadge.set(false)
})

/** The settings of the first account, once it is there. */
function FirstAccountPanel() {
  const first = useValue(chats$.accounts)[0]
  return first ? <ChatAccountPanel account={first} /> : null
}

async function openBob() {
  stop = watchChats()
  const view = render(
    <>
      <ChatsList />
      <ChatPane />
      <AppConfirm />
    </>,
  )
  fireEvent.click(await view.findByRole('button', { name: /Bob/ }))
  await view.findByText('See you there')
  return view
}

const menuOf = (element: HTMLElement) => fireEvent.contextMenu(element.closest('article')!)

const work = { ...account, id: 'a2', service: 'signal', name: 'Ada at work', unread: 2 }
const twoAccounts = () => {
  answers['chat.accounts'] = () => ({ services: ['telegram', 'signal'], accounts: [account, work] })
  answers['chat.list'] = () => ({ chats: [chat(1, 'Bob'), chat(2, 'Garden', { account_id: 'a2' })] })
}
const mailbox = (id: string) => ({ id, email: `${id}@example.com`, display_name: id }) as Account
const order = () => railAccounts().map(({ id }) => id)

it('has one tile for an account, among the mail accounts', async () => {
  accounts$.set([mailbox('m1')])
  settings$.showUnreadAccountBadge.set(true)
  const view = render(<SideNav />)
  expect(view.queryByRole('button', { name: /Telegram/ })).toBeNull()
  stop = watchChats()
  const tile = await view.findByRole('button', { name: 'Ada (Telegram)' })
  expect(view.queryByRole('button', { name: 'Chats' })).toBeNull()
  expect(tile.textContent).toBe('A1')
  expect(tile.parentElement).toBe(view.getByTitle(/^m1 /).parentElement)
  fireEvent.keyDown(tile, { key: 'Enter', code: 'Enter' })
  expect(ui$.chatsOpen.peek()).toBe(true)
  expect(tile.getAttribute('aria-current')).toBe('page')
})

it('reads the chats again once the events of a server come again', async () => {
  const view = await openBob()
  answers['chat.list'] = () => ({ chats: [chat(1, 'Bob'), chat(3, 'Harbour')] })
  answers['chat.messages'] = () => page([message(12, 'Missed meanwhile'), message(11, 'See you there')])
  act(() => events['gateway.streamOpened']({}))
  expect(await view.findByText('Missed meanwhile')).toBeTruthy()
  expect(await view.findByRole('button', { name: /Harbour/ })).toBeTruthy()
})

it('lists the chats of one account, or of all', async () => {
  twoAccounts()
  stop = watchChats()
  const view = render(
    <>
      <SideNav />
      <ChatsList />
    </>,
  )
  fireEvent.click(await view.findByRole('button', { name: 'Ada at work (Signal)' }))
  expect(await view.findByRole('heading', { name: 'Ada at work' })).toBeTruthy()
  const list = view.container.querySelector('section')!
  expect(within(list).queryByText('Bob')).toBeNull()
  answers['chat.search'] = () => ({ hits: [] })
  fireEvent.change(view.getByRole('searchbox'), { target: { value: 'tea' } })
  await waitFor(() => expect(called('chat.search')).toEqual([{ query: 'tea', account_id: 'a2' }]))
  fireEvent.change(view.getByRole('searchbox'), { target: { value: '' } })
  fireEvent.click(within(list).getByText('Garden'))
  expect(chats$.selected.peek()).toBe('a2:2')

  fireEvent.click(view.getByRole('button', { name: 'Chats' }))
  expect(within(list).getByText('Bob')).toBeTruthy()
  expect(chats$.selected.peek()).toBe('a2:2')
  fireEvent.click(view.getByRole('button', { name: 'Ada (Telegram)' }))
  expect(chats$.selected.peek()).toBe('')
})

it('goes to the account of a notification', async () => {
  twoAccounts()
  stop = watchChats()
  await waitFor(() => expect(chats$.accounts.peek()).toHaveLength(2))
  openChats('a1')
  openNotifiedChat('meron-chat#a2#2#7')
  expect(chats$.account.peek()).toBe('a2')
  openChats()
  openNotifiedChat('meron-chat#a1#1#7')
  expect(chats$.account.peek()).toBe('')
})

it('keeps chat accounts where they were put between mail accounts', () => {
  accounts$.set([mailbox('m1'), mailbox('m2'), mailbox('m3')])
  chats$.accounts.set([account, work])
  expect(order()).toEqual(['m1', 'm2', 'm3', 'a1', 'a2'])
  settings$.hiddenSideNavAccounts.set(['m2'])
  moveRailAccount('a1', 'm1')
  expect(order()).toEqual(['a1', 'm1', 'm3', 'a2'])
  expect(called('account.reorder')).toEqual([])
  moveRailAccount('m3', 'a1')
  expect(order()).toEqual(['m3', 'a1', 'm1', 'a2'])
  expect(called('account.reorder')).toEqual([{ accounts: ['m3', 'm2', 'm1'] }])
  settings$.hiddenSideNavAccounts.set([])
  expect(order()).toEqual(['m3', 'a1', 'm2', 'm1', 'a2'])
  // One more of each, and one gone.
  accounts$.set([...accounts$.peek().slice(1), mailbox('m4')])
  expect(order()).toEqual(['a1', 'm2', 'm1', 'a2', 'm4'])
  expect(railItems().map(({ kind }) => kind)).toEqual([
    'unified',
    'chats',
    'chat',
    'account',
    'account',
    'chat',
    'account',
  ])
})

it('leads to the chats of an account without a tile', async () => {
  settings$.hiddenSideNavAccounts.set(['a1'])
  stop = watchChats()
  const view = render(<SideNav />)
  const all = await view.findByRole('button', { name: 'Chats' })
  fireEvent.click(all)
  expect(all.getAttribute('aria-current')).toBe('page')
})

it('keeps the place of a hidden chat account', () => {
  accounts$.set([mailbox('m1'), mailbox('m2')])
  chats$.accounts.set([account, work])
  settings$.sideNavAccountOrder.set(['m1', 'a1', 'm2', 'a2'])
  settings$.hiddenSideNavAccounts.set(['a1'])
  moveRailAccount('a2', 'm2')
  expect(order()).toEqual(['m1', 'a2', 'm2'])
  settings$.hiddenSideNavAccounts.set([])
  expect(order()).toEqual(['m1', 'a2', 'a1', 'm2'])
})

it('signs an account out from its tile', async () => {
  stop = watchChats()
  const view = render(
    <>
      <SideNav />
      <AppConfirm />
    </>,
  )
  fireEvent.contextMenu(await view.findByRole('button', { name: 'Ada (Telegram)' }))
  fireEvent.click(view.getByRole('button', { name: 'Sign out' }))
  answers['chat.accounts'] = () => ({ services: ['telegram'], accounts: [] })
  openChats('a1')
  fireEvent.click(within(await view.findByRole('alertdialog')).getByRole('button', { name: 'Sign out' }))
  await waitFor(() => expect(ui$.chatsOpen.peek()).toBe(false))
  expect(called('chat.signOut')).toEqual([{ account_id: 'a1', anyway: false }])
})

it('opens a chat, marks it read and sends a message', async () => {
  const view = await openBob()
  await waitFor(() => expect(called('chat.markRead')).toEqual([{ account_id: 'a1', message_id: 11 }]))

  const input = view.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement
  fireEvent.change(input, { target: { value: 'On my way' } })
  fireEvent.keyDown(input, { key: 'Enter', shiftKey: true })
  fireEvent.keyDown(input, { key: 'Enter', isComposing: true })
  expect(called('chat.send')).toEqual([])
  fireEvent.keyDown(input, { key: 'Enter' })
  await waitFor(() => expect(input.value).toBe(''))
  expect(called('chat.send')).toEqual([
    { account_id: 'a1', chat_id: 1, text: 'On my way', markup: true, mentions: [], reply_to: 0, files: [] },
  ])
})

it('leaves a chat unread while the window is in the background', async () => {
  document.hasFocus = () => false
  await openBob()
  expect(called('chat.markRead')).toEqual([])
  document.hasFocus = () => true
  fireEvent.focus(window)
  expect(called('chat.markRead')).toHaveLength(1)
})

it('keeps the text of a message that could not be queued', async () => {
  answers['chat.send'] = () => {
    throw new Error('The chat is gone')
  }
  const view = await openBob()
  const input = view.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement
  fireEvent.change(input, { target: { value: 'On my way' } })
  fireEvent.click(view.getByRole('button', { name: 'Send' }))
  await waitFor(() => expect(ui$.toast.peek()).toBe('The chat is gone'))
  expect(input.value).toBe('On my way')
})

it('replies, and edits only its own messages', async () => {
  answers['chat.messages'] = () => page([message(11, 'See you there', { outgoing: true }), message(10, 'Hello')])
  const view = await openBob()
  menuOf(view.getByText('Hello'))
  expect(view.queryByRole('button', { name: 'Edit' })).toBeNull()
  fireEvent.click(view.getByRole('button', { name: 'Reply' }))
  expect(view.getByText('Replying to Bob')).toBeTruthy()
  const input = view.getByRole('textbox', { name: 'Message' })
  fireEvent.change(input, { target: { value: 'Hi' } })
  fireEvent.keyDown(input, { key: 'Enter' })
  await waitFor(() => expect(called('chat.send')[0]?.reply_to).toBe(10))
  await waitFor(() => expect(view.queryByText('Replying to Bob')).toBeNull())

  menuOf(view.getByText('See you there'))
  fireEvent.click(view.getByRole('button', { name: 'Edit' }))
  fireEvent.change(input, { target: { value: 'See you here' } })
  fireEvent.keyDown(input, { key: 'Enter' })
  await waitFor(() =>
    expect(called('chat.edit')).toEqual([
      { account_id: 'a1', message_id: 11, text: 'See you here', markup: false, mentions: [] },
    ]),
  )
})

it('offers to edit a message, or delete it for everyone, only while the service allows it', async () => {
  const own = (id: number, text: string, until: number) =>
    message(id, text, { outgoing: true, edit_until: until, delete_until: until })
  answers['chat.messages'] = () =>
    page([own(11, 'See you there', Date.now() + 60_000), own(10, 'Hello', Date.now() - 1)])
  const view = await openBob()
  menuOf(view.getByText('Hello'))
  expect(view.getByRole('button', { name: 'Reply' })).toBeTruthy()
  expect(view.queryByRole('button', { name: 'Edit' })).toBeNull()
  expect(view.queryByRole('button', { name: 'Delete for everyone' })).toBeNull()
  expect(view.getByRole('button', { name: 'Delete for me' })).toBeTruthy()
  menuOf(view.getByText('See you there'))
  expect(view.getByRole('button', { name: 'Edit' })).toBeTruthy()
  expect(view.getByRole('button', { name: 'Delete for everyone' })).toBeTruthy()
})

it('offers only the deletions a chat has, and asks first', async () => {
  answers['chat.list'] = () => ({ chats: [chat(1, 'Bob', { can_delete_for_me: false })] })
  answers['chat.messages'] = () => page([message(11, 'See you there', { outgoing: true })])
  const view = await openBob()
  menuOf(view.getAllByText('See you there')[0])
  expect(view.queryByRole('button', { name: 'Delete for me' })).toBeNull()
  fireEvent.click(view.getByRole('button', { name: 'Delete for everyone' }))
  const confirmation = await view.findByRole('alertdialog')
  expect(called('chat.delete')).toEqual([])
  fireEvent.click(within(confirmation).getByRole('button', { name: 'Delete for everyone' }))
  await waitFor(() => expect(called('chat.delete')).toEqual([{ account_id: 'a1', message_id: 11, for_everyone: true }]))
})

it('says why a message was not sent, and sends it again', async () => {
  answers['chat.messages'] = () =>
    page([message(11, 'See you there', { outgoing: true, state: 'failed', error: 'not allowed' })])
  const view = await openBob()
  expect(view.getByRole('alert').textContent).toBe('Not sent: not allowed')
  fireEvent.click(view.getByRole('button', { name: 'Try again' }))
  await waitFor(() => expect(called('chat.resend')).toEqual([{ account_id: 'a1', message_id: 11 }]))
})

it('shows what others do as it happens', async () => {
  const view = await openBob()
  act(() => events['chat.typing']({ account_id: 'a1', chat_id: 1, name: 'Bob' }))
  expect(view.getByText('Bob is typing…')).toBeTruthy()
  answers['chat.messages'] = () => page([message(12, 'Running late'), message(11, 'See you there')])
  act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [1] }))
  expect(await view.findByText('Running late')).toBeTruthy()
  expect(view.queryByText('Bob is typing…')).toBeNull()
})

it('gets missing messages from the service when a chat is opened', async () => {
  let fetched = false
  answers['chat.fetch'] = () => {
    fetched = true
    return { ok: true }
  }
  answers['chat.messages'] = () =>
    fetched
      ? page([message(11, 'See you there'), message(10, 'Hello')])
      : page([message(11, 'See you there', { missing_before: true })])
  const view = await openBob()
  expect(await view.findByText('Hello')).toBeTruthy()
  expect(called('chat.fetch')).toEqual([{ account_id: 'a1', chat_id: 1, before: 11 }])
})

it('shows formatting, and links only to places it may open', async () => {
  answers['chat.messages'] = () =>
    page([
      message(11, 'See you there'),
      message(10, '', {
        runs: [
          { text: 'bold', styles: ['bold'], url: '', actor: '' },
          { text: ' at https://example.org ', styles: [], url: '', actor: '' },
          { text: 'click me', styles: ['link'], url: 'javascript:alert(1)', actor: '' },
          { text: 'surprise', styles: ['spoiler'], url: 'https://example.org/hidden', actor: '' },
        ],
      }),
    ])
  const view = await openBob()
  expect(view.getByText('bold').tagName).toBe('STRONG')
  expect(view.getAllByRole('link').map((link) => link.getAttribute('href'))).toEqual(['https://example.org'])
  expect(view.getByText('bold').closest('article')!.textContent).toContain('click me')
  const spoiler = view.getByRole('button', { name: 'Hidden text. Click to show it.' })
  fireEvent.click(view.getByText('surprise'))
  expect(view.getAllByRole('link')).toHaveLength(2)
  expect(spoiler.isConnected).toBe(false)
  expect(view.queryByRole('button', { name: 'Hidden text. Click to show it.' })).toBeNull()
})

it('tells the @names in a Telegram message apart', async () => {
  const run = (text: string, styles: string[] = []) => ({ text, styles, url: '', actor: '' })
  const text = 'ask @ada_l, @bob or ada@example.org, not @ada@example.org or https://t.me/@cleo'
  const runs = [run(text), run(' @code', ['code']), run('@Ada L', ['mention'])]
  answers['chat.messages'] = () => page([message(11, 'See you there'), message(10, '', { runs })])
  const view = await openBob()
  const names = [...view.getByText('@ada_l').closest('article')!.querySelectorAll('.font-medium')]
  expect(names.map((name) => name.textContent)).toEqual(['@ada_l', '@bob', '@Ada L'])
  expect(view.getByText('@ada_l').closest('article')!.textContent).toContain(`${text} @code@Ada L`)
})

it('writes to somebody who was mentioned, or wrote', async () => {
  answers['chat.accounts'] = () => ({ services: ['telegram'], accounts: [{ ...account, can_join: true }] })
  stop = watchChats()
  const garden = chat(2, 'Garden', { kind: 'group' })
  const with9 = chat(9, 'Cleo')
  let chats = [garden]
  answers['chat.list'] = () => ({ chats })
  const runs = [
    { text: '@Cleo', styles: ['mention'], url: '', actor: 'u9' },
    { text: ' see @dora_x', styles: [], url: '', actor: '' },
  ]
  answers['chat.messages'] = () => page([message(10, '', { runs })])
  answers['chat.writeTo'] = ({ actor }) => {
    if (actor !== 'u9') throw new Error('@dora_x is a group or channel, not a person.')
    chats = [garden, with9]
    return { chat_id: 9 }
  }
  const view = render(
    <>
      <ChatsList />
      <ChatPane />
      <ChatDialogs />
    </>,
  )
  fireEvent.click(await view.findByText('Garden'))

  fireEvent.click(await view.findByText('@dora_x'))
  fireEvent.click(view.getByRole('button', { name: 'Send a message' }))
  expect(await view.findByText(/not a person/)).toBeTruthy()
  act(() => chats$.person.set(null))

  // The sender's name says who that is as well.
  fireEvent.click(view.getByRole('button', { name: 'Bob' }))
  expect(chats$.person.peek()?.actor).toBe('u5')
  act(() => chats$.person.set(null))

  fireEvent.click(view.getByText('@Cleo'))
  fireEvent.click(view.getByRole('button', { name: 'Send a message' }))
  await waitFor(() => expect(chats$.selected.peek()).toBe('a1:9'))
  expect(called('chat.writeTo').at(-1)).toEqual({ account_id: 'a1', actor: 'u9' })
  expect(chats$.person.peek()).toBeNull()
})

it('lists who is in a group, and asks again where that is not everybody', async () => {
  answers['chat.accounts'] = () => ({ services: ['telegram'], accounts: [{ ...account, can_join: true }] })
  stop = watchChats()
  const member = (actor: string, name: string, more = {}) => ({
    ...{ actor, name, id: '', handle: '', text: '', avatar: '', is_self: false },
    ...more,
  })
  const few = [member('u1', 'Ada', { is_self: true }), member('u5', 'Bob', { handle: 'bob_b' })]
  let complete = true
  answers['chat.members'] = ({ typed }) => ({ members: typed === 'zoe' ? [member('u8', 'Zoe')] : few, complete })
  answers['chat.list'] = () => ({ chats: [chat(1, 'Bob'), chat(2, 'Garden', { kind: 'group' })] })
  const view = render(
    <>
      <ChatsList />
      <ChatPane />
      <ChatDialogs />
    </>,
  )
  fireEvent.click(await view.findByText('Garden'))
  fireEvent.click(await view.findByTitle('Members'))
  const names = () => view.queryAllByRole('listitem').map((row) => row.textContent)
  await waitFor(() => expect(names().some((name) => name?.includes('bob_b'))).toBe(true))
  expect(called('chat.members')).toEqual([{ account_id: 'a1', chat_id: 2, typed: '', all: true }])
  const search = view.getByRole('searchbox', { name: 'Search members' })
  fireEvent.change(search, { target: { value: 'BOB_' } })
  expect(view.queryByText('Ada (You)')).toBeNull()
  fireEvent.click(view.getByText('bob_b'))
  expect(chats$.person.peek()).toMatchObject({ actor: 'u5', handle: 'bob_b' })
  act(() => chats$.person.set(null))
  expect(called('chat.members')).toHaveLength(1)
  // It is a pane beside the chat, which its button and Escape close.
  expect(view.queryByRole('dialog')).toBeNull()
  expect(view.getByTitle('Members').getAttribute('aria-expanded')).toBe('true')
  fireEvent.keyDown(window, { key: 'Escape' })
  await waitFor(() => expect(!!view.queryByRole('searchbox', { name: 'Search members' })).toBe(false))

  complete = false
  fireEvent.click(view.getByTitle('Members'))
  expect(await view.findByText(/Not everyone/)).toBeTruthy()
  fireEvent.change(view.getByRole('searchbox', { name: 'Search members' }), { target: { value: 'zoe' } })
  expect(await view.findByText('Zoe')).toBeTruthy()

  // Another chat doesn't have it open, and a row's menu opens both.
  fireEvent.click(view.getByRole('button', { name: /^B.*Bob/ }))
  await waitFor(() => expect(chats$.selected.peek()).toBe('a1:1'))
  expect(chats$.members.peek()).toBe('')
  fireEvent.contextMenu(view.getByRole('button', { name: /Garden/ }))
  fireEvent.click(await view.findByRole('button', { name: 'Members' }))
  expect(chats$.selected.peek()).toBe('a1:2')
  expect(await view.findByRole('searchbox', { name: 'Search members' })).toBeTruthy()
})

it('has a menu on the tile of all chats', async () => {
  answers['chat.accounts'] = () => ({ services: ['telegram'], accounts: [{ ...account, can_join: true }, work] })
  answers['chat.list'] = () => ({
    chats: [chat(1, 'Bob', { unread: 1 }), chat(2, 'Garden', { account_id: 'a2', unread: 2 })],
  })
  stop = watchChats()
  const view = render(<SideNav />)
  const tile = await view.findByRole('button', { name: 'Chats' })
  await waitFor(() => expect(chats$.list.peek()).toHaveLength(2))
  fireEvent.contextMenu(tile)
  fireEvent.click(await view.findByText('Mark all as read'))
  await waitFor(() => expect(called('chat.markRead').map(({ account_id }) => account_id)).toEqual(['a1', 'a2']))
  fireEvent.contextMenu(tile)
  fireEvent.click(await view.findByText('New chat'))
  expect(chats$.joining.peek()).toBe(true)
  expect(ui$.chatsOpen.peek()).toBe(true)
  fireEvent.contextMenu(tile)
  expect(await view.findByText('Chat accounts')).toBeTruthy()
  fireEvent.click(view.getByText('Hide from side navigation'))
  expect(!!view.queryByRole('button', { name: 'Chats' })).toBe(false)
  expect(railItems().some(({ kind }) => kind === 'chats')).toBe(false)
  expect(railOffersAllChats()).toBe(true)
})

it('opens and copies a link from its menu', async () => {
  const [opened, copied]: string[][] = [[], []]
  const runtime = (window as any).runtime
  ;(window as any).runtime = {
    ...runtime,
    BrowserOpenURL: (url: string) => opened.push(url),
    ClipboardSetText: async (text: string) => !!copied.push(text),
  }
  answers['chat.messages'] = () =>
    page([message(11, 'See you there'), message(10, 'at https://example.org/garden now')])
  const view = await openBob()
  fireEvent.contextMenu(view.getByRole('link'))
  fireEvent.click(await view.findByText('Open link'))
  expect(opened).toEqual(['https://example.org/garden'])
  fireEvent.contextMenu(view.getByRole('link'))
  // What can be done with the message is there too.
  expect(await view.findByText('Copy text')).toBeTruthy()
  fireEvent.click(view.getByText('Copy link address'))
  await waitFor(() => expect(copied).toEqual(['https://example.org/garden']))
  menuOf(view.getByText('See you there'))
  expect(await view.findByText('Copy text')).toBeTruthy()
  expect(view.queryByText('Open link')).toBeNull()
  ;(window as any).runtime = runtime
})

it('copies a block of code', async () => {
  const copied: string[] = []
  const runtime = (window as any).runtime
  ;(window as any).runtime = { ...runtime, ClipboardSetText: async (text: string) => !!copied.push(text) }
  const code = 'let a = 1\nlet b = 2'
  answers['chat.messages'] = () =>
    page([
      message(11, 'See you there'),
      message(10, '', { runs: [{ text: code, styles: ['pre'], url: '', actor: '' }] }),
    ])
  const view = await openBob()
  fireEvent.click(view.getByRole('button', { name: 'Copy code' }))
  await waitFor(() => expect(copied).toEqual([code]))
  ;(window as any).runtime = runtime
})

it('keeps the message in view when a scroll is told of amid a resize', async () => {
  const resized = new Set<() => void>()
  const original = globalThis.ResizeObserver
  globalThis.ResizeObserver = class {
    constructor(private readonly listener: () => void) {}
    observe() {
      resized.add(this.listener)
    }
    unobserve() {}
    disconnect() {
      resized.delete(this.listener)
    }
  } as unknown as typeof ResizeObserver
  try {
    const view = await openBob()
    const row = (id: number) => view.container.querySelector<HTMLElement>(`[data-message="${id}"]`)!
    const scroller = row(10).closest<HTMLElement>('.overflow-y-auto')!
    let width = 800
    let scrollTop = -300
    // Where each message is with the chat at its end, by the width.
    const places: Record<number, Record<number, number>> = {
      800: { 11: 80, 10: -280 },
      24: { 11: -5000, 10: -9000 },
      400: { 11: 80, 10: -480 },
    }
    Object.defineProperty(scroller, 'clientWidth', { get: () => width })
    Object.defineProperty(scroller, 'scrollTop', { get: () => scrollTop, set: (value) => (scrollTop = value) })
    scroller.getBoundingClientRect = () => ({ top: 0, height: 100 }) as DOMRect
    for (const id of [11, 10]) row(id).getBoundingClientRect = () => ({ top: places[width][id] - scrollTop }) as DOMRect
    const top = () => row(10).getBoundingClientRect().top
    act(() => resized.forEach((listener) => listener()))
    fireEvent.scroll(scroller)
    expect(top()).toBe(20)
    // Squeezed for a moment, which is told of as a scroll first.
    width = 24
    fireEvent.scroll(scroller)
    width = 400
    act(() => resized.forEach((listener) => listener()))
    expect(top()).toBe(20)
  } finally {
    globalThis.ResizeObserver = original
  }
})

it('searches the open chat and goes through what it finds', async () => {
  const hit = (message_id: number) => ({
    account_id: 'a1',
    chat_id: 1,
    message_id,
    chat_title: 'Bob',
    to_self: false,
    sender_name: 'Bob',
    date: 1_700_000_000_000 + message_id * 1000,
    text: 'tea',
  })
  answers['chat.search'] = () => ({ hits: [hit(11), hit(3)], more: false })
  answers['chat.messages'] = ({ before }) =>
    before
      ? page([message(3, 'old tea')])
      : page([message(11, 'See you there'), message(10, 'Hello')], { next: '10:10' })
  const view = await openBob()
  fireEvent.click(view.getByRole('button', { name: 'Search this chat' }))
  const input = view.getByRole('textbox', { name: 'Search this chat' })
  const ringed = (text: string) => !!view.queryByText(text)?.closest('.ring-2')
  fireEvent.change(input, { target: { value: 'tea' } })
  expect(await view.findByText('1/2')).toBeTruthy()
  expect(called('chat.search')).toEqual([{ query: 'tea', account_id: 'a1', chat_id: 1 }])
  await waitFor(() => expect(ringed('See you there')).toBe(true))
  // Further back than what is loaded.
  fireEvent.keyDown(input, { key: 'Enter' })
  expect(view.getByText('2/2')).toBeTruthy()
  await waitFor(() => expect(ringed('old tea')).toBe(true))
  expect(view.getByRole('textbox', { name: 'Search this chat' })).toBe(input)
  fireEvent.click(view.getByRole('button', { name: 'Next match' }))
  expect(view.getByText('1/2')).toBeTruthy()
  fireEvent.keyDown(input, { key: 'Escape' })
  expect(view.queryByRole('textbox', { name: 'Search this chat' })).toBeNull()
})

it('searches anew once the words are cleared, and focuses the search again when asked', async () => {
  answers['chat.search'] = () => ({
    hits: [11, 10].map((message_id) => ({ ...greenhouse, chat_id: 1, message_id })),
    more: false,
  })
  const view = await openBob()
  act(() => void openChatSearch())
  const input = view.getByRole('textbox', { name: 'Search this chat' })
  const type = (value: string) => fireEvent.change(input, { target: { value } })
  type('tea')
  await view.findByText('1/2')
  fireEvent.keyDown(input, { key: 'Enter' })
  expect(view.getByText('2/2')).toBeTruthy()
  type('')
  type('tea')
  expect(await view.findByText('1/2')).toBeTruthy()
  view.getByRole('textbox', { name: 'Message' }).focus()
  act(() => void openChatSearch())
  expect(document.activeElement).toBe(input)
})

it('keeps the newer results when the same chat search finishes out of order', async () => {
  const first = Promise.withResolvers<ChatHits>()
  answers['chat.search'] = () => first.promise
  const view = await openBob()
  act(() => void openChatSearch())
  const search = within(view.getByRole('search'))
  const input = search.getByRole('textbox', { name: 'Search this chat' })
  const type = (value: string) => fireEvent.change(input, { target: { value } })
  type('there')
  await waitFor(() => expect(called('chat.search')).toHaveLength(1))

  answers['chat.search'] = (): ChatHits => ({
    hits: [
      {
        account_id: 'a1',
        chat_id: 1,
        message_id: 11,
        chat_title: 'Bob',
        to_self: false,
        sender_name: 'Bob',
        date: 1_700_000_011_000,
        text: 'See you there',
      },
    ],
    more: false,
  })
  type('')
  type('there')
  await search.findByText('1/1')
  await act(async () => first.resolve({ hits: [], more: false }))
  expect(search.getByRole('status').textContent).toBe('1/1')
})

it('has no search in a chat the user is invited to', async () => {
  answers['chat.list'] = () => ({ chats: [chat(1, 'Bob', { invited: true, invited_by: 'Bob' })] })
  answers['chat.messages'] = () => page([])
  stop = watchChats()
  await waitFor(() => expect(chats$.list.peek()).toBeTruthy())
  const view = render(<ChatPane />)
  await act(() => openChat({ account_id: 'a1', id: 1 }))
  expect(openChatSearch()).toBe(false)
  expect(chats$.searching.peek()).toBe('')
  expect(view.queryByRole('button', { name: 'Search this chat' })).toBeNull()
})

it('says so when the open chat has no such message, or more than it lists', async () => {
  answers['chat.search'] = () => ({ hits: [], more: false })
  const view = await openBob()
  act(() => void openChatSearch())
  const input = view.getByRole('textbox', { name: 'Search this chat' })
  fireEvent.change(input, { target: { value: 'zebra' } })
  expect(await view.findByText('0/0')).toBeTruthy()
  answers['chat.search'] = () => ({ hits: [{ ...greenhouse, chat_id: 1, message_id: 11 }], more: true })
  fireEvent.change(input, { target: { value: 'see' } })
  expect(await view.findByText('1/1+')).toBeTruthy()
})

it('finds messages and opens the chat at one, pages back', async () => {
  answers['chat.search'] = () => ({
    hits: [
      {
        account_id: 'a1',
        chat_id: 2,
        message_id: 3,
        chat_title: 'Garden',
        sender_name: 'Cleo',
        date: 1_700_000_000_000,
        text: 'the greenhouse',
      },
    ],
  })
  answers['chat.messages'] = ({ before }) =>
    before ? page([message(3, 'the greenhouse key')]) : page([message(9, 'newer')], { next: '9:9' })
  stop = watchChats()
  const view = render(
    <>
      <ChatsList />
      <ChatPane />
    </>,
  )
  fireEvent.change(await view.findByRole('searchbox'), { target: { value: 'greenhouse' } })
  fireEvent.click(await view.findByRole('button', { name: /Cleo: the greenhouse/ }))
  expect(await view.findByText('the greenhouse key')).toBeTruthy()
  expect(chats$.selected.peek()).toBe('a1:2')
  await waitFor(() => expect(timeline$.target.peek()).toBe(0))
})

const greenhouse = {
  account_id: 'a1',
  chat_id: 3,
  message_id: 3,
  chat_title: 'Allotment',
  sender_name: 'Cleo',
  date: 1_700_000_000_000,
  text: 'the greenhouse',
}

async function find(view: ReturnType<typeof render>) {
  fireEvent.change(await view.findByRole('searchbox'), { target: { value: 'greenhouse' } })
  return view.findByRole('button', { name: /Cleo: the greenhouse/ })
}

/** The chat is in the archive, so not in the list; and what is new in it is
 *  below the message found. */
it('shows a message found in the archive, and leaves what follows it unread', async () => {
  const scrollIntoView = Element.prototype.scrollIntoView
  Element.prototype.scrollIntoView = function () {
    this.closest('section')!.querySelector('.overflow-y-auto')!.scrollTop = -500
  }
  try {
    answers['chat.search'] = () => ({ hits: [greenhouse] })
    answers['chat.messages'] = () =>
      page([message(9, 'newer'), message(3, 'the greenhouse key')], {
        chat: chat(3, 'Allotment', { unread: 1, archived: true }),
      })
    stop = watchChats()
    const view = render(
      <>
        <ChatsList />
        <ChatPane />
      </>,
    )
    fireEvent.click(await find(view))
    expect(await view.findByText('the greenhouse key')).toBeTruthy()
    expect(view.getByRole('heading', { name: 'Allotment' })).toBeTruthy()
    await waitFor(() => expect(timeline$.seeking.peek()).toBe(false))
    await act(async () => {})
    expect(called('chat.markRead')).toEqual([])
  } finally {
    Element.prototype.scrollIntoView = scrollIntoView
  }
})

it('takes the messages found away with their account', async () => {
  answers['chat.search'] = () => ({ hits: [greenhouse] })
  stop = watchChats()
  const view = render(<ChatsList />)
  await find(view)
  answers['chat.accounts'] = () => ({ services: ['telegram'], accounts: [] })
  act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [] }))
  await waitFor(() => expect(view.queryByText(/the greenhouse/)).toBeNull())
})

it('marks nothing read for a message that is gone, until the user goes on', async () => {
  answers['chat.search'] = () => ({ hits: [greenhouse] })
  answers['chat.messages'] = () => page([message(9, 'newer')], { chat: chat(3, 'Allotment', { unread: 1 }) })
  stop = watchChats()
  const view = render(
    <>
      <ChatsList />
      <ChatPane />
    </>,
  )
  fireEvent.click(await find(view))
  await waitFor(() => expect(ui$.toast.peek()).toBe('That message is no longer here, or too far back.'))
  await waitFor(() => expect(timeline$.loading.peek()).toBe(false))
  expect(called('chat.markRead')).toEqual([])
  fireEvent.pointerDown(view.getByText('newer'))
  expect(called('chat.markRead')).toHaveLength(1)
})

it('shows in the list what was written in a chat and not sent', async () => {
  answers['chat.list'] = () => ({
    chats: [
      chat(1, 'Bob', { draft: 'See you at' }),
      chat(2, 'Ada'),
      chat(3, 'News', { draft: 'old', can_send: false }),
    ],
    folders: [],
  })
  const view = await openBob()
  const row = (title: string) => view.getByTitle(title)
  // Not of the open one, whose composer shows it.
  expect(row('Bob').textContent).not.toContain('See you at')
  expect(row('News').textContent).not.toContain('old')
  fireEvent.change(view.getByRole('textbox', { name: 'Message' }), { target: { value: 'See you at six' } })
  fireEvent.click(row('Ada'))
  await waitFor(() => expect(row('Bob').textContent).toContain('Draft See you at six'))
  // Once it is gone here, the list may still have the old one.
  act(() => drafts$.text['a1:1'].delete())
  expect(row('Bob').textContent).not.toContain('Draft')
})

it('keeps a reply with its draft', async () => {
  const view = await openBob()
  menuOf(view.getByText('Hello'))
  fireEvent.click(view.getByRole('button', { name: 'Reply' }))
  fireEvent.change(view.getByRole('textbox', { name: 'Message' }), { target: { value: 'Hi' } })
  fireEvent.click(view.getByRole('button', { name: /Garden/ }))
  await view.findByRole('heading', { name: 'Garden' })
  expect(view.queryByText('Replying to Bob')).toBeNull()
  fireEvent.click(view.getByTitle('Bob'))
  expect(await view.findByText('Replying to Bob')).toBeTruthy()
  fireEvent.keyDown(view.getByRole('textbox', { name: 'Message' }), { key: 'Enter' })
  await waitFor(() => expect(called('chat.send')[0]?.reply_to).toBe(10))
  await waitFor(() => expect(view.queryByText('Replying to Bob')).toBeNull())
})

it('saves what is being written, and brings it back in a new window', async () => {
  const bob = { text: '@Bob Adams', id: 'u5' }
  const kept = message(10, 'Hello')
  answers['chat.messages'] = () =>
    page([message(11, 'See you there'), kept], { draft: { text: 'Hi @Bob Adams', mentions: [bob], reply_to: kept } })
  const view = await openBob()
  const input = view.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement
  await waitFor(() => expect(input.value).toBe('Hi @Bob Adams'))
  expect(view.getByText('Replying to Bob')).toBeTruthy()
  // Only what is written here is saved.
  await new Promise((done) => setTimeout(done, SAVE_AFTER_MS + 50))
  expect(called('chat.saveDraft')).toEqual([])

  const where = { account_id: 'a1', chat_id: 1, thread: '' }
  fireEvent.change(input, { target: { value: 'Hi @Bob Adams!' } })
  fireEvent.change(input, { target: { value: 'Hi @Bob Adams!!' } })
  await waitFor(() => expect(called('chat.saveDraft').length).toBe(1))
  expect(called('chat.saveDraft')).toEqual([{ ...where, text: 'Hi @Bob Adams!!', reply_to: 10, mentions: [bob] }])

  // The old one still comes with each reading.
  fireEvent.change(input, { target: { value: '' } })
  fireEvent.click(view.getByRole('button', { name: 'Cancel' }))
  window.dispatchEvent(new Event('pagehide'))
  await waitFor(() => expect(called('chat.saveDraft').length).toBe(2))
  expect(called('chat.saveDraft')[1]).toEqual({ ...where, text: '', reply_to: 0, mentions: [] })
  const read = called('chat.messages').length
  events['chat.changed']?.({ account_id: 'a1', chat_ids: [1] })
  await waitFor(() => expect(called('chat.messages').length).toBeGreaterThan(read))
  expect(input.value).toBe('')
})

it('forwards a message to a chat that takes it', async () => {
  answers['chat.list'] = ({ archived }: any) => ({
    chats: archived
      ? [chat(4, 'Old friends')]
      : [chat(1, 'Bob'), chat(2, 'News', { can_send: false }), chat(3, 'Stranger', { request: true })],
  })
  answers['chat.messages'] = () =>
    page([
      message(11, 'See you there', { forwarded: true, forwarded_from: 'Grace' }),
      message(10, 'Mine only', { can_forward: false }),
    ])
  const view = await openBob()
  render(<ChatDialogs />)
  await view.findByText('Forwarded from Grace')
  menuOf(view.getByText('Mine only'))
  expect(view.queryByRole('button', { name: 'Forward' })).toBeNull()
  menuOf(view.getByText('See you there'))
  fireEvent.click(view.getByRole('button', { name: 'Forward' }))
  const list = await view.findByRole('list', { name: 'Forward to' })
  expect(
    within(list)
      .getAllByRole('button')
      .map((button) => button.textContent),
  ).toEqual([expect.stringContaining('Bob'), expect.stringContaining('Old friends')])
  fireEvent.change(view.getByRole('searchbox', { name: 'Search chats' }), { target: { value: 'old' } })

  // What went wrong is said where another can be picked.
  answers['chat.forward'] = () => Promise.reject(new Error('it broke'))
  fireEvent.click(within(list).getByRole('button', { name: /Old friends/ }))
  await view.findByText('it broke')
  delete answers['chat.forward']
  fireEvent.click(within(list).getByRole('button', { name: /Old friends/ }))
  // Counted: an element that is still there would be printed whole, which takes seconds.
  await waitFor(() => expect(view.queryAllByRole('list', { name: 'Forward to' }).length).toBe(0))
  const params = { account_id: 'a1', message_id: 11, to_account_id: 'a1', to_chat_id: 4 }
  expect(called('chat.forward')).toEqual([params, params])
})

it('forgets what a reply was to once that is deleted, and keeps the draft', async () => {
  const view = await openBob()
  menuOf(view.getByText('Hello'))
  fireEvent.click(view.getByRole('button', { name: 'Reply' }))
  fireEvent.change(view.getByRole('textbox', { name: 'Message' }), { target: { value: 'Hi' } })
  view.getByRole('searchbox').focus()
  answers['chat.messages'] = () => page([])
  act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [1] }))
  await waitFor(() => expect(view.queryByText('Replying to Bob')).toBeNull())
  expect(view.queryByText('Hello')).toBeNull()
  expect(document.activeElement).toBe(view.getByRole('searchbox'))
  expect((view.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('Hi')
})

it('keeps a reply picked while another message is being sent', async () => {
  const view = await openBob()
  let sent = () => {}
  answers['chat.send'] = () => new Promise<void>((resolve) => (sent = resolve))
  const input = view.getByRole('textbox', { name: 'Message' })
  fireEvent.change(input, { target: { value: 'Hi' } })
  fireEvent.keyDown(input, { key: 'Enter' })
  menuOf(view.getByText('Hello'))
  fireEvent.click(view.getByRole('button', { name: 'Reply' }))
  await act(async () => sent())
  expect((input as HTMLTextAreaElement).value).toBe('')
  expect(view.getByText('Replying to Bob')).toBeTruthy()
})

it('opens the other chat a quoted message is in', async () => {
  const quote = {
    message_id: 3,
    chat_id: 2,
    sender_name: 'Cleo',
    outgoing: false,
    text: 'the greenhouse',
    kind: '',
    media: null,
  }
  answers['chat.messages'] = ({ chat_id }) =>
    chat_id === 2 ? page([message(3, 'there')]) : page([message(10, 'See you there', { reply_to: quote })])
  const view = await openBob()
  fireEvent.click(view.getByRole('button', { name: /the greenhouse/ }))
  expect(await view.findByText('there')).toBeTruthy()
  expect(chats$.selected.peek()).toBe(chatKey({ account_id: 'a1', id: 2 }))
})

it('forgets a message found once it is deleted', async () => {
  answers['chat.search'] = () => ({ hits: [greenhouse] })
  stop = watchChats()
  const view = render(<ChatsList />)
  await find(view)
  answers['chat.search'] = () => ({ hits: [] })
  act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [3] }))
  await waitFor(() => expect(view.queryByText(/the greenhouse/)).toBeNull(), { timeout: 3000 })
})

it('does not count a chat behind a dialog as read', async () => {
  const dialog = document.createElement('div')
  const elementFromPoint = document.elementFromPoint
  document.elementFromPoint = () => dialog
  try {
    await openBob()
    expect(called('chat.markRead')).toEqual([])
    document.elementFromPoint = () => null
    fireEvent.pointerMove(window)
    expect(called('chat.markRead')).toHaveLength(1)
    fireEvent.pointerMove(window)
    expect(called('chat.markRead')).toHaveLength(1)
  } finally {
    document.elementFromPoint = elementFromPoint
  }
})

it('keeps the messages being read when newer ones arrive', async () => {
  const all = Array.from({ length: 60 }, (_, index) => message(index + 1, `number ${index + 1}`))
  answers['chat.messages'] = ({ before, limit }) => {
    const older = all.filter(({ id }) => !before || id < Number(before)).reverse()
    const shown = older.slice(0, limit)
    return page(shown, { next: older.length > limit ? String(shown.at(-1)!.id) : '' })
  }
  stop = watchChats()
  const view = render(
    <>
      <ChatsList />
      <ChatPane />
    </>,
  )
  fireEvent.click(await view.findByRole('button', { name: /Bob/ }))
  await view.findByText('number 60')
  expect(timeline$.messages.peek().at(-1)!.id).toBe(11)
  const scroller = view.getByText('number 60').closest('.overflow-y-auto')!
  Object.defineProperty(scroller, 'scrollHeight', { value: 5000, configurable: true })
  scroller.scrollTop = -500
  fireEvent.scroll(scroller)
  for (let id = 61; id <= 65; id++) {
    all.push(message(id, `number ${id}`))
    act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [1] }))
    await view.findByText(`number ${id}`)
  }
  expect(view.getByText('number 11')).toBeTruthy()
  // Nor does each bring another page of older ones.
  expect(called('chat.messages').some(({ before }) => before && Number(before) <= 11)).toBe(false)
})

it('sends a message once, even when its chat is left and opened again meanwhile', async () => {
  let accept = (_: unknown) => {}
  answers['chat.send'] = () => new Promise((resolve) => (accept = resolve))
  const view = await openBob()
  const box = () => view.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement
  fireEvent.change(box(), { target: { value: 'On my way' } })
  fireEvent.keyDown(box(), { key: 'Enter' })
  fireEvent.click(view.getByRole('button', { name: /Garden/ }))
  await view.findByRole('heading', { name: 'Garden' })
  expect(box().value).toBe('')
  fireEvent.click(view.getByTitle('Bob'))
  await view.findByRole('heading', { name: 'Bob' })
  fireEvent.keyDown(box(), { key: 'Enter' })
  expect(called('chat.send')).toHaveLength(1)
  expect(box().readOnly).toBe(true)
  await act(async () => accept({ ok: true }))
  await waitFor(() => expect(box().value).toBe(''))
  expect(box().readOnly).toBe(false)
})

it('says so when a chat cannot be read or an edit is refused', async () => {
  answers['chat.messages'] = () => {
    throw new Error('disk trouble')
  }
  stop = watchChats()
  const view = render(
    <>
      <ChatsList />
      <ChatPane />
    </>,
  )
  fireEvent.click(await view.findByRole('button', { name: /Bob/ }))
  expect((await view.findByRole('alert')).textContent).toBe('disk trouble')
  expect(view.queryByText('No messages here yet')).toBeNull()
  act(() => events['chat.refused']({ account_id: 'a1', chat_id: 1, text: 'See you {here}', reason: 'too late' }))
  expect(ui$.toast.peek()).toBe('The message stays as it was: too late. Your edit was: See you {here}')
})

/** The dialog's chat tab, at a service. */
async function pickTelegram(view: ReturnType<typeof render>) {
  fireEvent.click(await view.findByRole('tab', { name: 'Chat' }))
  // Looking at the tab begins nothing.
  expect(called('chat.signIn')).toEqual([])
  fireEvent.click(view.getByRole('button', { name: 'Telegram' }))
}

const signInStep = (kind: string, detail = '', browser = false) => ({ attempt: 'try', kind, detail, browser })

it('signs in with a phone number, a code and a password', async () => {
  answers['chat.signIn'] = ({ input, value }) =>
    ({
      start: signInStep('phone'),
      phone: signInStep('code', 'app'),
      code: value === '12345' ? signInStep('password', 'a pet') : signInStep('code', 'app'),
      password: signInStep('done', 'Ada'),
    })[input as string]
  stop = watchChats()
  const view = render(<AccountDialog />)
  await pickTelegram(view)
  expect(view.queryByRole('button', { name: 'Save Account' })).toBeNull()
  const answer = (label: string, value: string) => {
    fireEvent.change(view.getByLabelText(label), { target: { value } })
    fireEvent.click(view.getByRole('button', { name: 'Next' }))
  }
  await view.findByLabelText('Phone number')
  answer('Phone number', '+1 555 0100')
  await view.findByLabelText('Code')
  answer('Code', '1')
  expect((await view.findByRole('alert')).textContent).toBe('That code isn’t right.')
  answer('Code', '12345')
  await view.findByLabelText('Password')
  expect(view.getByText(/Hint: a pet/)).toBeTruthy()
  expect(view.queryByRole('alert')).toBeNull()
  answer('Password', 'secret')
  await waitFor(() => expect(chats$.adding.peek()).toBeNull())
  expect(ui$.chatsOpen.peek()).toBe(true)
  expect(called('chat.signIn').some(({ input }) => input === 'cancel')).toBe(false)
})

it('signs in to Matrix with a password and a recovery key', async () => {
  answers['chat.signIn'] = ({ input, value }) =>
    ({
      start: signInStep('server'),
      server: value === 'example.org' ? signInStep('username') : signInStep('server'),
      username: signInStep('password', '', true),
      password: signInStep('code', 'recovery'),
      code: value === 'right' ? signInStep('done', 'Ada') : signInStep('code', 'recovery'),
    })[input as string]
  answers['chat.accounts'] = () => ({ services: ['matrix'], accounts: [] })
  await act(() => addChatAccount('matrix'))
  const view = render(<AccountDialog />)
  const enter = async (field: string, value: string) => {
    fireEvent.change(await view.findByLabelText(field), { target: { value } })
    fireEvent.click(view.getByRole('button', { name: 'Next' }))
  }
  await enter('Homeserver or Matrix ID', 'nowhere')
  await view.findByText('There is no Matrix server by that name.')
  await enter('Homeserver or Matrix ID', 'example.org')
  await view.findByLabelText('Username')
  // Only where the server has a page for it.
  expect(view.queryByRole('button', { name: 'Sign in with the browser' })).toBeNull()
  await enter('Username', 'ada')
  expect(await view.findByRole('button', { name: 'Sign in with the browser' })).toBeTruthy()
  await enter('Password', 'secret')
  await enter('Recovery key', 'wrong')
  await view.findByText('That recovery key isn’t right.')
  expect(view.getByRole('button', { name: 'Go on without it' })).toBeTruthy()
  await enter('Recovery key', 'right')
  await waitFor(() => expect(called('chat.signIn').at(-1)).toEqual({ input: 'code', attempt: 'try', value: 'right' }))
})

it('signs in to Matrix on a web page, which may have to be pasted', async () => {
  const opened: string[] = []
  ;(window as any).runtime.BrowserOpenURL = (url: string) => opened.push(url)
  let done = false
  answers['chat.signIn'] = ({ input }) => {
    if (input === 'start') return signInStep('server')
    if (input === 'poll' && done) return signInStep('code', 'recovery')
    return signInStep('browser', 'https://example.org/sso')
  }
  answers['chat.accounts'] = () => ({ services: ['matrix'], accounts: [] })
  await act(() => addChatAccount('matrix'))
  const view = render(<AccountDialog />)
  fireEvent.change(await view.findByLabelText('Homeserver or Matrix ID'), { target: { value: 'example.org' } })
  fireEvent.click(view.getByRole('button', { name: 'Next' }))
  await waitFor(() => expect(opened).toEqual(['https://example.org/sso']))
  fireEvent.change(view.getByLabelText('Address of the last page'), { target: { value: 'nonsense' } })
  fireEvent.click(view.getByRole('button', { name: 'Next' }))
  await view.findByText('That address isn’t from the end of signing in.')
  expect(called('chat.signIn').at(-1)).toEqual({ input: 'callback', attempt: 'try', value: 'nonsense' })
  fireEvent.change(view.getByLabelText('Address of the last page'), { target: { value: '' } })
  done = true
  await view.findByLabelText('Recovery key', {}, { timeout: 3000 })
  expect(opened).toHaveLength(1)
})

it('says it is connecting while a QR code is fetched', async () => {
  let answer = (_: unknown) => {}
  answers['chat.signIn'] = ({ input }) =>
    input === 'qr' ? new Promise((resolve) => (answer = resolve)) : signInStep(input === 'poll' ? 'qr' : 'phone', 'x')
  stop = watchChats()
  const view = render(<AccountDialog />)
  await pickTelegram(view)
  fireEvent.click(await view.findByRole('button', { name: 'Use a QR code' }))
  await view.findByText('Connecting to Telegram…')
  expect(view.queryByLabelText('Phone number')).toBeNull()
  await act(async () => answer(signInStep('qr', 'tg://login?token=x')))
  await view.findByRole('img', { name: 'Use a QR code' })
  expect(view.queryByText('Connecting to Telegram…')).toBeNull()
})

it('asks for another code when one may be sent', async () => {
  answers['chat.signIn'] = ({ input }) => {
    if (input === 'phone') return { ...signInStep('code', 'app'), resend_after: 3 }
    return input === 'resend' ? { ...signInStep('code', 'sms'), resend_after: null } : signInStep('phone')
  }
  stop = watchChats()
  const view = render(<AccountDialog />)
  await pickTelegram(view)
  fireEvent.change(await view.findByLabelText('Phone number'), { target: { value: '+1 555 0100' } })
  fireEvent.click(view.getByRole('button', { name: 'Next' }))
  const waiting = await view.findByRole('button', { name: /^Send another code in \d s$/ })
  expect((waiting as HTMLButtonElement).disabled).toBe(true)
  fireEvent.click(await view.findByRole('button', { name: 'Send another code' }, { timeout: 4500 }))
  await view.findByText('A code was sent to your phone in a text message.')
  // Asked for again, but nothing was wrong.
  expect(view.queryByRole('alert')).toBeNull()
  expect(view.queryByRole('button', { name: /Send another code/ })).toBeNull()
})

it('lets a sign-in that broke off start over', async () => {
  answers['chat.signIn'] = ({ input }) => {
    if (input === 'code') throw new Error('PHONE_CODE_EXPIRED')
    return input === 'phone' ? signInStep('code', 'app') : signInStep('phone')
  }
  stop = watchChats()
  const view = render(<AccountDialog />)
  await pickTelegram(view)
  fireEvent.change(await view.findByLabelText('Phone number'), { target: { value: '+1 555 0100' } })
  expect(view.queryByRole('button', { name: 'Start over' })).toBeNull()
  fireEvent.click(view.getByRole('button', { name: 'Next' }))
  fireEvent.change(await view.findByLabelText('Code'), { target: { value: '12345' } })
  fireEvent.click(view.getByRole('button', { name: 'Next' }))
  fireEvent.click(await view.findByRole('button', { name: 'Start over' }))
  expect(await view.findByLabelText('Phone number')).toBeTruthy()
  expect(called('chat.signIn')).toContainEqual({ input: 'cancel', attempt: 'try' })
})

it('gives an unfinished sign-in up', async () => {
  answers['chat.signIn'] = () => signInStep('qr', 'tg://login?token=x')
  stop = watchChats()
  const view = render(<AccountDialog />)
  await pickTelegram(view)
  await view.findByRole('img', { name: 'Use a QR code' })
  fireEvent.click(view.getByRole('tab', { name: 'Mail' }))
  expect(view.getByRole('button', { name: /IMAP/ })).toBeTruthy()
  await waitFor(() => expect(called('chat.signIn').at(-1)).toEqual({ input: 'cancel', attempt: 'try' }))
  expect(view.queryByRole('img', { name: 'Use a QR code' })).toBeNull()
})

it('asks before removing an account whose service cannot be told', async () => {
  answers['chat.signOut'] = ({ anyway }) => {
    if (!anyway) throw new Error('offline')
    return { ok: true }
  }
  stop = watchChats()
  const view = render(
    <>
      <FirstAccountPanel />
      <AppConfirm />
    </>,
  )
  fireEvent.click(await view.findByRole('button', { name: 'Sign out' }))
  fireEvent.click(within(await view.findByRole('alertdialog')).getByRole('button', { name: 'Sign out' }))
  const remove = await view.findByRole('button', { name: 'Remove anyway' })
  expect(called('chat.signOut')).toEqual([{ account_id: 'a1', anyway: false }])
  fireEvent.click(remove)
  await waitFor(() => expect(called('chat.signOut')).toHaveLength(2))
})

it('opens the chat whose notification was clicked', async () => {
  expect(openNotifiedChat('someone@example.com#INBOX#5')).toBe(false)
  expect(openNotifiedChat('meron-chat#a1#2#7')).toBe(true)
  expect(ui$.chatsOpen.peek()).toBe(true)
  expect(chats$.selected.peek()).toBe('a1:2')
})

it('offers to sign in again to an account that was signed out elsewhere', async () => {
  const ended = { ...account, problem: 'AUTH_KEY_UNREGISTERED', signed_out: true }
  answers['chat.accounts'] = () => ({ services: ['telegram'], accounts: [ended] })
  stop = watchChats()
  const view = render(<FirstAccountPanel />)
  fireEvent.click(await view.findByRole('button', { name: 'Sign in again' }))
  expect(view.queryByText(/AUTH_KEY/)).toBeNull()
  expect(ui$.setupOpen.peek()).toBe(true)
  expect(chats$.adding.peek()).toBe('telegram')
})

it('goes straight to the service when signing in again', async () => {
  answers['chat.signIn'] = () => signInStep('phone')
  stop = watchChats()
  await waitFor(() => expect(chats$.services.peek()).toHaveLength(1))
  addChatAccount('telegram', true)
  const view = render(<AccountDialog />)
  expect(await view.findByRole('heading', { name: 'Sign in again' })).toBeTruthy()
  expect(await view.findByLabelText('Phone number')).toBeTruthy()
  expect(view.queryByRole('tab')).toBeNull()
})

it('has a tab for each kind of account', async () => {
  stop = watchChats()
  ui$.setupMode.set('gmail')
  const view = render(<AccountDialog />)
  const tab = (name: string) => view.getByRole('tab', { name })
  await view.findByRole('tab', { name: 'Chat' })
  expect(tab('Mail').getAttribute('aria-selected')).toBe('true')
  fireEvent.keyDown(tab('Mail'), { key: 'ArrowLeft' })
  expect(tab('RSS').getAttribute('aria-selected')).toBe('true')
  expect(document.activeElement).toBe(tab('RSS'))
  expect(view.queryByRole('button', { name: /IMAP/ })).toBeNull()
  expect(ui$.setupMode.peek()).toBe('rss')
  fireEvent.click(tab('Mail'))
  fireEvent.click(view.getByRole('button', { name: /IMAP/ }))
  fireEvent.click(tab('Chat'))
  expect(view.getByText('Choose a service to sign in to.')).toBeTruthy()
  fireEvent.click(tab('Mail'))
  expect(ui$.setupMode.peek()).toBe('custom')
})

it('mutes an account from its tile or Settings', async () => {
  let muted = false
  answers['chat.accounts'] = () => ({ services: ['telegram'], accounts: [{ ...account, muted }] })
  answers['chat.setAccount'] = (params) => void (muted = params.muted)
  stop = watchChats()
  const view = render(
    <>
      <SideNav />
      <FirstAccountPanel />
    </>,
  )
  const tile = await view.findByRole('button', { name: 'Ada (Telegram)' })
  fireEvent.contextMenu(tile)
  fireEvent.click(view.getByRole('button', { name: 'Mute notifications' }))
  await waitFor(() => expect(tile.title).toContain(' — Muted'))
  fireEvent.click(view.getByRole('switch', { name: 'Mute notifications' }))
  await waitFor(() => expect(tile.title).not.toContain('Muted'))
  expect(called('chat.setAccount')).toEqual([
    { account_id: 'a1', muted: true },
    { account_id: 'a1', muted: false },
  ])
})

it('only reads the chats of a paused account until it is resumed', async () => {
  let paused = true
  const hole = message(11, 'See you there', { missing_before: true, reactions: [{ key: '👍', count: 1, mine: false }] })
  const failed = message(12, 'Too late', { outgoing: true, state: 'failed' })
  const file = message(13, '', { media: [media('photo', 'image/png')] })
  answers['chat.accounts'] = () => ({
    services: ['telegram'],
    accounts: [{ ...account, paused, can_download: !paused, can_quote: !paused }],
  })
  answers['chat.setAccount'] = (params) => void (paused = params.paused)
  answers['chat.download'] = () => ({ file: 'boat.png' })
  answers['chat.messages'] = () => page([file, failed, hole], { missing_newest: true })
  stop = watchChats()
  const view = render(
    <>
      <SideNav />
      <ChatsList />
      <ChatPane />
    </>,
  )
  const tile = await view.findByRole('button', { name: 'Ada (Telegram)' })
  await waitFor(() => expect(tile.title).toContain('Paused'))
  drafts$.text['a1:1'].set('half a')
  keepDraft('a1:1')
  // Pausing cut it short.
  downloads$[fileKey('a1', 13, 0, 'ab')].set({ busy: false, error: 'This account is paused' })
  fireEvent.click(await view.findByRole('button', { name: /Bob/ }))
  await view.findByText('See you there')
  expect(view.getByText('This account is paused')).toBeTruthy()
  expect(view.queryByRole('textbox', { name: 'Message' })).toBeNull()
  expect(view.queryByRole('button', { name: 'Try again' })).toBeNull()
  expect(view.queryByText('Load missing messages')).toBeNull()
  expect(view.getByRole('button', { name: '👍 1' }).hasAttribute('disabled')).toBe(true)
  fireEvent.contextMenu(view.getAllByRole('article')[2])
  expect(view.getByRole('button', { name: 'Copy text' })).toBeTruthy()
  expect(view.queryByRole('group', { name: 'React' })).toBeNull()
  expect(view.queryByRole('button', { name: 'Reply' })).toBeNull()
  // Reading here tells nobody, and nothing is asked of the service.
  window.dispatchEvent(new Event('focus'))
  for (const command of ['chat.markRead', 'chat.fetch', 'chat.download']) expect(called(command)).toEqual([])

  fireEvent.click(view.getByRole('button', { name: 'Resume' }))
  const input = (await view.findByRole('textbox', { name: 'Message' })) as HTMLTextAreaElement
  expect(input.value).toBe('half a')
  expect(called('chat.setAccount')).toEqual([{ account_id: 'a1', paused: false }])
  await waitFor(() => expect(called('chat.fetch').length).toBeGreaterThan(0))
  await waitFor(() => expect(called('chat.markRead').length).toBeGreaterThan(0))
  await waitFor(() => expect(called('chat.download').length).toBeGreaterThan(0))
})

it('closes the verification of an account that is paused elsewhere', async () => {
  answers['chat.verify'] = () => ({ kind: 'waiting', detail: '', emoji: [] })
  stop = watchChats()
  const view = render(<ChatDialogs />)
  await waitFor(() => expect(chats$.accounts.peek().length).toBe(1))
  act(() => chats$.verifying.set('a1'))
  await view.findByRole('dialog')
  answers['chat.accounts'] = () => ({ services: ['telegram'], accounts: [{ ...account, paused: true }] })
  events['chat.changed']({ account_id: 'a1', chat_ids: [] })
  await waitFor(() => expect(view.queryByRole('dialog')).toBeNull())
  expect(chats$.verifying.peek()).toBe('')
})

it('opens the settings of the account they were asked for', async () => {
  const other = { ...account, id: 'a2', name: 'Grace' }
  answers['chat.accounts'] = () => ({ services: ['telegram'], accounts: [account, other] })
  stop = watchChats()
  const view = render(<SideNav />)
  fireEvent.contextMenu(await view.findByRole('button', { name: 'Grace (Telegram)' }))
  fireEvent.click(view.getByRole('button', { name: 'Account settings...' }))
  const settings = render(<SettingsDialog />)
  expect(settings.getByRole('heading', { name: 'Grace' })).toBeTruthy()
  fireEvent.click(settings.getByTitle('Ada (Telegram)'))
  expect(settings.getByRole('heading', { name: 'Ada' })).toBeTruthy()
  ui$.settingsOpen.set(false)
  ui$.accountSettingsId.set('')
})

it('pauses an account from its tile', async () => {
  stop = watchChats()
  const view = render(<SideNav />)
  fireEvent.contextMenu(await view.findByRole('button', { name: 'Ada (Telegram)' }))
  fireEvent.click(view.getByRole('button', { name: 'Pause account' }))
  await waitFor(() => expect(called('chat.setAccount')).toEqual([{ account_id: 'a1', paused: true }]))
})

it('adds an account from Settings in the same dialog', async () => {
  answers['chat.signIn'] = () => signInStep('phone')
  stop = watchChats()
  const view = render(<SettingsDialog />)
  const group = (await view.findByText('Chat accounts')).parentElement!
  fireEvent.click(within(group).getByTitle('Add account'))
  expect(ui$.setupOpen.peek()).toBe(true)
  const dialog = render(<AccountDialog />)
  fireEvent.click(within(dialog.getByRole('dialog', { name: 'Add Account' })).getByRole('button', { name: 'Telegram' }))
  expect(await dialog.findByLabelText('Phone number')).toBeTruthy()
  // Nothing to save here, so no footer: the header closes it.
  expect(dialog.queryByRole('button', { name: 'Cancel' })).toBeNull()
  fireEvent.click(within(dialog.getByRole('dialog', { name: 'Add Account' })).getByRole('button', { name: 'Close' }))
  expect(ui$.setupOpen.peek()).toBe(false)
  expect(chats$.adding.peek()).toBeNull()
})

const media = (kind: string, mime: string, more = {}) => ({
  kind,
  mime,
  name: '',
  size: 2048,
  width: 0,
  height: 0,
  duration_ms: 0,
  id: 'ab',
  spoiler: false,
  file: '',
  ...more,
})

const withMedia = (one: ReturnType<typeof media>) => () =>
  page([message(12, '', { media: [one] }), message(11, 'See you there')])

it('plays a video sticker by itself, without sound, until it is clicked', async () => {
  const sticker = { width: 512, height: 512, file: 'chats/a1/12.ab.webm' }
  answers['chat.messages'] = withMedia(media('sticker', 'video/webm', sticker))
  const view = await openBob()
  const button = await view.findByRole('button', { name: 'Sticker' })
  const video = button.querySelector('video')!
  expect(video.getAttribute('src')).toBe('/media/chats/a1/12.ab.webm')
  expect([video.muted, video.loop, video.controls]).toEqual([true, true, false])
  expect(button.parentElement!.style.width).toBe('160px')
  // What can't be played is a file like others.
  fireEvent.error(video)
  await waitFor(() => expect(view.queryByRole('button', { name: 'Sticker' })).toBeNull())
})

it('offers the file of a sticker that cannot be drawn', async () => {
  const sticker = { name: 'AnimatedSticker.tgs', width: 512, height: 512, file: 'chats/a1/12.ab.tgs' }
  answers['chat.messages'] = withMedia(media('sticker', 'application/x-tgsticker', sticker))
  const observer = globalThis.IntersectionObserver
  globalThis.IntersectionObserver = undefined as unknown as typeof IntersectionObserver
  try {
    // There is no file, nor are there workers here.
    const view = await openBob()
    expect(await view.findByText('AnimatedSticker.tgs')).toBeTruthy()
  } finally {
    globalThis.IntersectionObserver = observer
  }
})

it('offers the file of a sticker that turns out to be no picture', async () => {
  const sticker = { name: 'wave', width: 512, height: 512, file: 'chats/a1/12.ab' }
  answers['chat.messages'] = withMedia(media('sticker', '', sticker))
  const view = await openBob()
  const button = await view.findByRole('button', { name: 'wave' })
  fireEvent.error(button.querySelector('img')!)
  expect(await view.findByText('wave')).toBeTruthy()
})

it('gets pictures by itself, and other files when asked', async () => {
  answers['chat.download'] = () => ({ file: 'chats/a1/12.ab.jpg' })
  answers['chat.messages'] = withMedia(media('photo', 'image/jpeg', { width: 640, height: 320 }))
  const view = await openBob()
  const picture = await view.findByRole('button', { name: 'Photo' })
  expect(picture.querySelector('img')!.getAttribute('src')).toBe('/media/chats/a1/12.ab.jpg')
  expect(called('chat.download')).toEqual([{ account_id: 'a1', message_id: 12, index: 0, id: 'ab' }])
  fireEvent.click(picture)
  expect(document.querySelectorAll('img')).toHaveLength(2)
  fireEvent.keyDown(window, { key: 'Escape' })

  cleanup()
  closeChat()
  answers['chat.messages'] = withMedia(media('file', 'application/pdf', { name: 'plan.pdf' }))
  answers['chat.download'] = () => {
    throw new Error('offline')
  }
  const other = await openBob()
  const file = await other.findByRole('button', { name: /plan\.pdf/ })
  expect(called('chat.download')).toHaveLength(1)
  fireEvent.click(file)
  await other.findByText(/be downloaded/)
  expect(called('mail.openAttachment')).toEqual([])
  answers['chat.download'] = () => ({ file: 'chats/a1/12.cd.pdf' })
  answers['mail.openAttachment'] = () => ({ opened: true })
  fireEvent.click(file)
  await waitFor(() =>
    expect(called('mail.openAttachment')).toEqual([{ key: 'chats/a1/12.cd.pdf', filename: 'plan.pdf' }]),
  )
})

const setAgent = (value: string) => Object.defineProperty(navigator, 'userAgent', { configurable: true, value })

describe('a sent file that gets another address once confirmed', () => {
  const show = async (mime: string) => {
    const sent = (id: string, more: Partial<ChatMessage> = {}) => {
      const file = media('voice', mime, { id, name: 'v', file: `chats/a1/12.${id}` })
      answers['chat.messages'] = () =>
        page([message(12, '', { outgoing: true, media: [file], ...more }), message(11, 'See you there')])
    }
    sent('local', { state: 'pending' })
    const view = await openBob()
    const change = async (id: string, more?: Partial<ChatMessage>) => {
      const before = called('chat.messages').length
      sent(id, more)
      act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [1] }))
      await waitFor(() => expect(called('chat.messages').length).toBeGreaterThan(before))
      await act(async () => {})
    }
    return { view, change }
  }
  /** Stands in for playback, which there is none of in a test. */
  const playing = (player: HTMLMediaElement, at: number) => {
    let plays = 0
    Object.defineProperty(player, 'paused', { configurable: true, value: false })
    Object.defineProperty(player, 'currentTime', { configurable: true, writable: true, value: at })
    player.play = async () => void plays++
    return () => plays
  }
  const address = (player: Element) => player.getAttribute('src')

  it('plays on, and moves to the new address when the old one fails', async () => {
    const { view, change } = await show('audio/mp4')
    const player = view.container.querySelector('audio')!
    const plays = playing(player, 1.5)
    await change('confirmed')
    expect(view.container.querySelector('audio')).toBe(player)
    expect(address(player)).toBe('/media/chats/a1/12.local')

    fireEvent.error(player)
    expect(address(player)).toBe('/media/chats/a1/12.confirmed')
    player.currentTime = 0
    fireEvent.loadedMetadata(player)
    expect(player.currentTime).toBe(1.5)
    expect(plays()).toBe(1)
  })

  it('takes the new address at once when it was not played', async () => {
    const { view, change } = await show('audio/mp4')
    await change('confirmed')
    await waitFor(() => expect(address(view.container.querySelector('audio')!)).toBe('/media/chats/a1/12.confirmed'))
  })

  describe('that the player cannot load', () => {
    const fetched = globalThis.fetch
    const { location } = window
    let asked: { url: string; signal: AbortSignal }[] = []
    const servedFrom = (protocol: string) =>
      Object.defineProperty(window, 'location', { configurable: true, value: { ...location, protocol } })

    beforeEach(() => {
      asked = []
      servedFrom('wails:')
      setAgent('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)')
      globalThis.fetch = (async (url: string, { signal }: { signal: AbortSignal }) => {
        asked.push({ url, signal })
        return new Response('sound', { headers: { 'Content-Type': 'audio/mp4' } })
      }) as unknown as typeof fetch
    })
    afterEach(() => {
      globalThis.fetch = fetched
      Object.defineProperty(window, 'location', { configurable: true, value: location })
      Reflect.deleteProperty(navigator, 'userAgent')
    })

    it('is read instead, once', async () => {
      const { view, change } = await show('audio/mp4')
      const player = view.container.querySelector('audio')!
      expect(player.getAttribute('preload')).toBe('auto')
      fireEvent.error(player)
      await waitFor(() => expect(address(player)).toStartWith('blob:'))
      const read = address(player)
      fireEvent.error(player)
      await act(async () => {})
      expect(address(player)).toBe(read)
      expect(asked.map(({ url }) => url)).toEqual(['/media/chats/a1/12.local'])

      await change('confirmed')
      await waitFor(() => expect(address(player)).toBe('/media/chats/a1/12.confirmed'))
      fireEvent.error(player)
      await waitFor(() => expect(address(player)).toStartWith('blob:'))
      expect(asked.map(({ url }) => url)).toEqual(['/media/chats/a1/12.local', '/media/chats/a1/12.confirmed'])
    })

    it('is no longer read once the player is gone', async () => {
      const { view } = await show('audio/mp4')
      fireEvent.error(view.container.querySelector('audio')!)
      expect(asked[0].signal.aborted).toBe(false)
      view.unmount()
      expect(asked[0].signal.aborted).toBe(true)
    })

    it('is not read again elsewhere', async () => {
      servedFrom('http:')
      const { view } = await show('audio/mp4')
      const player = view.container.querySelector('audio')!
      expect(player.getAttribute('preload')).toBe('metadata')
      fireEvent.error(player)
      await act(async () => {})
      expect(asked).toEqual([])
    })
  })

  it('keeps a video playing, too', async () => {
    const { view, change } = await show('video/mp4')
    fireEvent.click(view.container.querySelector('button:has(.lucide-play)')!)
    const player = view.container.querySelector('video')!
    playing(player, 1.5)
    await change('confirmed')
    expect(view.container.querySelector('video')).toBe(player)
    expect(address(player)).toBe('/media/chats/a1/12.local')
  })

  it('leaves a video paused that was taken back to its start', async () => {
    const { view, change } = await show('video/mp4')
    fireEvent.click(view.container.querySelector('button:has(.lucide-play)')!)
    const player = view.container.querySelector('video')!
    playing(player, 0)
    Object.defineProperty(player, 'paused', { configurable: true, value: true })
    Object.defineProperty(player, 'played', { configurable: true, value: { length: 1 } })
    await change('confirmed')
    expect(address(player)).toBe('/media/chats/a1/12.local')
  })

  it('stops for the file an edit brings, not for new words', async () => {
    const { view, change } = await show('audio/mp4')
    const player = view.container.querySelector('audio')!
    playing(player, 1.5)
    await change('confirmed')
    await change('confirmed', { edited: true })
    expect(view.container.querySelector('audio')).toBe(player)
    await change('other', { edited: true })
    const other = view.container.querySelector('audio')!
    expect(other).not.toBe(player)
    expect(address(other)).toBe('/media/chats/a1/12.other')
  })
})

it('keeps the sound an edit brought when the one before it comes late', async () => {
  const come: Record<string, (file: string) => void> = {}
  answers['chat.download'] = ({ id }) => new Promise((resolve) => (come[id] = (file) => resolve({ file })))
  const show = (id: string, edited: boolean) => {
    const voice = media('voice', 'audio/mp4', { id, name: 'v.m4a' })
    answers['chat.messages'] = () => page([message(12, '', { edited, media: [voice] }), message(11, 'See you there')])
  }
  show('one', false)
  const view = await openBob()
  fireEvent.click(await view.findByRole('button', { name: /v\.m4a/ }))
  await waitFor(() => expect(come.one).toBeTruthy())
  show('two', true)
  act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [1] }))
  await waitFor(() => {
    fireEvent.click(view.getByRole('button', { name: /v\.m4a/ }))
    expect(come.two).toBeTruthy()
  })
  await act(async () => come.two('chats/a1/12.two'))
  const player = view.container.querySelector('audio')!
  await act(async () => come.one('chats/a1/12.one'))
  expect(view.container.querySelector('audio')).toBe(player)
  expect(player.getAttribute('src')).toBe('/media/chats/a1/12.two')

  // Its file went when it was replaced.
  show('one', true)
  act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [1] }))
  await view.findByRole('button', { name: /v\.m4a/ })
  expect(view.container.querySelector('audio')).toBeNull()
})

it('shows what a link leads to, with its picture', async () => {
  const opened: string[] = []
  const runtime = (window as any).runtime
  ;(window as any).runtime = { ...runtime, BrowserOpenURL: (url: string) => opened.push(url) }
  const picture = media('photo', 'image/jpeg', { width: 640, height: 320 })
  const preview = { url: 'https://example.org/garden', site: '', title: 'Garden', description: 'Roses', picture }
  answers['chat.download'] = () => ({ file: 'chats/a1/11.ab.jpg' })
  answers['chat.messages'] = () => page([message(11, 'See you there', { preview })])
  const view = await openBob()
  const card = await view.findByRole('link', { name: /Garden/ })
  expect(card.textContent).toBe('example.orgGardenRoses')
  await waitFor(() => expect(view.container.querySelector('img[src$="11.ab.jpg"]')).toBeTruthy())
  expect(called('chat.download')).toEqual([{ account_id: 'a1', message_id: 11, index: 0, id: 'ab' }])

  // A sender can give any name, so it doesn't replace where the link leads.
  answers['chat.messages'] = () => page([message(11, 'See you there', { preview: { ...preview, site: 'My Bank' } })])
  act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [1] }))
  await waitFor(() => expect(view.getByRole('link').textContent).toBe('example.org · My BankGardenRoses'))

  answers['chat.messages'] = () =>
    page([message(11, 'See you there', { preview: { ...preview, url: 'file:///etc/passwd' } })])
  act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [1] }))
  await waitFor(() => expect(view.queryByRole('link')).toBeNull())
  ;(window as any).runtime = runtime
})

it('shows pictures of chats, and of those who write in a group', async () => {
  const avatar = 'chats/a1/picture.ab.jpg'
  const sender_avatar = 'chats/a1/picture.cd.jpg'
  const shown = (element: Element) => [...element.querySelectorAll('img')].map((img) => img.getAttribute('src'))
  const group = chat(1, 'Bob', { kind: 'group', avatar })
  answers['chat.list'] = () => ({ chats: [group], folders: [] })
  answers['chat.messages'] = () =>
    page([message(12, 'two', { sender_avatar }), message(11, 'See you there', { sender_avatar })])
  const view = await openBob()
  await view.findByText('two')
  // In the list and above the messages, and once for what one person said.
  expect(shown(view.container).filter((src) => src === `/media/${avatar}`)).toHaveLength(2)
  expect(shown(view.container).filter((src) => src === `/media/${sender_avatar}`)).toHaveLength(1)
})

it('shows a covered picture only when asked', async () => {
  answers['chat.download'] = () => ({ file: 'chats/a1/12.ab.jpg' })
  answers['chat.messages'] = withMedia(media('photo', 'image/jpeg', { spoiler: true }))
  const view = await openBob()
  const cover = await view.findByRole('button', { name: /Hidden/ })
  expect(called('chat.download')).toEqual([])
  fireEvent.click(cover)
  expect((await view.findByRole('button', { name: 'Photo' })).querySelector('img')).toBeTruthy()
})

it('shows the new file when an edit replaces one', async () => {
  answers['chat.download'] = () => ({ file: 'chats/a1/12.ab.jpg' })
  answers['chat.messages'] = withMedia(media('photo', 'image/jpeg'))
  const view = await openBob()
  await view.findByRole('button', { name: 'Photo' })
  answers['chat.download'] = () => ({ file: 'chats/a1/12.cd.jpg' })
  answers['chat.messages'] = withMedia(media('photo', 'image/jpeg', { id: 'cd' }))
  act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [1] }))
  await waitFor(() => expect(view.container.querySelector('img[src$="12.cd.jpg"]')).toBeTruthy())
})

it('lets go of what was attached when the account is removed', async () => {
  const file = { key: 'outgoing/one.txt', name: 'one.txt', mime: 'text/plain', size: 5, digest: 'one' }
  answers['system.pickFiles'] = () => ({ files: [file] })
  answers['chat.signOut'] = () => ({ ok: true })
  const view = await openBob()
  fireEvent.click(view.getByRole('button', { name: 'Attach files' }))
  await view.findByText('one.txt')
  await act(() => signOutOfChat('a1', false))
  expect(attached$.files['a1:1'].peek()).toBeUndefined()
  expect(called('composer.releaseFiles')).toEqual([{ keys: ['outgoing/one.txt'] }])
})

it('leaves attachments to a service Meron cannot get them from', async () => {
  answers['chat.accounts'] = () => ({ services: [], accounts: [{ ...account, can_download: false }] })
  answers['chat.messages'] = withMedia(media('photo', 'image/jpeg'))
  const view = await openBob()
  const photo = await view.findByRole('button', { name: /Photo/ })
  expect((photo as HTMLButtonElement).disabled).toBe(true)
  expect(photo.title).toContain('Open it in Telegram')
  expect(called('chat.download')).toEqual([])
})

it('sends files, with or without words', async () => {
  const staged = (name: string) => ({ key: `outgoing/${name}`, name, mime: 'text/plain', size: 5, digest: name })
  answers['system.pickFiles'] = () => ({ files: [staged('one.txt'), staged('two.txt')] })
  const view = await openBob()
  const send = view.getByRole('button', { name: 'Send' }) as HTMLButtonElement
  expect(send.disabled).toBe(true)
  fireEvent.click(view.getByRole('button', { name: 'Attach files' }))
  await view.findByText('two.txt')
  act(() => detachFromChat('a1:1', attached$.files['a1:1'].peek()![0].id))
  expect(view.queryByText('one.txt')).toBeNull()
  expect(called('composer.releaseFiles')).toEqual([{ keys: ['outgoing/one.txt'] }])

  answers['chat.send'] = () => {
    throw new Error('disk full')
  }
  fireEvent.click(send)
  await waitFor(() => expect(called('chat.send')).toHaveLength(1))
  await waitFor(() => expect(send.disabled).toBe(false))
  view.getByText('two.txt')
  answers['chat.send'] = () => ({ ok: true })
  fireEvent.click(send)
  await waitFor(() => expect(view.queryByText('two.txt')).toBeNull())
  expect(called('chat.send')[1]).toEqual({
    account_id: 'a1',
    chat_id: 1,
    text: '',
    markup: true,
    mentions: [],
    reply_to: 0,
    files: [{ key: 'outgoing/two.txt', name: 'two.txt', mime: 'text/plain', width: 0, height: 0 }],
  })
})

describe('voice messages', () => {
  const globals = globalThis as Record<string, unknown>
  const fetched = globalThis.fetch
  let refused = false
  let stopped = 0
  let supported: string[] = []
  let broken: string[] = []

  class Recorder {
    static isTypeSupported = (type: string) => supported.includes(type)
    state = 'inactive'
    mimeType: string
    constructor(_: unknown, { mimeType }: { mimeType: string }) {
      this.mimeType = mimeType
    }
    ondataavailable?: (event: { data: Blob }) => void
    onstop?: () => void
    start() {
      if (broken.includes(this.mimeType)) throw new DOMException('no', 'NotSupportedError')
      this.state = 'recording'
    }
    stop() {
      this.state = 'inactive'
      queueMicrotask(() => {
        this.ondataavailable?.({ data: new Blob(['hello']) })
        this.onstop?.()
      })
    }
  }

  beforeEach(() => {
    refused = false
    stopped = 0
    supported = ['audio/mp4;codecs=opus']
    broken = []
    globals.MediaRecorder = Recorder
    Object.defineProperty(navigator, 'mediaDevices', {
      configurable: true,
      value: {
        getUserMedia: async () => {
          if (refused) throw new DOMException('no', 'NotAllowedError')
          return { getTracks: () => [{ stop: () => stopped++ }] }
        },
      },
    })
    globals.fetch = async () =>
      new Response(JSON.stringify({ key: 'outgoing/v.m4a', name: 'v.m4a', mime: 'video/mp4', size: 5, digest: 'v' }))
  })
  afterEach(() => {
    delete globals.MediaRecorder
    Reflect.deleteProperty(navigator, 'mediaDevices')
    globals.fetch = fetched
  })

  const record = async () => {
    const view = await openBob()
    fireEvent.click(view.getByRole('button', { name: 'Record voice message' }))
    await view.findByRole('group', { name: 'Recording' })
    return view
  }

  it('records and sends one', async () => {
    const view = await record()
    fireEvent.click(view.getByRole('button', { name: 'Send' }))
    await waitFor(() => expect(called('chat.send')).toHaveLength(1))
    const [file] = called('chat.send')[0]!.files as Record<string, unknown>[]
    expect(file).toMatchObject({ key: 'outgoing/v.m4a', mime: 'audio/mp4', voice: true })
    expect(typeof file.duration_ms).toBe('number')
    expect(stopped).toBe(1)
    await view.findByRole('button', { name: 'Record voice message' })
    expect(attached$.files['a1:1'].peek() ?? []).toEqual([])
  })

  it('records as something else when what is said to be supported is refused', async () => {
    supported = ['audio/ogg;codecs=opus', 'audio/webm;codecs=opus']
    broken = ['audio/ogg;codecs=opus']
    const view = await record()
    fireEvent.click(view.getByRole('button', { name: 'Send' }))
    await waitFor(() => expect(called('chat.send')).toHaveLength(1))
    expect(called('chat.send')[0]!.files).toMatchObject([{ mime: 'audio/webm', voice: true }])
  })

  it('does not record as AAC where that comes out empty', async () => {
    supported = ['audio/mp4;codecs=mp4a.40.2', 'audio/mp4', 'audio/webm;codecs=opus']
    try {
      for (const [value, mime] of [
        [
          'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15',
          'audio/webm',
        ],
        ['Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)', 'audio/mp4'],
      ]) {
        setAgent(value)
        const { recordVoice } = await import('../../lib/voiceRecorder')
        const { file } = await (await recordVoice(() => {})).stop()
        expect(file.type).toBe(mime)
      }
    } finally {
      Reflect.deleteProperty(navigator, 'userAgent')
    }
  })

  it('keeps one that could not be sent', async () => {
    answers['chat.send'] = () => {
      throw new Error('disk full')
    }
    const view = await record()
    fireEvent.click(view.getByRole('button', { name: 'Send' }))
    await view.findByText('v.m4a')
  })

  it('sends one while a message is being changed, which goes on', async () => {
    answers['chat.messages'] = () => page([message(11, 'See you there', { outgoing: true })])
    const view = await record()
    menuOf(view.getByText('See you there'))
    fireEvent.click(view.getByRole('button', { name: 'Edit' }))
    fireEvent.click(view.getByRole('button', { name: 'Send' }))
    await waitFor(() => expect(called('chat.send')).toHaveLength(1))
    expect(called('chat.send')[0].reply_to).toBe(0)
    await waitFor(() => expect(drafts$.sending['a1:1'].peek()).toBeFalsy())
    view.getByRole('button', { name: 'Save changes' })
    expect((view.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('See you there')
  })

  it('ends when nothing may be sent any more', async () => {
    const view = await record()
    answers['chat.list'] = () => ({ chats: [chat(1, 'Bob', { can_send: false })] })
    act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [1] }))
    await waitFor(() => expect(stopped).toBe(1))
    await waitFor(() => expect(attached$.files['a1:1'].peek()).toHaveLength(1))
    expect(view.queryByRole('group', { name: 'Recording' })).toBeNull()
    expect(called('chat.send')).toEqual([])
  })

  it('drops one', async () => {
    const view = await record()
    fireEvent.click(view.getByRole('button', { name: 'Discard recording' }))
    await waitFor(() => expect(stopped).toBe(1))
    expect(view.queryByRole('group', { name: 'Recording' })).toBeNull()
    expect(called('chat.send')).toEqual([])
    expect(attached$.files['a1:1'].peek() ?? []).toEqual([])
  })

  it('does not send one when the chat is left', async () => {
    const view = await record()
    view.unmount()
    await waitFor(() => expect(attached$.files['a1:1'].peek()).toHaveLength(1))
    expect(called('chat.send')).toEqual([])
    expect(stopped).toBe(1)
  })

  it('says when it may not use the microphone', async () => {
    refused = true
    const view = await openBob()
    fireEvent.click(view.getByRole('button', { name: 'Record voice message' }))
    await waitFor(() => expect(JSON.stringify(ui$.peek())).toContain('Allow Meron to use the microphone'))
    view.getByRole('button', { name: 'Record voice message' })
  })
})

it('puts an emoji where the caret is', async () => {
  const view = await openBob()
  const input = view.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement
  fireEvent.change(input, { target: { value: 'hi Bob' } })
  input.setSelectionRange(2, 2)
  fireEvent.click(view.getByRole('button', { name: 'Emoji' }))
  fireEvent.change(await view.findByRole('textbox', { name: 'Search emoji' }), { target: { value: 'rowing' } })
  fireEvent.click(await view.findByRole('button', { name: 'Emoji 🚣' }))
  await waitFor(() => expect(input.value).toBe('hi🚣 Bob'))
  fireEvent.keyDown(input, { key: 'Enter' })
  await waitFor(() => expect(called('chat.send')[0]?.text).toBe('hi🚣 Bob'))
})

it('keeps the emoji open for another', async () => {
  const view = await openBob()
  const input = view.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement
  fireEvent.click(view.getByRole('button', { name: 'Emoji' }))
  fireEvent.change(await view.findByRole('textbox', { name: 'Search emoji' }), { target: { value: 'rowing' } })
  const boat = await view.findByRole('button', { name: 'Emoji 🚣' })
  fireEvent.click(boat, { detail: 1 })
  await waitFor(() => expect(input.value).toBe('🚣'))
  await new Promise((resolve) => requestAnimationFrame(resolve))
  // What is typed next looks for another.
  expect(document.activeElement?.getAttribute('aria-label')).toBe('Search emoji')
  boat.focus()
  fireEvent.click(boat, { detail: 0 })
  await waitFor(() => expect(input.value).toBe('🚣🚣'))
  // From the keyboard, the same can be put in again.
  expect(document.activeElement).toBe(boat)
  fireEvent.keyDown(boat, { key: 'Escape' })
  await waitFor(() => expect(view.queryAllByRole('textbox', { name: 'Search emoji' }).length).toBe(0))
  expect(document.activeElement).toBe(input)
})

it('goes through the menu of the composer with the keyboard', async () => {
  const view = await openBob()
  const more = view.getByRole('button', { name: 'Text formatting' })
  // Which is a click without a press.
  fireEvent.click(more, { detail: 0 })
  const bold = await view.findByRole('button', { name: /Bold/ })
  expect(document.activeElement).toBe(bold)
  fireEvent.keyDown(bold, { key: 'ArrowDown' })
  expect(document.activeElement).toBe(view.getByRole('button', { name: /Italic/ }))
  fireEvent.keyDown(document.activeElement!, { key: 'Escape' })
  await waitFor(() => expect(view.queryByRole('button', { name: /Bold/ })).toBeNull())
  expect(document.activeElement).toBe(more)
})

it('offers no files where they may not be sent', async () => {
  answers['chat.list'] = () => ({ chats: [chat(1, 'Bob', { can_send_files: false })] })
  const view = await openBob()
  await view.findByRole('button', { name: 'Text formatting' })
  expect(view.queryByRole('button', { name: 'Attach files' })).toBeNull()
})

it('asks what to do about an invitation', async () => {
  const invited = chat(3, 'Club', { kind: 'group', invited: true, invited_by: 'Carol', last_date: 0 })
  let list = [invited, chat(1, 'Bob')]
  answers['chat.list'] = () => ({ chats: list, folders: [] })
  answers['chat.messages'] = () => page([])
  stop = watchChats()
  const view = render(
    <>
      <ChatsList />
      <ChatPane />
    </>,
  )
  fireEvent.click(await view.findByRole('button', { name: /^Requests/ }))
  // Marked, since the account's badge counts it.
  fireEvent.click(await view.findByRole('button', { name: /Club.*Invited by Carol.*1 unread/ }))
  expect(await view.findByText('Carol invited you to this chat.')).toBeTruthy()
  expect(view.queryByRole('textbox', { name: 'Message' })).toBeNull()
  list = [{ ...invited, invited: false }, chat(1, 'Bob')]
  fireEvent.click(view.getByRole('button', { name: 'Join' }))
  expect(await view.findByRole('textbox', { name: 'Message' })).toBeTruthy()
  expect(called('chat.answerInvitation')).toEqual([{ account_id: 'a1', chat_id: 3, accept: true }])

  list = [invited, chat(1, 'Bob')]
  events['chat.changed']?.({ account_id: 'a1', chat_ids: [3] })
  fireEvent.click(await view.findByRole('button', { name: 'Decline' }))
  list = [chat(1, 'Bob')]
  await waitFor(() => expect(chats$.selected.peek()).toBe(''))
  expect(view.queryByText('Club')).toBeNull()
})

it('lists the chats that wait for an answer apart', async () => {
  const club = chat(3, 'Club', { kind: 'group', invited: true, invited_by: 'Carol', last_date: 0 })
  const eve = chat(4, 'Eve', { request: true, unread: 2 })
  const mal = chat(5, 'Mal', { request: true, unread: 7, muted: true })
  const bob = chat(1, 'Bob', { pinned: true })
  let list = [bob, eve, mal, club]
  answers['chat.list'] = () => ({ chats: list, folders: [] })
  stop = watchChats()
  const view = render(<ChatsList />)
  const row = await view.findByRole('button', { name: /^Requests/ })
  expect(row.textContent).toBe('RequestsEve, Mal, Club3')
  expect(view.getAllByRole('listitem')[0].contains(row)).toBe(true)
  expect(view.getAllByRole('listitem')).toHaveLength(2)

  // A search finds them by name.
  const search = view.getByLabelText('Search chats and messages')
  fireEvent.change(search, { target: { value: 'clu' } })
  expect(view.getByRole('button', { name: /^Club|Invited by Carol/ })).toBeTruthy()
  expect(view.queryByRole('button', { name: /^Requests/ })).toBeNull()
  fireEvent.change(search, { target: { value: '' } })

  fireEvent.click(view.getByRole('button', { name: /^Requests/ }))
  expect(view.getByRole('heading', { name: 'Requests' })).toBeTruthy()
  expect(view.getAllByRole('listitem')).toHaveLength(3)
  expect(view.queryByRole('button', { name: /Bob/ })).toBeNull()
  fireEvent.click(view.getByRole('button', { name: 'Back' }))
  expect(view.getByRole('button', { name: /Bob/ })).toBeTruthy()

  // With all answered it goes back by itself, and stays there for a later one.
  fireEvent.click(view.getByRole('button', { name: /^Requests/ }))
  list = [bob]
  act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [3, 4, 5] }))
  expect(await view.findByRole('button', { name: /Bob/ })).toBeTruthy()
  list = [bob, club]
  act(() => events['chat.changed']({ account_id: 'a1', chat_ids: [3] }))
  expect(await view.findByRole('button', { name: /^Requests/ })).toBeTruthy()
  expect(view.getByRole('button', { name: /Bob/ })).toBeTruthy()
})

it('shows the chats of another account, not its requests', async () => {
  twoAccounts()
  const waiting = (id: number, account_id: string) =>
    chat(id, 'Club', { account_id, kind: 'group', invited: true, invited_by: 'Carol' })
  const chats = [chat(1, 'Bob'), chat(2, 'Garden', { account_id: 'a2' }), waiting(3, 'a1'), waiting(4, 'a2')]
  answers['chat.list'] = () => ({ chats, folders: [] })
  stop = watchChats()
  const view = render(<ChatsList />)
  await waitFor(() => expect(chats$.accounts.peek()).toHaveLength(2))
  act(() => openChats('a1'))
  fireEvent.click(await view.findByRole('button', { name: /^Requests/ }))
  expect(view.queryByRole('button', { name: /Bob/ })).toBeNull()
  act(() => openChats('a2'))
  expect(view.getByRole('button', { name: /Garden/ })).toBeTruthy()
})

it('asks what to do about a stranger', async () => {
  const stranger = chat(3, 'Eve', { request: true, can_send: false, can_react: false })
  let list = [stranger, chat(1, 'Bob')]
  answers['chat.list'] = () => ({ chats: list, folders: [] })
  answers['chat.messages'] = () => page([message(1, 'hi')], { chat: list[0] })
  stop = watchChats()
  const view = render(
    <>
      <ChatsList />
      <ChatPane />
      <AppConfirm />
    </>,
  )
  fireEvent.click(await view.findByRole('button', { name: /^Requests/ }))
  fireEvent.click(await view.findByRole('button', { name: /Eve.*Message request/ }))
  expect(await view.findByText(/^Eve wants to write to you/)).toBeTruthy()
  expect(await view.findByText('hi')).toBeTruthy()
  expect(view.queryByRole('textbox', { name: 'Message' })).toBeNull()

  fireEvent.click(view.getByRole('button', { name: 'Block' }))
  fireEvent.click(within(await view.findByRole('alertdialog')).getByRole('button', { name: 'Cancel' }))
  await waitFor(() => expect(view.getByRole('button', { name: 'Accept' }).hasAttribute('disabled')).toBe(false))
  expect(called('chat.answerInvitation')).toEqual([])

  list = [chat(3, 'Eve'), chat(1, 'Bob')]
  fireEvent.click(view.getByRole('button', { name: 'Accept' }))
  expect(await view.findByRole('textbox', { name: 'Message' })).toBeTruthy()
  const params = { account_id: 'a1', chat_id: 3 }
  expect(called('chat.answerInvitation')).toEqual([{ ...params, accept: true, block: false }])

  list = [stranger, chat(1, 'Bob')]
  events['chat.changed']?.({ account_id: 'a1', chat_ids: [3] })
  fireEvent.click(await view.findByRole('button', { name: 'Block' }))
  list = [chat(1, 'Bob')]
  fireEvent.click(within(await view.findByRole('alertdialog')).getByRole('button', { name: 'Block' }))
  await waitFor(() => expect(chats$.selected.peek()).toBe(''))
  expect(called('chat.answerInvitation')[1]).toEqual({ ...params, accept: false, block: true })
})

it('calls the chat with oneself what its service does', async () => {
  answers['chat.accounts'] = () => ({ services: ['signal'], accounts: [{ ...account, service: 'signal' }] })
  const avatar = 'chats/a1/me.jpg'
  answers['chat.list'] = () => ({
    chats: [
      chat(3, 'Ada', {
        to_self: true,
        avatar,
        last_message: { text: 'Buy seeds', kind: '', outgoing: true, state: 'ok', sender_name: '' },
      }),
      chat(1, 'Bob', { avatar }),
    ],
    folders: [],
  })
  stop = watchChats()
  const view = render(<ChatsList />)
  // Not with one's own picture.
  const own = await view.findByRole('button', { name: /Note to Self/ })
  expect(own.querySelector('img')).toBeNull()
  expect(own.textContent).toContain('Buy seeds')
  expect(own.textContent).not.toContain('You')
  expect(view.getByRole('button', { name: /Bob/ }).querySelector('img')).toBeTruthy()
  expect(view.queryByRole('button', { name: /Ada/ })).toBeNull()
})

it('joins a chat by its address', async () => {
  answers['chat.accounts'] = () => ({ services: ['matrix'], accounts: [{ ...account, can_join: true }] })
  answers['chat.join'] = ({ address }) => {
    if (address === 'nonsense') throw new Error('No such room')
    return { chat_id: 2 }
  }
  stop = watchChats()
  const view = render(
    <>
      <ChatsList />
      <ChatDialogs />
    </>,
  )
  fireEvent.click(await view.findByRole('button', { name: 'New chat' }))
  const field = view.getByLabelText('Address or link')
  fireEvent.change(field, { target: { value: 'nonsense' } })
  fireEvent.click(view.getByRole('button', { name: 'Continue' }))
  expect((await view.findByRole('alert')).textContent).toContain('No such room')
  fireEvent.change(field, { target: { value: '#garden:example.org' } })
  fireEvent.click(view.getByRole('button', { name: 'Continue' }))
  await waitFor(() => expect(chats$.selected.peek()).toBe('a1:2'))
  expect(view.queryByRole('dialog')).toBeNull()
})

it('mutes, pins, archives and leaves chats, where the service has that', async () => {
  const offers = { can_mute: true, can_pin: true, can_archive: true, can_leave: true }
  const quiet = { ...account, id: 'a2', service: 'signal', name: 'Ada too' }
  answers['chat.accounts'] = () => ({ services: ['telegram'], accounts: [{ ...account, ...offers }, quiet] })
  let garden = chat(2, 'Garden', { kind: 'group', pinned: true })
  let list = [garden, chat(1, 'Bob'), chat(3, 'Cleo', { account_id: 'a2' })]
  answers['chat.list'] = () => ({ chats: list })
  stop = watchChats()
  const view = render(
    <>
      <ChatsList />
      <ChatPane />
      <AppConfirm />
    </>,
  )
  const menu = async (row: RegExp, item: string) => {
    fireEvent.contextMenu(await view.findByRole('button', { name: row }))
    fireEvent.click(await view.findByRole('button', { name: item }))
  }
  await waitFor(() => expect(chats$.accounts.peek().length).toBe(2))
  await menu(/Garden/, 'Mute')
  expect(called('chat.set').at(-1)).toEqual({ account_id: 'a1', chat_id: 2, muted: true })
  await menu(/Garden/, 'Unpin')
  expect(called('chat.set').at(-1)).toEqual({ account_id: 'a1', chat_id: 2, pinned: false })
  await menu(/Garden/, 'Archive')
  expect(called('chat.set').at(-1)).toEqual({ account_id: 'a1', chat_id: 2, archived: true })
  // One with a person can't be left there.
  fireEvent.contextMenu(view.getByRole('button', { name: /Bob/ }))
  expect(view.queryByRole('button', { name: 'Leave' })).toBeNull()
  fireEvent.keyDown(window, { key: 'Escape' })
  // Nor can anything be done here.
  fireEvent.contextMenu(view.getByRole('button', { name: /Cleo/ }))
  expect(view.queryByRole('button', { name: 'Mute' })).toBeNull()

  fireEvent.click(view.getByRole('button', { name: /Garden/ }))
  fireEvent.click(await view.findByRole('button', { name: 'More' }))
  fireEvent.click(await view.findByRole('button', { name: 'Leave' }))
  const dialog = await view.findByRole('alertdialog')
  expect(dialog.textContent).toContain('Leave “Garden”?')
  list = list.slice(1)
  fireEvent.click(within(dialog).getByRole('button', { name: 'Leave' }))
  await waitFor(() => expect(chats$.selected.peek()).toBe(''))
  expect(called('chat.leave')).toEqual([{ account_id: 'a1', chat_id: 2 }])
  await waitFor(() => expect(view.queryByText('Garden')).toBeNull())
})

it('formats what is written and mentions people', async () => {
  answers['chat.list'] = () => ({ chats: [chat(2, 'Garden', { kind: 'group' })] })
  const ada = { id: 'u7', name: 'Ada L', handle: '', text: '@Ada L' }
  const adam = { id: '', name: 'Adam', handle: 'adam', text: '@adam' }
  answers['chat.members'] = ({ typed }) => ({ members: typed === 'zoe' ? [] : [adam, ada] })
  const mine = message(11, 'big day', {
    outgoing: true,
    runs: [
      { text: 'big', styles: ['bold'], url: '', actor: '' },
      { text: ' day', styles: [], url: '', actor: '' },
    ],
    source: '**big** day',
  })
  answers['chat.messages'] = () => ({ ...page([mine]), chat: chat(2, 'Garden', { kind: 'group' }) })
  stop = watchChats()
  const view = render(
    <>
      <ChatsList />
      <ChatPane />
    </>,
  )
  fireEvent.click(await view.findByRole('button', { name: /Garden/ }))
  const input = (await view.findByRole('textbox', { name: 'Message' })) as HTMLTextAreaElement
  const type = (value: string) => fireEvent.change(input, { target: { value, selectionStart: value.length } })

  type('hi @ad')
  expect(await view.findAllByRole('option')).toHaveLength(2)
  expect(called('chat.members').at(-1)).toEqual({ account_id: 'a1', chat_id: 2, typed: 'ad' })
  fireEvent.keyDown(input, { key: 'ArrowDown' })
  fireEvent.keyDown(input, { key: 'Enter' })
  await waitFor(() => expect(input.value).toBe('hi @Ada L '))
  expect(view.queryByRole('listbox')).toBeNull()
  expect(called('chat.send')).toEqual([])

  input.setSelectionRange(0, 2)
  fireEvent.keyDown(input, { key: 'b', ctrlKey: !isMac, metaKey: isMac })
  await waitFor(() => expect(input.value).toBe('**hi** @Ada L '))
  input.setSelectionRange(2, 4)
  fireEvent.click(view.getByRole('button', { name: 'Text formatting' }))
  fireEvent.click(await view.findByRole('button', { name: /Italic/ }))
  await waitFor(() => expect(input.value).toBe('**_hi_** @Ada L '))
  fireEvent.keyDown(input, { key: 'Enter' })
  await waitFor(() => expect(called('chat.send')).toHaveLength(1))
  expect(called('chat.send')[0]).toMatchObject({
    text: '**_hi_** @Ada L ',
    markup: true,
    mentions: [{ text: '@Ada L', id: 'u7' }],
  })
  await waitFor(() => expect(input.value).toBe(''))

  // A username says it all.
  type('@')
  fireEvent.click((await view.findAllByRole('option'))[0])
  await waitFor(() => expect(input.value).toBe('@adam '))
  // What is typed right after it stays in order.
  type('@')
  fireEvent.click((await view.findAllByRole('option'))[0])
  type('@adam hey')
  await new Promise((resolve) => requestAnimationFrame(resolve))
  expect(input.selectionStart).toBe('@adam hey'.length)
  type('@zoe')
  await waitFor(() => expect(called('chat.members').at(-1).typed).toBe('zoe'))
  expect(view.queryByRole('listbox')).toBeNull()

  // Taken out again, a name means nobody.
  type('@a')
  fireEvent.click((await view.findAllByRole('option'))[1])
  await waitFor(() => expect(input.value).toBe('@Ada L '))
  type('')
  type('I met @Ada L')
  fireEvent.keyDown(input, { key: 'Enter' })
  await waitFor(() => expect(called('chat.send')).toHaveLength(2))
  expect(called('chat.send')[1].mentions).toEqual([])
  await waitFor(() => expect(input.value).toBe(''))

  // With the caret elsewhere, Enter sends.
  type('hi @a')
  await view.findAllByRole('option')
  input.setSelectionRange(1, 1)
  fireEvent.select(input)
  expect(view.queryByRole('listbox')).toBeNull()

  // A message is changed with its marks.
  fireEvent.contextMenu(view.getByText('big'))
  fireEvent.click(await view.findByRole('button', { name: 'Edit' }))
  await waitFor(() => expect(input.value).toBe('**big** day'))
  type('**big** night')
  fireEvent.keyDown(input, { key: 'Enter' })
  await waitFor(() => expect(called('chat.edit')).toHaveLength(1))
  expect(called('chat.edit')[0]).toEqual({
    account_id: 'a1',
    message_id: 11,
    text: '**big** night',
    markup: true,
    mentions: [],
  })
})

it('tells others while something is being written', async () => {
  const view = await openBob()
  const input = view.getByRole('textbox', { name: 'Message' })
  const type = (value: string) => fireEvent.change(input, { target: { value } })
  const told = () => called('chat.typing').map(({ typing }) => typing)
  type('O')
  type('On')
  expect(called('chat.typing')).toEqual([{ account_id: 'a1', chat_id: 1, typing: true }])
  type('')
  expect(told()).toEqual([true, false])
  type('On my way')
  fireEvent.keyDown(input, { key: 'Enter' })
  await waitFor(() => expect(called('chat.send')).toHaveLength(1))
  expect(told()).toEqual([true, false, true, false])
  type('And')
  view.unmount()
  expect(told()).toEqual([true, false, true, false, true, false])
})

it('narrows the list to a space', async () => {
  const chats = [chat(1, 'Bob'), chat(2, 'Garden', { kind: 'group' })]
  const folder = (id: number, title: string, chat_ids: number[]) => ({ account_id: 'a1', id, title, chat_ids })
  let folders = [folder(1, 'Allotments', [2, 9]), folder(2, 'Elsewhere', [9])]
  answers['chat.list'] = () => ({ chats, folders })
  stop = watchChats()
  const view = render(<ChatsList />)
  fireEvent.click(await view.findByRole('button', { name: 'Allotments' }))
  expect(view.queryByText('Bob')).toBeNull()
  expect(view.getByText('Garden')).toBeTruthy()
  // Nothing of it is here.
  expect(view.queryByText('Elsewhere')).toBeNull()
  folders = []
  events['chat.changed']?.({ account_id: 'a1', chat_ids: [2] })
  expect(await view.findByText('Bob')).toBeTruthy()
})

it('shows a thread alone, and goes back', async () => {
  const garden = chat(1, 'Bob', { unread: 1, can_start_threads: true })
  answers['chat.list'] = () => ({ chats: [garden] })
  const root = message(10, 'Who waters?', { thread: '$r', replies: 1 })
  const reply = message(11, 'See you there', { thread: '$r', in_thread: true })
  answers['chat.messages'] = ({ thread }) => page(thread ? [reply, root] : [message(12, 'Rain'), reply, root])
  const view = await openBob()
  await waitFor(() => expect(called('chat.markRead')).toHaveLength(1))
  const box = () => view.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement
  fireEvent.change(box(), { target: { value: 'for all' } })
  expect(view.getByRole('button', { name: 'In a thread' })).toBeTruthy()
  fireEvent.click(view.getByRole('button', { name: '1 reply' }))
  await waitFor(() => expect(view.queryByText('Rain')).toBeNull())
  await waitFor(() => expect(called('chat.fetch').at(-1)).toEqual({ account_id: 'a1', chat_id: 1, thread: '$r' }))
  expect(view.queryByRole('button', { name: '1 reply' })).toBeNull()
  expect(box().value).toBe('')
  fireEvent.change(box(), { target: { value: 'I do' } })
  fireEvent.keyDown(box(), { key: 'Enter' })
  await waitFor(() => expect(called('chat.send')[0]).toMatchObject({ text: 'I do', thread: '$r' }))
  // It isn't all there is to read.
  expect(called('chat.markRead')).toHaveLength(1)
  const pane = view.getByRole('region', { name: 'Bob' })
  fireEvent.click(within(pane).getByRole('button', { name: 'Back' }))
  expect(await view.findByText('Rain')).toBeTruthy()
  expect(box().value).toBe('for all')
  menuOf(view.getByText('Rain'))
  expect(view.queryByText('Reply in thread')).toBeNull()
})

it('tells mentions apart where only they count', async () => {
  const quiet = { kind: 'group', mentions_only: true, unread: 2 } as const
  answers['chat.list'] = () => ({
    chats: [chat(1, 'Quiet', quiet), chat(2, 'Called', { ...quiet, unread_mentions: 1 })],
  })
  stop = watchChats()
  const view = render(<ChatsList />)
  const badge = async (name: RegExp) => within(await view.findByRole('button', { name })).getByLabelText('2 unread')
  expect((await badge(/Quiet/)).className).toContain('bg-secondary')
  expect((await badge(/Called/)).className).toContain('bg-accent-badge')
  expect(view.getAllByLabelText('Mentions you')).toHaveLength(1)
  expect(view.getAllByLabelText('Notifies about mentions only')).toHaveLength(2)
})

it('compares emoji to have the device trusted', async () => {
  answers['chat.accounts'] = () => ({
    services: ['matrix'],
    accounts: [{ ...account, service: 'matrix', trust: 'unverified' }],
  })
  const emoji = [{ symbol: '🐶', name: 'Dog' }]
  const steps: Record<string, unknown> = {
    start: { kind: 'waiting', detail: '', emoji: [] },
    poll: { kind: 'compare', detail: '', emoji },
    same: { kind: 'confirming', detail: '', emoji: [] },
    key: { kind: 'wrong_key', detail: '', emoji: [] },
    cancel: { kind: 'cancelled', detail: '', emoji: [] },
  }
  answers['chat.verify'] = ({ input }) => steps[input]
  stop = watchChats()
  const view = render(
    <>
      <FirstAccountPanel />
      <ChatDialogs />
    </>,
  )
  fireEvent.click(await view.findByRole('button', { name: 'Verify this device' }))
  fireEvent.change(view.getByLabelText('Recovery key'), { target: { value: 'wrong' } })
  fireEvent.click(view.getByRole('button', { name: 'Use recovery key' }))
  expect(await view.findByRole('alert')).toBeTruthy()
  fireEvent.click(view.getByRole('button', { name: 'Compare emoji' }))
  expect(await view.findByText('Dog', {}, { timeout: 3000 })).toBeTruthy()
  steps.poll = { kind: 'done', detail: '', emoji: [] }
  fireEvent.click(view.getByRole('button', { name: 'They match' }))
  await view.findByText('Now confirm on the other device.')
  expect(await view.findByText(/This device is verified/, {}, { timeout: 3000 })).toBeTruthy()
  fireEvent.click(within(view.getByRole('dialog')).getAllByRole('button', { name: 'Close' })[1])
  expect(view.queryByRole('dialog')).toBeNull()
  // It ended by itself.
  expect(called('chat.verify').some(({ input }) => input === 'cancel')).toBe(false)

  fireEvent.click(view.getByRole('button', { name: 'Verify this device' }))
  fireEvent.click(view.getByRole('button', { name: 'Compare emoji' }))
  await view.findByText(/Waiting for the other device/)
  fireEvent.click(view.getByRole('button', { name: 'Close' }))
  await waitFor(() => expect(called('chat.verify').at(-1)).toMatchObject({ input: 'cancel' }))
})

it('takes the recovery key of a device that has nothing to compare', async () => {
  answers['chat.accounts'] = () => ({
    services: ['matrix'],
    accounts: [{ ...account, service: 'matrix', trust: 'verified', locked: true }],
  })
  answers['chat.verify'] = () => ({ kind: 'done', detail: '', emoji: [] })
  stop = watchChats()
  const view = render(
    <>
      <FirstAccountPanel />
      <ChatDialogs />
    </>,
  )
  fireEvent.click(await view.findByRole('button', { name: 'Unlock older messages' }))
  expect(view.queryByRole('button', { name: 'Compare emoji' })).toBeNull()
  fireEvent.change(view.getByLabelText('Recovery key'), { target: { value: 'a key' } })
  fireEvent.click(view.getByRole('button', { name: 'Use recovery key' }))
  await view.findByText(/This device is verified/)
  expect(called('chat.verify').at(-1)).toMatchObject({ input: 'key', value: 'a key' })
})

it('turns down a device that asks to compare', async () => {
  answers['chat.accounts'] = () => ({ services: ['matrix'], accounts: [{ ...account, trust: 'asked' }] })
  answers['chat.verify'] = () => ({ kind: 'idle', detail: '', emoji: [] })
  stop = watchChats()
  const view = render(
    <>
      <ChatsList />
      <ChatDialogs />
    </>,
  )
  fireEvent.click(await view.findByRole('button', { name: 'Compare emoji' }))
  fireEvent.click(view.getByRole('button', { name: 'Decline' }))
  await waitFor(() => expect(view.queryByRole('dialog')).toBeNull())
  expect(called('chat.verify')).toEqual([{ account_id: 'a1', input: 'cancel', value: '' }])
})

it('gives the chats of an account a background of their own', async () => {
  let wallpaper: unknown = null
  answers['chat.accounts'] = () => ({ services: ['telegram'], accounts: [{ ...account, wallpaper }] })
  answers['chat.setAccount'] = (params) => void (wallpaper = params.wallpaper)
  stop = watchChats()
  const view = render(
    <>
      <FirstAccountPanel />
      <ChatPane />
    </>,
  )
  await act(() => openChat({ account_id: 'a1', id: 1 }))
  const pane = await view.findByRole('region', { name: 'Bob' })
  expect(pane.className).toContain('wallpaper-preset-plain')
  fireEvent.click(await view.findByRole('button', { name: 'Change' }))
  const dialog = within(await view.findByRole('dialog', { name: 'Chat Wallpaper - Ada' }))
  fireEvent.click(dialog.getByRole('button', { name: 'Classic Grid' }))
  await waitFor(() => expect(pane.className).toContain('wallpaper-preset-grid'))
  expect(called('chat.setAccount')).toEqual([{ account_id: 'a1', wallpaper: { kind: 'preset', presetId: 'grid' } }])
})
