import { batch, observable } from '@legendapp/state'
import type { PeopleList, Correspondent } from '../generated/protocol'
import { invoke } from '../lib/bridge'
import { viewAccountId } from '../lib/customViews'
import type { Message } from '../types'
import { chatOnScreen } from './chatTabs'
import { compose$ } from './composeState'
import { isPeopleAccount, listsPeopleOf } from './customViews'
import { kanban$ } from './kanban'
import { settings$ } from './settings'
import { ui$ } from './ui'

// Smart folders that list people: the people, and the mail with the open one as
// one conversation. It is only read here; a thread opens to be answered.

const PEOPLE_PAGE = 200
/** The most the core gives in one read of the list, and of a conversation. */
const PEOPLE_MAX = 2000
const MESSAGES_MAX = 200
const MESSAGES_PAGE = 20

type MessagePage = { messages: Message[]; accounts: string[]; next_cursor?: string }

export const people$ = observable({
  /** The smart folder, search and filter `list` is of. */
  key: '',
  list: [] as Correspondent[],
  more: false,
  loading: false,
  error: false,
  /** Unread mail from the people of each smart folder, by its account id. */
  unread: {} as Record<string, number>,
})

const NO_MESSAGES = {
  messages: [] as Message[],
  /** The accounts the conversation has mail in, loaded or not. */
  accounts: [] as string[],
  cursor: '',
  loading: false,
  loadingMore: false,
  error: false,
}

/** Whom a conversation is with; in one account only, if it has `account_id`. */
export type OpenPerson = Pick<Correspondent, 'addr' | 'name' | 'account_id'>

/** What tells a row of the list from the others: someone can have several. */
export const personKey = ({ addr, account_id = '' }: Pick<Correspondent, 'addr' | 'account_id'>) =>
  `${addr}\n${account_id}`

export const person$ = observable({
  /** The smart folder the open person was picked in, and who that is. */
  account: '',
  open: null as OpenPerson | null,
  ...NO_MESSAGES,
})

/** Whether only people with unread mail are asked for. The other filters are
 *  for threads, and can be left on from a list of those. */
export const unreadPeopleOnly = () => ui$.filterMode.get() === 'unread'

const listKey = (accountId: string, query: string) =>
  `${accountId}\n${unreadPeopleOnly() ? 'unread' : ''}\n${query.trim()}`
let listRequest = 0
/** People whose mail is being moved out, by smart folder and row: a read of the
 *  list meanwhile may still have them. */
const leaving = new Set<{ accountId: string; row: string; unread: number }>()

/** Keep someone out of the list, and their unread mail out of the badge, until
 *  the function this gives is called. */
export function hidePerson(accountId: string, person: Correspondent) {
  const gone = { accountId, row: personKey(person), unread: person.unread }
  leaving.add(gone)
  return () => void leaving.delete(gone)
}

const unreadReads: Record<string, number> = {}

/** For a read of a smart folder's unread count: gives what shows it, unless a
 *  later read was begun. */
function readUnread(accountId: string) {
  const read = (unreadReads[accountId] = (unreadReads[accountId] ?? 0) + 1)
  return (unread: number) => {
    if (read !== unreadReads[accountId]) return
    for (const gone of leaving) if (gone.accountId === accountId) unread -= gone.unread
    people$.unread[accountId].set(Math.max(0, unread))
  }
}
let limit = PEOPLE_PAGE

/** Whether the person's conversation, or the room for one, is in the pane: not
 *  while a tab, a chat or a thread opened from it is. */
export function personPaneShown(): boolean {
  return (
    isPeopleAccount(ui$.selectedAccount.get()) &&
    !kanban$.activeBoardId.get() &&
    !compose$.activeTab.get() &&
    !ui$.selectedThread.get() &&
    !chatOnScreen()
  )
}

/** A thread from another list doesn't stay in Current, nor wait there under the
 *  tab in front. One in a tab of its own does. */
function leaveCurrentThread() {
  const active = compose$.tabs.peek().find((tab) => tab.id === compose$.activeTab.peek())
  batch(() => {
    if (active?.kind !== 'thread') ui$.selectedThread.set('')
    compose$.conversationThread.set('')
  })
}

ui$.selectedAccount.onChange(({ value }) => {
  if (isPeopleAccount(value)) leaveCurrentThread()
})

/** Whether the list on hand is of what is asked for. */
export const peopleListed = () => people$.key.get() === listKey(ui$.selectedAccount.get(), ui$.query.get())

/** The mail of senders never written to that the smart folder takes in. */
function includedMail(accountId: string): string {
  const view = settings$.customViews.peek().find((item) => viewAccountId(item.id) === accountId)
  return JSON.stringify(view?.include ?? [])
}
/** What that was when the open conversation was read. */
let personIncluded = ''

/** Load what a smart folder that lists people shows. `opened`: for having been
 *  selected or searched, rather than for new mail; then its folders are synced
 *  too, which is heard of as any sync is. */
export async function loadPeopleView(accountId: string, query: string, opened: boolean) {
  const open = person$.open.peek()
  if (person$.account.peek() !== accountId) closePerson()
  else if (open && !listsPeopleOf(accountId, open.account_id)) {
    // The smart folder was edited, and lists no such row anymore. In a narrow
    // window its list comes back, as the pane has nothing to go back from.
    if (personPaneShown()) ui$.mobilePane.set('threads')
    closePerson()
  }
  // Edited while another list was on screen, too.
  const included = includedMail(accountId)
  if (included !== personIncluded) startPersonOver()
  personIncluded = included
  // One that listed threads until now: theirs doesn't stay.
  if (!people$.key.peek().startsWith(`${accountId}\n`)) leaveCurrentThread()
  if (people$.key.peek() !== listKey(accountId, query)) limit = PEOPLE_PAGE
  if (opened && !query.trim()) {
    void invoke('mail.threadList', {
      account_id: accountId,
      folder_id: 'inbox',
      folder_role: 'inbox',
      query: '',
      scope: 'folder',
      filter: 'all',
      attachments: false,
      limit: 1,
      refresh: true,
    }).catch((error) => console.error('Failed to sync the smart folder:', error))
  }
  await Promise.all([loadPeople(accountId, query), person$.open.peek() ? loadPersonMessages() : undefined])
}

async function loadPeople(accountId: string, query: string) {
  const request = ++listRequest
  const key = listKey(accountId, query)
  const unreadOnly = unreadPeopleOnly()
  const showUnread = readUnread(accountId)
  // The open one stays, though their mail may be read by now.
  const open = unreadOnly && person$.account.peek() === accountId ? person$.open.peek() : null
  people$.loading.set(true)
  try {
    const page = await invoke<PeopleList>('mail.people', {
      account_id: accountId,
      query: query.trim(),
      limit,
      ...(unreadOnly ? { unread_only: true } : {}),
      ...(open ? { keep_addr: open.addr, keep_account: open.account_id } : {}),
    })
    // Of this smart folder still, if another is on screen by now.
    showUnread(page.unread)
    if (request !== listRequest) return
    const hidden = new Set([...leaving].filter((gone) => gone.accountId === accountId).map((gone) => gone.row))
    const list = page.people.filter((person) => !hidden.has(personKey(person)))
    batch(() => {
      people$.assign({
        key,
        list,
        more: page.more && limit < PEOPLE_MAX,
        error: false,
      })
    })
  } catch (error) {
    if (request !== listRequest) return
    console.error('Failed to load people:', error)
    // What is listed stays, if it is of this.
    if (people$.key.peek() !== key) people$.assign({ key, list: [], more: false })
    people$.error.set(true)
  } finally {
    if (request === listRequest) people$.loading.set(false)
  }
}

export const reloadPeople = () => loadPeople(ui$.selectedAccount.peek(), ui$.query.peek())

export async function loadMorePeople() {
  if (people$.loading.peek()) return
  limit = Math.min(PEOPLE_MAX, limit + PEOPLE_PAGE)
  await reloadPeople()
}

/** Count the unread mail of a smart folder for its badge. */
export async function countPeopleUnread(accountId: string) {
  const showUnread = readUnread(accountId)
  try {
    const page = await invoke<PeopleList>('mail.people', {
      account_id: accountId,
      limit: 1,
    })
    showUnread(page.unread)
  } catch (error) {
    console.error('Failed to count unread mail:', error)
  }
}

/** Open the conversation with a person picked in the list. */
export function openPerson(person: OpenPerson) {
  const accountId = ui$.selectedAccount.peek()
  const open = person$.open.peek()
  const same = person$.account.peek() === accountId && !!open && personKey(open) === personKey(person)
  batch(() => {
    // Current makes way: first the tab, so that it forgets its thread as well.
    ui$.chatBeside.set(false)
    compose$.activeTab.set('')
    ui$.selectedThread.set('')
    compose$.conversationThread.set('')
    ui$.mobilePane.set('conversation')
    if (!same)
      person$.assign({
        ...NO_MESSAGES,
        account: accountId,
        open: { addr: person.addr, name: person.name, account_id: person.account_id },
      })
  })
  if (!same) personIncluded = includedMail(accountId)
  void loadPersonMessages()
}

export function closePerson() {
  messagesRequest += 1
  person$.assign({ ...NO_MESSAGES, account: '', open: null })
}

let messagesRequest = 0

/** Drop what is shown of the open conversation: the smart folder takes in other
 *  mail now, so older messages can't stay as they are. Loading it again is up
 *  to the caller. */
export function startPersonOver() {
  messagesRequest += 1
  person$.assign(NO_MESSAGES)
}

function readMessages(size: number, cursor = '') {
  return invoke<MessagePage>('mail.personMessages', {
    account_id: person$.account.peek(),
    addr: person$.open.peek()?.addr,
    only_account: person$.open.peek()?.account_id,
    limit: size,
    ...(cursor ? { before_cursor: cursor } : {}),
  })
}

/** Read the newest messages, or again those that are here. */
export async function loadPersonMessages() {
  const request = ++messagesRequest
  const shown = person$.messages.peek().length
  batch(() => {
    person$.loading.set(true)
    // A page on its way belongs before messages that are being replaced.
    person$.loadingMore.set(false)
  })
  try {
    const page = await readMessages(Math.min(MESSAGES_MAX, Math.max(MESSAGES_PAGE, shown)))
    if (request !== messagesRequest) return
    // Only so many are read again: older ones stay as they are.
    const first = page.messages[0]
    const known = person$.messages.peek()
    // By its place, as several can be of one second; by date if it is new here.
    const at = known.findIndex((message) => message.id === first?.id)
    const older =
      page.next_cursor && first
        ? at >= 0
          ? known.slice(0, at)
          : known.filter((message) => message.date < first.date)
        : []
    person$.assign({
      messages: [...older, ...page.messages],
      cursor: older.length ? person$.cursor.peek() : (page.next_cursor ?? ''),
      accounts: page.accounts,
      error: false,
    })
  } catch (error) {
    if (request !== messagesRequest) return
    console.error('Failed to load the mail with a person:', error)
    person$.error.set(true)
  } finally {
    if (request === messagesRequest) person$.loading.set(false)
  }
}

/** Show a change made to a message here, then what the core has of it. */
export function changePersonMessage(id: string, patch: Partial<Message> | null) {
  const messages = person$.messages.peek()
  person$.messages.set(
    patch
      ? messages.map((message) => (message.id === id ? { ...message, ...patch } : message))
      : messages.filter((message) => message.id !== id),
  )
  if (isPeopleAccount(ui$.selectedAccount.peek())) void reloadPeople()
  if (person$.open.peek()) void loadPersonMessages()
}

export async function loadOlderPersonMessages() {
  const cursor = person$.cursor.peek()
  if (!cursor || person$.loading.peek() || person$.loadingMore.peek()) return
  const request = ++messagesRequest
  person$.loadingMore.set(true)
  try {
    const page = await readMessages(MESSAGES_PAGE, cursor)
    if (request !== messagesRequest) return
    const shown = person$.messages.peek()
    const known = new Set(shown.map((message) => message.id))
    person$.assign({
      messages: [...page.messages.filter((message) => !known.has(message.id)), ...shown],
      cursor: page.next_cursor ?? '',
      accounts: page.accounts,
      error: false,
    })
  } catch (error) {
    if (request !== messagesRequest) return
    console.error('Failed to load older mail with a person:', error)
    person$.error.set(true)
  } finally {
    if (request === messagesRequest) person$.loadingMore.set(false)
  }
}
