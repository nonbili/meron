import { afterEach, beforeEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import type { Correspondent } from '../../generated/protocol'
import { viewAccountId } from '../../lib/customViews'
import { accounts$ } from '../../states/accounts'
import { compose$ } from '../../states/composeState'
import { loadThreads, mail$ } from '../../states/mail'
import {
  closePerson,
  countPeopleUnread,
  loadPeopleView,
  loadPersonMessages,
  openPerson,
  people$,
  person$,
  personPaneShown,
  startPersonOver,
} from '../../states/people'
import { activateConversationTab } from '../../states/messageTabs'
import { settings$ } from '../../states/settings'
import { runToastUndo, settleConfirm, ui$ } from '../../states/ui'
import type { Account, Message, MessageTab } from '../../types'
import { ThreadList } from '../threads/ThreadList'
import { PersonPane } from './PersonPane'

const account = viewAccountId('v')
const person = (name: string, date: number, unread = 0): Correspondent => ({
  name,
  addr: `${name.toLowerCase()}@example.com`,
  last_account_id: 'acc-1',
  date,
  subject: `${name}'s subject`,
  preview: `${name}'s words`,
  outgoing: unread === 0,
  unread,
  placed: Math.max(1, unread),
  placed_key: `${name} ${unread}`,
})
const mail = (uid: number, thread: string, outgoing = false) =>
  ({
    id: `acc-1#INBOX#${uid}`,
    thread_id: `acc-1#${outgoing ? 'Sent' : 'INBOX'}#${thread}`,
    account_id: 'acc-1',
    folder_id: outgoing ? 'Sent' : 'INBOX',
    from_name: outgoing ? 'Ada' : 'Grace',
    from_addr: outgoing ? 'ada@example.com' : 'grace@example.com',
    to: outgoing ? 'grace@example.com' : 'ada@example.com',
    subject: `About ${thread}`,
    body: `Body ${uid}`,
    date: 1_767_225_600 + uid,
    outgoing,
    unread: !outgoing,
  }) as Message

type Call = { command: string; params: any }
let calls: Call[] = []
let answer: (call: Call) => unknown
const sent = (command: string) => calls.filter((call) => call.command === command).map((call) => call.params)
const settle = () => act(async () => void (await new Promise((done) => setTimeout(done, 5))))

const previousGo = (window as any).go
beforeEach(() => {
  calls = []
  answer = ({ command, params }) => {
    if (command === 'mail.people')
      return { people: [person('Grace', 300, 2), person('Linus', 200)], unread: 2, more: false }
    if (command === 'mail.personMessages')
      return params.before_cursor
        ? { accounts: ['acc-1'], messages: [mail(1, 'seeds')] }
        : {
            accounts: ['acc-1'],
            messages: [mail(2, 'seeds'), mail(3, 'seeds', true), mail(4, 'hike')],
            next_cursor: 'older',
          }
    return { messages: [], threads: [] }
  }
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, params: any) => {
          calls.push({ command, params })
          return answer({ command, params })
        },
      },
    },
  }
  accounts$.set([{ id: 'acc-1', email: 'ada@example.com', provider: 'imap' } as Account])
  settings$.customViews.set([
    { id: 'v', name: 'People', groupBy: 'person', folders: [{ accountId: 'acc-1', folderId: 'INBOX' }] },
  ])
  ui$.assign({ selectedAccount: account, selectedFolder: 'inbox', selectedThread: '', query: '' })
  compose$.activeTab.set('')
})
afterEach(() => {
  cleanup()
  closePerson()
  people$.assign({ key: '', list: [], more: false, loading: false, error: false, unread: {} })
  settings$.customViews.set([])
  mail$.threads.set([])
  compose$.tabs.set([])
  compose$.activeTab.set('')
  ui$.assign({ selectedAccount: '', selectedThread: '', query: '', filterMode: 'all', attachmentsOnly: false })
  ;(window as any).go = previousGo
})

it('lists people in the place of threads', async () => {
  mail$.threads.set([mail(9, 'other')])
  const view = render(<ThreadList />)
  await act(async () => void (await loadThreads(false)))
  expect(view.getByText('Grace')).toBeTruthy()
  expect(view.getByText("You: Linus's words")).toBeTruthy()
  // Nothing hidden is left for a key or a bulk action to act on.
  expect(mail$.threads.peek()).toEqual([])
  expect(people$.unread[account].peek()).toBe(2)
  // Only having been opened syncs its folders: a sync reloads it in turn.
  expect(sent('mail.threadList')).toEqual([])
  await act(async () => void (await loadThreads()))
  expect(sent('mail.threadList')).toHaveLength(1)
  expect(sent('mail.threadList')[0].refresh).toBe(true)
})

it('shows the mail with a person as one conversation, unread as it was', async () => {
  const view = render(
    <>
      <ThreadList />
      <PersonPane />
    </>,
  )
  await act(async () => void (await loadThreads(false)))
  expect(personPaneShown()).toBe(true)
  await act(async () => void fireEvent.click(view.getByText('Grace')))
  await settle()
  const pane = view.container.querySelector('[data-person-messages]')!
  // The page before came by itself, as this one left room.
  expect(sent('mail.personMessages').map((params) => params.before_cursor)).toEqual([undefined, 'older'])
  expect([...pane.querySelectorAll('[data-message-id]')].map((row) => row.getAttribute('data-message-id'))).toEqual(
    [1, 2, 3, 4].map((uid) => `acc-1#INBOX#${uid}`),
  )
  // One chip a thread, though the reply is in another folder.
  expect([...pane.querySelectorAll('button[title*="Open this thread"]')].map((chip) => chip.textContent)).toEqual([
    'About seeds',
    'About hike',
  ])
  expect(sent('mail.markRead')).toEqual([])
  expect(view.getByText('Grace', { selector: '[aria-current] *' })).toBeTruthy()

  await act(async () => void fireEvent.click(view.getByText('About hike')))
  expect(personPaneShown()).toBe(false)
})

it('marks threads with their account where the conversation has mail in several', async () => {
  accounts$.set([
    { id: 'acc-1', email: 'ada@example.com', display_name: 'Home', provider: 'imap' } as Account,
    { id: 'acc-2', email: 'ada@example.org', display_name: 'Studio', provider: 'imap' } as Account,
  ])
  const chips = () =>
    [...document.querySelectorAll('button[title*="Open this thread"]')].map((chip) => chip.getAttribute('title'))
  // The other account's mail is on an older page, and yet told of.
  answer = () => ({ messages: [mail(4, 'hike')], accounts: ['acc-1', 'acc-2'] })
  person$.assign({ account, open: { addr: 'grace@example.com', name: 'Grace' } })
  render(<PersonPane />)
  await act(async () => void (await loadPersonMessages()))
  expect(chips()).toEqual(['About hike\nHome\nOpen this thread'])
  answer = () => ({ messages: [mail(4, 'hike')], accounts: ['acc-1'] })
  await act(async () => void (await loadPersonMessages()))
  expect(chips()).toEqual(['About hike\nOpen this thread'])
})

it('keeps older messages when the newest are read again', async () => {
  person$.assign({
    account,
    open: { addr: 'grace@example.com', name: 'Grace' },
    messages: [mail(1, 'seeds'), mail(2, 'seeds')],
    cursor: 'oldest',
  })
  answer = () => ({ accounts: ['acc-1'], messages: [mail(2, 'seeds'), mail(5, 'hike')], next_cursor: 'older' })
  await loadPersonMessages()
  expect(person$.messages.peek().map((message) => message.body)).toEqual(['Body 1', 'Body 2', 'Body 5'])
  expect(person$.cursor.peek()).toBe('oldest')
})

it('reads the conversation anew once the smart folder takes in other mail', async () => {
  person$.assign({
    account,
    open: { addr: 'grace@example.com', name: 'Grace' },
    messages: [mail(1, 'seeds'), mail(2, 'seeds')],
    cursor: '',
  })
  answer = () => ({ accounts: ['acc-1'], messages: [mail(5, 'hike')], next_cursor: 'older' })
  startPersonOver()
  await loadPersonMessages()
  expect(person$.open.peek()?.name).toBe('Grace')
  expect(person$.messages.peek().map((message) => message.body)).toEqual(['Body 5'])
  // What lies between is still to be reached.
  expect(person$.cursor.peek()).toBe('older')
})

it('reads the conversation anew where the smart folder was edited off screen', async () => {
  await loadThreads(false)
  openPerson({ addr: 'grace@example.com', name: 'Grace' })
  await settle()
  person$.assign({ messages: [mail(1, 'seeds'), mail(2, 'seeds')], cursor: '' })
  const reload = async () => {
    ui$.selectedAccount.set('acc-1')
    ui$.selectedAccount.set(account)
    await loadThreads(false)
    return person$.messages.peek().map((message) => message.body)
  }
  expect(await reload()).toEqual(['Body 1', 'Body 2', 'Body 3', 'Body 4'])
  settings$.customViews[0].include.set(['newsletters'])
  expect(await reload()).toEqual(['Body 2', 'Body 3', 'Body 4'])
  expect(person$.cursor.peek()).toBe('older')
})

it('keeps an older message of the same second as the first one read again', async () => {
  const same = (uid: number) => ({ ...mail(uid, 'seeds'), date: 1_767_225_600 })
  person$.assign({
    account,
    open: { addr: 'grace@example.com', name: 'Grace' },
    messages: [mail(-9, 'seeds'), same(1), same(2)],
    cursor: 'oldest',
  })
  answer = () => ({ accounts: ['acc-1'], messages: [same(2), mail(5, 'hike')], next_cursor: 'older' })
  await loadPersonMessages()
  expect(person$.messages.peek().map((message) => message.body)).toEqual(['Body -9', 'Body 1', 'Body 2', 'Body 5'])
})

it('leaves no thread of another list under the tab in front', () => {
  ui$.assign({ selectedAccount: 'acc-1', selectedThread: 'other' })
  expect(compose$.conversationThread.peek()).toBe('other')
  compose$.tabs.set([{ id: 'reader', kind: 'message', threadId: 'other', messageId: 'm' } as unknown as MessageTab])
  compose$.activeTab.set('reader')
  ui$.selectedAccount.set(account)
  activateConversationTab()
  expect(ui$.selectedThread.peek()).toBe('')
  expect(personPaneShown()).toBe(true)
})

it('lists someone once for each account when those are kept apart', async () => {
  accounts$.set([
    { id: 'acc-1', email: 'ada@example.com', display_name: 'Home', provider: 'imap' } as Account,
    { id: 'acc-2', email: 'ada@example.org', display_name: 'Studio', provider: 'imap', color: '#3366cc' } as Account,
  ])
  const folders = [{ accountId: 'acc-1', folderId: 'INBOX' }]
  const both = [...folders, { accountId: 'acc-2', folderId: 'INBOX' }]
  settings$.customViews.set([{ id: 'v', name: 'People', groupBy: 'personAccount', folders: both }])
  const messages = answer
  const people = ['acc-1', 'acc-2'].map((account_id) => ({ ...person('Grace', 300), account_id }))
  answer = (call) => (call.command === 'mail.people' ? { people, unread: 0, more: false } : messages(call))
  const view = render(
    <>
      <ThreadList />
      <PersonPane />
    </>,
  )
  await act(async () => void (await loadThreads(false)))
  const rows = view.getAllByTitle(/^Grace/)
  expect(rows.map((row) => row.title.split('\n')[2])).toEqual(['Home', 'Studio'])
  // A coloured account is told by a bar.
  expect(rows.map((row) => !!row.querySelector('[data-account-color]'))).toEqual([false, true])
  await act(async () => void fireEvent.click(rows[1]))
  await settle()
  expect(sent('mail.personMessages')[0].only_account).toBe('acc-2')
  expect(rows.map((row) => row.getAttribute('aria-current'))).toEqual([null, 'true'])
  expect(view.getByText('grace@example.com · Studio')).toBeTruthy()

  // Nor does it stay once its account isn't in the smart folder, or accounts
  // are put together again.
  expect(ui$.mobilePane.peek()).toBe('conversation')
  settings$.customViews.set([{ id: 'v', name: 'People', groupBy: 'personAccount', folders }])
  await act(async () => void (await loadThreads(false)))
  expect(person$.open.peek()).toBeNull()
  expect(ui$.mobilePane.peek()).toBe('threads')
  await act(async () => void fireEvent.click(view.getAllByTitle(/^Grace/)[0]))
  await act(async () => {
    settings$.customViews.set([{ id: 'v', name: 'People', groupBy: 'person', folders }])
    await loadThreads(false)
  })
  expect(person$.open.peek()).toBeNull()
})

it('ignores what comes for a person no longer open', async () => {
  let finish = (_: unknown) => {}
  answer = () => new Promise((done) => (finish = done))
  person$.assign({ account, open: { addr: 'grace@example.com', name: 'Grace' } })
  const loading = loadPersonMessages()
  closePerson()
  finish({ accounts: ['acc-1'], messages: [mail(1, 'seeds')] })
  await loading
  expect(person$.messages.peek()).toEqual([])
})

it('offers another try when the people do not load', async () => {
  const good = answer
  answer = () => Promise.reject(new Error('offline'))
  const view = render(<ThreadList />)
  await act(async () => void (await loadThreads(false)))
  expect(view.getByText("Couldn't load people")).toBeTruthy()
  answer = good
  await act(async () => void fireEvent.click(view.getByText('Retry')))
  expect(view.getByText('Grace')).toBeTruthy()
})

const openMenu = (view: ReturnType<typeof render>) => fireEvent.click(view.getByTitle('Thread actions'))

it('lists only people with unread mail, and whom the pane shows', async () => {
  // Left on from a list of threads, neither is offered here nor narrows it.
  ui$.assign({ filterMode: 'starred', attachmentsOnly: true })
  const view = render(<ThreadList />)
  await act(async () => void (await loadThreads(false)))
  expect(sent('mail.people').at(-1).unread_only).toBeUndefined()
  openMenu(view)
  expect(view.queryByText('Starred')).toBeNull()
  expect(view.queryByText('Has attachment')).toBeNull()

  await act(async () => void fireEvent.click(view.getByText('Linus')))
  if (!view.queryByText('Unread')) openMenu(view)
  await act(async () => void fireEvent.click(view.getByText('Unread')))
  // The list on hand is of everyone.
  expect(view.queryByText('Grace')).toBeNull()
  await act(async () => void (await loadThreads(false)))
  expect(sent('mail.people').at(-1)).toMatchObject({ unread_only: true, keep_addr: 'linus@example.com' })
  expect(view.getByText('Grace')).toBeTruthy()
  expect(view.getByText('Linus')).toBeTruthy()
  // Once another is open, nothing keeps one read.
  await act(async () => void fireEvent.click(view.getByText('Grace')))
  expect(view.queryByText('Linus')).toBeNull()

  answer = () => ({ people: [], unread: 0, more: false })
  await act(async () => void (await loadThreads(false)))
  expect(view.getByText('No matching people')).toBeTruthy()
})

it('marks read what it counts, not the whole folders', async () => {
  const view = render(<ThreadList />)
  await act(async () => void (await loadThreads(false)))
  const before = answer
  answer = (call) =>
    call.command === 'mail.people'
      ? { people: [person('Grace', 300), person('Linus', 200)], unread: 0, more: false }
      : call.command === 'mail.markPeopleRead'
        ? { ok: true, updated: 2, failures: [] }
        : before(call)
  // Opened from someone's conversation.
  ui$.selectedThread.set('acc-1#INBOX#seeds')
  openMenu(view)
  await act(async () => void fireEvent.click(view.getByText('Mark all as read')))
  await settle()
  expect(sent('mail.markPeopleRead')).toEqual([{ account_id: account }])
  expect(sent('mail.threadRead').map((params) => params.thread_id)).toEqual(['acc-1#INBOX#seeds'])
  expect(sent('mail.markAllRead')).toEqual([])
  expect(people$.unread[account].peek()).toBe(0)
  openMenu(view)
  expect(view.getByText('Mark all as read').closest('button')!.disabled).toBe(true)
})

it('shows the mail unread again where marking it failed', async () => {
  const view = render(<ThreadList />)
  await act(async () => void (await loadThreads(false)))
  const before = answer
  answer = (call) =>
    call.command === 'mail.markPeopleRead'
      ? { ok: false, updated: 0, failures: [{ account_id: 'acc-1', message: 'offline' }] }
      : before(call)
  openMenu(view)
  await act(async () => void fireEvent.click(view.getByText('Mark all as read')))
  await settle()
  expect(people$.unread[account].peek()).toBe(2)
  expect(people$.list.peek()[0].unread).toBe(2)
})

it.each(['', 'person'] as const)(
  'edits the smart folder from the menu of its list, grouped by "%s"',
  async (groupBy) => {
    settings$.customViews[0].groupBy.set(groupBy)
    const view = render(<ThreadList />)
    await act(async () => void (await loadThreads(false)))
    openMenu(view)
    fireEvent.click(view.getByText('Edit smart folder'))
    expect((view.getByLabelText('Name') as HTMLInputElement).value).toBe('People')
  },
)

async function openGrace() {
  const view = render(
    <>
      <ThreadList />
      <PersonPane />
    </>,
  )
  await act(async () => void (await loadThreads(false)))
  await act(async () => void fireEvent.click(view.getByText('Grace')))
  await settle()
  return view
}
const messageAt = (uid: number) => document.querySelector(`[data-message-id="acc-1#INBOX#${uid}"]`)!
const shownUnread = () => person$.messages.peek().flatMap((item) => (item.unread ? [item.id] : []))

it('marks one message read from its menu, with its copies', async () => {
  const view = await openGrace()
  fireEvent.contextMenu(messageAt(4))
  await act(async () => void fireEvent.click(view.getByText('Mark as read')))
  await settle()
  expect(sent('mail.markPeopleRead')).toEqual([
    { account_id: account, addr: 'grace@example.com', only_account: undefined, message_ids: ['acc-1#INBOX#4'] },
  ])
  expect(sent('mail.markRead')).toEqual([])
})

it('marks the reactions on a message read with it', async () => {
  const view = await openGrace()
  const reaction = { id: 'acc-1#INBOX#8', folder_id: 'INBOX' }
  act(() =>
    person$.messages.set(
      person$.messages
        .peek()
        .map((item) => (item.id.endsWith('#3') ? { ...item, unread: true, unread_mails: [reaction] } : item)),
    ),
  )
  fireEvent.contextMenu(messageAt(3))
  await act(async () => void fireEvent.click(view.getByText('Mark as read')))
  await settle()
  expect(sent('mail.markPeopleRead')[0].message_ids).toEqual(['acc-1#INBOX#8'])
})

it('marks an older message unread and stars it where it is shown', async () => {
  const view = await openGrace()
  // Page one is all that is read again.
  act(() => person$.messages.set(person$.messages.peek().map((item) => ({ ...item, unread: false }))))
  // Left from a thread that was open before.
  mail$.messages.set([mail(1, 'seeds')])
  fireEvent.contextMenu(messageAt(1))
  await act(async () => void fireEvent.click(view.getByText('Mark as unread')))
  await settle()
  expect(sent('mail.markRead')).toMatchObject([{ message_ids: ['acc-1#INBOX#1'], folder: 'INBOX', seen: false }])
  expect(shownUnread()).toContain('acc-1#INBOX#1')
  fireEvent.contextMenu(messageAt(1))
  await act(async () => void fireEvent.click(view.getByText('Star')))
  await settle()
  expect(person$.messages.peek().find((item) => item.id === 'acc-1#INBOX#1')!.starred).toBe(true)
})

it('replies to a message in a composer, and opens its thread at it', async () => {
  const view = await openGrace()
  fireEvent.contextMenu(messageAt(4))
  await act(async () => void fireEvent.click(view.getByText('Open this thread')))
  await settle()
  expect(sent('mail.threadRead')[0].thread_id).toBe('acc-1#INBOX#hike')
  fireEvent.contextMenu(messageAt(4))
  await act(async () => void fireEvent.click(view.getByText('Reply')))
  await settle()
  const tab = compose$.tabs.peek().find((item) => item.kind === 'compose')!
  expect(tab.compose?.to).toContain('grace@example.com')
  expect(tab.threadId).toBe('acc-1#INBOX#hike')
})

it('writes to a person from the account last used with them', async () => {
  accounts$.set(['acc-1', 'acc-2'].map((id) => ({ id, email: `${id}@example.com`, provider: 'imap' }) as Account))
  const before = answer
  answer = (call) =>
    call.command === 'mail.people'
      ? { people: [{ ...person('Linus', 200), last_account_id: 'acc-2' }], unread: 0, more: false }
      : before(call)
  const view = render(<ThreadList />)
  await act(async () => void (await loadThreads(false)))
  fireEvent.contextMenu(view.getByText('Linus'))
  await act(async () => void fireEvent.click(view.getByText('New message')))
  await settle()
  expect(compose$.tabs.peek().find((item) => item.kind === 'compose')?.compose).toMatchObject({
    accountId: 'acc-2',
    to: 'Linus <linus@example.com>',
  })
})

it('marks the mail of one person read from the list', async () => {
  const view = await openGrace()
  let done!: () => void
  const before = answer
  answer = (call) =>
    call.command === 'mail.markPeopleRead'
      ? new Promise((resolve) => (done = () => resolve({ ok: true, updated: 2, failures: [] })))
      : before(call)
  fireEvent.contextMenu(view.getByText('Linus'))
  // Nothing of theirs is unread.
  expect(view.queryByText('Mark as read')).toBeNull()
  fireEvent.keyDown(document.body, { key: 'Escape' })
  fireEvent.contextMenu(view.getByText('Grace', { selector: '[aria-current] *' }))
  await act(async () => void fireEvent.click(view.getByText('Mark as read')))
  // At once, older messages included.
  expect(people$.list.peek().map((item) => item.unread)).toEqual([0, 0])
  expect(people$.unread[account].peek()).toBe(0)
  expect(shownUnread()).toEqual([])
  expect(sent('mail.markPeopleRead')[0]).toMatchObject({ account_id: account, addr: 'grace@example.com' })
  expect(sent('mail.markPeopleRead')[0].message_ids).toBeUndefined()
  await act(async () => done())
  await settle()
})

it('takes someone out of the list by moving their mail, and puts it back', async () => {
  const view = await openGrace()
  let done!: () => void
  const before = answer
  let moved = false
  const move = { account_id: 'acc-1', folder_id: 'INBOX', target_folder_id: 'Trash', target_uids: [41, 42] }
  answer = (call) => {
    if (call.command === 'mail.movePerson')
      return new Promise(
        (resolve) =>
          (done = () => {
            moved = true
            resolve({ ok: true, moved: 2, moves: [move], failures: [] })
          }),
      )
    if (call.command === 'mail.move') moved = false
    if (call.command === 'mail.people' && moved) return { people: [person('Linus', 200)], unread: 0, more: false }
    return before(call)
  }
  const listed = () => people$.list.peek().map((item) => item.name)
  const trash = async () => {
    fireEvent.contextMenu(view.container.querySelector('[aria-current]')!)
    await act(async () => void fireEvent.click(view.getByText('Move to Trash')))
  }
  // More than one message is asked about first.
  await trash()
  expect(ui$.confirm.peek()!.message).toContain('Messages: 2')
  await act(async () => settleConfirm(false))
  expect(sent('mail.movePerson')).toEqual([])
  expect(listed()).toEqual(['Grace', 'Linus'])

  await trash()
  await act(async () => settleConfirm(true))
  await settle()
  expect(sent('mail.movePerson')).toMatchObject([
    { account_id: account, addr: 'grace@example.com', target_role: 'trash', placed_key: 'Grace 2' },
  ])
  // At once, conversation included, though a sync reads the list meanwhile.
  await act(async () => void (await loadThreads(false)))
  expect(listed()).toEqual(['Linus'])
  expect(people$.unread[account].peek()).toBe(0)
  await act(async () => void (await countPeopleUnread(account)))
  expect(people$.unread[account].peek()).toBe(0)
  expect(person$.open.peek()).toBeNull()
  await act(async () => done())
  await settle()
  expect(listed()).toEqual(['Linus'])
  expect(ui$.toast.peek()).toBe('Moved to Trash')

  await act(async () => runToastUndo())
  await settle()
  expect(sent('mail.move')).toMatchObject([
    { thread_id: 'acc-1#Trash#41', target_folder_id: 'INBOX', message_ids: ['41', '42'] },
  ])
  expect(listed()).toEqual(['Grace', 'Linus'])
})

it('lists someone again whose mail could not be moved', async () => {
  const view = await openGrace()
  const before = answer
  answer = (call) =>
    call.command === 'mail.movePerson'
      ? { ok: false, moved: 0, moves: [], failures: [{ account_id: 'acc-1', message: 'offline' }] }
      : before(call)
  // One message goes without asking.
  fireEvent.contextMenu(view.getByText('Linus'))
  await act(async () => void fireEvent.click(view.getByText('Mark as spam')))
  await settle()
  expect(ui$.confirm.peek()).toBeNull()
  expect(sent('mail.movePerson')[0].target_role).toBe('junk')
  expect(people$.list.peek().map((item) => item.name)).toEqual(['Grace', 'Linus'])
  expect(ui$.toastTone.peek()).toBe('error')
  // Whoever is open stays so.
  expect(person$.open.peek()?.name).toBe('Grace')
})

it('undoes what did move where one account failed, each account on its own', async () => {
  const view = await openGrace()
  const before = answer
  const move = (id: string) => ({ account_id: id, folder_id: 'INBOX', target_folder_id: 'Junk', target_uids: [7] })
  answer = (call) => {
    if (call.command === 'mail.movePerson')
      return {
        ok: false,
        moved: 2,
        moves: [move('acc-1'), move('acc-2')],
        failures: [{ account_id: 'acc-3', message: 'offline' }],
      }
    if (call.command === 'mail.move' && call.params.thread_id.startsWith('acc-1')) throw new Error('offline')
    return before(call)
  }
  fireEvent.contextMenu(view.getByText('Linus'))
  await act(async () => void fireEvent.click(view.getByText('Mark as spam')))
  await settle()
  expect(ui$.toast.peek()).toContain('Moved to Junk. ')
  await act(async () => runToastUndo())
  await settle()
  expect(sent('mail.move').map((params) => params.thread_id)).toEqual(['acc-1#Junk#7', 'acc-2#Junk#7'])
  expect(ui$.toastTone.peek()).toBe('error')
})

it('counts the unread mail of a smart folder left before its list came', async () => {
  const before = answer
  const held: Array<() => void> = []
  answer = (call) =>
    call.command === 'mail.people' && call.params.account_id === account
      ? new Promise((resolve) => held.push(() => resolve(before(call))))
      : before(call)
  const reads = [countPeopleUnread(account), loadPeopleView(account, '', false)]
  await act(async () => void (await loadPeopleView(viewAccountId('w'), '', false)))
  await act(async () => {
    held.forEach((answered) => answered())
    await Promise.all(reads)
  })
  expect(people$.unread[account].peek()).toBe(2)
})
