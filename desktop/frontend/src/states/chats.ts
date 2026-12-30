import { batch, observable, observe } from '@legendapp/state'
import type {
  Chat,
  ChatAccount,
  ChatAccounts,
  ChatFolder,
  ChatHit,
  ChatHits,
  ChatJoined,
  ChatList,
  ChatMessage,
  ChatPage,
  ChatSetAccountParams,
} from '../generated/protocol'
import { invoke } from '../lib/bridge'
import { errorMessage } from '../lib/errors'
import { STREAM_OPENED_EVENT } from '../lib/gatewayPoll'
import { t } from '../lib/i18n'
import { chatText, chatTitle, serviceName, type ChatLabel, type ChatLabels } from '../components/chats/labels'
import { chatsIn, isChatSource, type ChatSource } from '../lib/chatSources'
import { isNarrowWindow } from '../lib/useNarrowWindow'
import { forgetDrafts, handOverDrafts, isWritten, restoreDraft, saveDrafts } from './chatDrafts'
import { forgetAttachments, forgetFailedDownloads } from './chatFiles'
import { closeCurrentChat, dropChats, makeRoomBeside, placeChat, syncOpenChat, chatOnScreen } from './chatTabs'
import { compose$ } from './composeState'
import { kanban$ } from './kanban'
import { confirmAction, leaveMainViews, showToast, ui$ } from './ui'

/** Somebody on a chat service. `actor` is as `chat.writeTo` takes it. */
export type Person = { account_id: string; actor: string; name: string; handle?: string; avatar?: string }

/** A message on its way to another chat, and the account it is in. */
export type Forwarding = { account_id: string; message: ChatMessage }

export type ChatRef = { account_id: string; id: number }

export const chatKey = (chat: ChatRef) => `${chat.account_id}:${chat.id}`

/** Chats on other services (Telegram, Signal, Matrix). Mail shown as a conversation is
 *  `components/chat` and `states/mail`. */
export const chats$ = observable({
  /** The services this build can add an account on. */
  services: [] as string[],
  accounts: [] as ChatAccount[],
  /** The account whose chats are listed, or empty for all of them. */
  account: '',
  /** Every account's chats, or null until loaded. */
  list: null as Chat[] | null,
  /** Spaces, and the like. */
  folders: [] as ChatFolder[],
  /** The one whose chats are listed, by its `chatKey`, or empty. */
  folder: '',
  archived: false,
  /** Whether only the chats that wait for an answer are listed. */
  requests: false,
  loadError: '',
  /** The open chat, as `chatKey` names it. */
  selected: '',
  /** The service picked in the add-account dialog's chat tab, empty before one
   *  is; null in the other tabs. */
  adding: null as string | null,
  /** Whether that is to sign in again to an account that is already here. */
  returning: false,
  /** Counts the times something changed in any chat. */
  changes: 0,
  /** The account whose device is being verified, or empty. */
  verifying: '',
  /** Whether all chats are being marked read. */
  markingAll: false,
  /** Whether the dialog to join a chat is open. */
  joining: false,
  /** The accounts being signed out of. */
  leaving: {} as Record<string, boolean>,
  /** Whom the user asked about, in a dialog. */
  person: null as Person | null,
  /** The message being forwarded, in a dialog. */
  forwarding: null as Forwarding | null,
  /** The chat whose members are listed beside it, as `chatKey` names it, or
   *  empty. */
  members: '',
  /** The chat that is being searched, as `chatKey` names it, or empty. */
  searching: '',
  /** Counts the times its search was asked for, to focus it again. */
  searchFocus: 0,
  /** Who is typing in each chat. */
  typing: {} as Record<string, string>,
  // An id is one account's own, and isn't told apart by itself.
  ...({ list_keyExtractor: chatKey, folders_keyExtractor: chatKey } as object),
})

/** The messages of the open chat. */
export const timeline$ = observable({
  key: '',
  /** The thread that is shown alone, as its messages name it, or empty. */
  thread: '',
  /** The message it was opened from. */
  threadFrom: 0,
  /** What the list says of it too, unless it is in the other one, archived or
   *  not. */
  chat: null as Chat | null,
  /** Newest first. */
  messages: [] as ChatMessage[],
  /** Asks for the page after them; empty at the oldest one stored. */
  next: '',
  missingNewest: false,
  loading: false,
  error: '',
  /** The message to bring into view, once it is here: a search result. */
  target: 0,
  /** Whether it is still being looked for, or wasn't found and the user hasn't
   *  done anything since. */
  seeking: false,
})

export const serviceOf = (accountId: string) => chats$.accounts.get().find(({ id }) => id === accountId)?.service ?? ''

export const titleOf = (label: ChatLabels, chat: Chat) =>
  chatTitle(label, serviceOf(chat.account_id), chat.title, chat.to_self)

/** What is being written goes by this: a thread has its own. */
export const draftKey = (key: string, thread: string) => (thread ? `${key}#${thread}` : key)

/** Whether it is up to the user to let a chat in: an invitation, or a stranger
 *  who wrote first. */
export const isWaiting = (chat: Chat) => chat.invited || chat.request

/** What a chat adds to its account's badge, where an invitation counts as one. */
export function newsIn(chat: Chat): number {
  if (chat.invited) return 1
  if (chat.muted) return 0
  return chat.mentions_only ? Math.min(chat.unread, chat.unread_mentions) : chat.unread
}

/** The chats that columns or a smart folder list, each once. */
export function chatsOf(sources: ChatSource[]): Chat[] {
  // Only the archived ones are known while those are shown.
  const chats = chats$.archived.get() ? [] : (chats$.list.get() ?? [])
  return [...new Set(sources.flatMap((source) => chatsIn(source, chats, chats$.folders.get())))]
}

/** What is new in them. */
export const chatsUnread = (sources: ChatSource[]) => chatsOf(sources).reduce((sum, chat) => sum + newsIn(chat), 0)

/** The commands' parameters for the chat a key names. */
function chatOf(key: string) {
  const at = key.lastIndexOf(':')
  return { account_id: key.slice(0, at), chat_id: Number(key.slice(at + 1)) }
}

const PAGE = 50
const MAX_PAGE = 200
/** Enough to fill a tall window. */
const SCREENFUL = 30
/** How far back a search result is looked for: 10,000 messages. */
const TARGET_PAGES = 50
const TYPING_MS = 6_000

/** Runs `work` one at a time. All who ask while it runs share the next run, so
 *  that results come in order, and come even while everything keeps changing. */
function oneAtATime(work: () => Promise<void>) {
  let running = Promise.resolve()
  let next: Promise<void> | null = null
  return () =>
    (next ??= running.then(() => {
      next = null
      return (running = work())
    }))
}

/** Whether having its device verified is still to be done. */
export const canCompare = ({ trust }: ChatAccount) => trust === 'unverified' || trust === 'asked'

/** Whether the user has disconnected an account: it can only be read. */
export const isPaused = (account_id: string) =>
  !!chats$.accounts.get().find((account) => account.id === account_id)?.paused

/** The one account whose chats are listed, or null for several. */
export function listedAccount(): ChatAccount | null {
  const accounts = chats$.accounts.get()
  if (accounts.length === 1) return accounts[0]
  const id = chats$.account.get()
  return accounts.find((account) => account.id === id) ?? null
}

/** Go on where pausing an account left off. */
function resumed(account_id: string) {
  forgetFailedDownloads(account_id)
  const open = session
  // The open chat was only what was here.
  if (open && chatOf(open.key).account_id === account_id) void whileLoading(() => fillIn(open))
}

export const loadChatAccounts = oneAtATime(async () => {
  try {
    const { services, accounts } = await invoke<ChatAccounts>('chat.accounts')
    const paused = chats$.accounts.peek().filter((account) => account.paused)
    chats$.assign({ services, accounts })
    // Its device can't be verified now.
    if (isPaused(chats$.verifying.peek())) chats$.verifying.set('')
    // Its chats in tabs since the last time went with it.
    // Without any services either, the engine is only starting again.
    if (accounts.length || services.length)
      dropChats((key) => !!key && !accounts.some(({ id }) => id === chatOf(key).account_id))
    // Perhaps from another window.
    for (const { id } of accounts) if (!isPaused(id) && paused.some((account) => account.id === id)) resumed(id)
  } catch {
    // Startup and engine errors are handled by the app.
  }
})

export const loadChats = oneAtATime(async () => {
  const archived = chats$.archived.peek()
  const wanted = () => chats$.archived.peek() === archived
  try {
    const { chats, folders } = await invoke<ChatList>('chat.list', { archived })
    if (wanted()) chats$.assign({ list: chats, folders: folders ?? [], loadError: '' })
  } catch (error) {
    if (wanted()) chats$.loadError.set(errorMessage(error, ''))
  }
})

export function showArchivedChats(archived: boolean) {
  chats$.assign({ archived, list: null })
  void loadChats()
}

const readPage = (key: string, thread: string, before: string, limit: number) =>
  invoke<ChatPage>('chat.messages', { ...chatOf(key), before, limit, ...(thread && { thread }) })

/** One opening of a chat. */
type Session = {
  key: string
  thread: string
  /** How many of the newest messages to show, if there are that many. */
  depth: number
  /** Whether the chat is seen at its end, rather than scrolled back. */
  atEnd: boolean
  /** The oldest message shown when `depth` was last reached: how far back
   *  someone reading there needs. */
  floor: { depth: number; oldest: ChatMessage | undefined }
  /** The reading going on, and the one to follow it. */
  reading: Promise<void>
  next: Promise<void> | null
}

let session: Session | null = null

/** Read the open chat again, at least `depth` messages back. A reading already
 *  going on is let finish, so that a busy chat gets to show something; all who
 *  ask meanwhile share the one after it. */
function reloadTimeline(depth = PAGE): Promise<void> {
  const current = session
  if (!current) return Promise.resolve()
  current.depth = Math.max(current.depth, depth)
  current.next ??= current.reading
    .catch(() => {})
    .then(() => {
      current.next = null
      current.reading = readTimeline(current)
      return current.reading
    })
  return current.next
}

async function readTimeline(current: Session) {
  if (session !== current) return
  const { key, thread, depth, floor } = current
  // Someone reading further back must not lose their place to newer messages.
  const oldest = current.atEnd || depth > floor.depth ? undefined : floor.oldest
  const reached = ({ id, date }: ChatMessage) => !oldest || id === oldest.id || date < oldest.date
  const messages: ChatMessage[] = []
  let first: ChatPage | undefined
  let next = ''
  do {
    const left = depth - messages.length
    const page = await readPage(key, thread, next, left > 0 ? Math.min(left, MAX_PAGE) : PAGE)
    if (session !== current) return
    first ??= page
    messages.push(...page.messages)
    next = page.next
  } while (next && (messages.length < depth || !messages.some(reached)))
  if (!oldest) current.floor = { depth, oldest: messages.at(-1) }
  restoreDraft(draftKey(key, thread), first.draft)
  timeline$.assign({ chat: first.chat, messages, next, missingNewest: first.missing_newest, error: '' })
}

/** Read the open chat again after something happened in it. */
function refreshTimeline() {
  const current = session
  return reloadTimeline().catch((error) => {
    if (session === current) timeline$.error.set(errorMessage(error, ''))
  })
}

/** Say whether the open chat is seen at its end. */
export function setAtEnd(atEnd: boolean) {
  if (session) session.atEnd = atEnd
}

/** Get what is missing right before a message, or at the end, from the service. */
async function fetchMissing(key: string, before: number) {
  if (isPaused(chatOf(key).account_id)) return
  await invoke('chat.fetch', { ...chatOf(key), before })
  if (timeline$.key.peek() === key) await reloadTimeline(timeline$.messages.peek().length + PAGE)
}

/** Run `work` for the open chat, unless something is loading already. */
async function whileLoading(work: (key: string) => Promise<void>) {
  const current = session
  if (!current || timeline$.loading.peek()) return
  timeline$.loading.set(true)
  try {
    await work(current.key)
    if (session === current) timeline$.error.set('')
  } catch (error) {
    if (session === current) timeline$.error.set(errorMessage(error, ''))
  } finally {
    if (session === current) timeline$.loading.set(false)
  }
}

/** Show only the thread that a message is in, or begins. */
export const openThread = (chat: ChatRef, message: ChatMessage) => openChat(chat, 0, message)

/** Where a chat was left: the thread it showed, and the message in view with
 *  its distance from the top, unless that was the end. */
type Left = { within?: Within; place?: { id: number; top: number } }
type Within = { id: number; thread: string }
const left = new Map<string, Left>()

export const leaveChatAt = (key: string, at: Left) => void left.set(key, at)
/** The place to go back to in a chat that is shown again. */
export const placeIn = (key: string) => left.get(key)?.place

/** Open a chat, at its newest message or at `target`, or only the thread of
 *  `within`. */
export function openChat(chat: ChatRef, target = 0, within?: Within) {
  const key = chatKey(chat)
  left.delete(key)
  batch(() => {
    // First, so that it isn't taken for one to go back to.
    chats$.selected.set(key)
    placeChat(key)
  })
  return beginChat(key, target, within)
}

/** Open a chat again where it was left. */
export function returnToChat(key: string) {
  const { within, place } = left.get(key) ?? {}
  void beginChat(key, place?.id, within, true)
}

async function beginChat(key: string, target = 0, within?: Within, returning = false) {
  const thread = within?.thread ?? ''
  chats$.selected.set(key)
  if (chats$.members.peek() !== key) chats$.members.set('')
  if (chats$.searching.peek() !== key || thread) chats$.searching.set('')
  // Going to another message of the same chat leaves what is being written.
  const known = timeline$.key.peek() === key ? timeline$.chat.peek() : null
  session = {
    key,
    thread,
    depth: PAGE,
    atEnd: true,
    floor: { depth: 0, oldest: undefined },
    reading: Promise.resolve(),
    next: null,
  }
  timeline$.set({
    key,
    thread,
    threadFrom: within?.id ?? 0,
    chat: known,
    messages: [],
    next: '',
    missingNewest: false,
    loading: false,
    error: '',
    target: 0,
    seeking: target > 0,
  })
  const opened = session
  await whileLoading(async () => {
    await reloadTimeline()
    const open = () => session === opened
    if (target && (returning || !thread)) {
      const isTarget = (message: ChatMessage) => message.id === target
      let at = timeline$.messages.peek().findIndex(isTarget)
      if (at < 0) {
        // Count how far back it is, and then show everything up to there.
        let seen = timeline$.messages.peek().length
        let next = timeline$.next.peek()
        for (let pages = 0; at < 0 && next && pages < TARGET_PAGES; pages++) {
          const page = await readPage(key, thread, next, MAX_PAGE)
          if (!open()) return
          const index = page.messages.findIndex(isTarget)
          if (index >= 0) at = seen + index
          seen += page.messages.length
          next = page.next
        }
        if (at >= 0) await reloadTimeline(at + PAGE)
      }
      if (!open()) return
      if (returning) timeline$.seeking.set(false)
      else {
        if (timeline$.messages.peek().some(isTarget)) timeline$.assign({ target, seeking: false })
        else showToast(chatText('notFound'), 'error')
        return
      }
    }
    await fillIn(opened)
  })
}

/** Get what an open chat should show at once and isn't here. */
async function fillIn({ key, thread }: Session) {
  if (isPaused(chatOf(key).account_id)) return
  const open = () => session?.key === key && session.thread === thread
  if (thread) {
    // What is here is shown meanwhile. Some of it may be missing without a
    // sign of it.
    await invoke('chat.fetch', { ...chatOf(key), thread })
    if (open()) await reloadTimeline()
    return
  }
  if (open() && timeline$.missingNewest.peek()) await fetchMissing(key, 0)
  // A first sync brings each chat's last message only.
  const messages = timeline$.messages.peek()
  const oldest = messages.at(-1)
  if (open() && messages.length < SCREENFUL && oldest?.missing_before) await fetchMissing(key, oldest.id)
}

/** The user moved on from looking for a message that isn't there. */
export function stopSeeking() {
  if (timeline$.seeking.peek() && !timeline$.loading.peek()) timeline$.seeking.set(false)
}

/** Let go of the chat that was open. */
export function forgetOpenChat() {
  chats$.assign({ selected: '', members: '', searching: '' })
  session = null
  timeline$.assign({
    key: '',
    thread: '',
    threadFrom: 0,
    chat: null,
    messages: [],
    next: '',
    loading: false,
    error: '',
    target: 0,
    seeking: false,
  })
}

/** Whether there is anything older to show or fetch. */
export const hasOlder = (messages: ChatMessage[], next: string) => !!next || !!messages.at(-1)?.missing_before

export function loadOlder() {
  return whileLoading(async (key) => {
    const messages = timeline$.messages.peek()
    if (timeline$.next.peek()) await reloadTimeline(messages.length + PAGE)
    else if (messages.at(-1)?.missing_before) await fetchMissing(key, messages.at(-1)!.id)
  })
}

/** Fill the hole right before a message; 0 for the one at the end. */
export function loadMissing(before: number) {
  return whileLoading((key) => fetchMissing(key, before))
}

/** The newest message a chat can be read up to: one still being sent has no
 *  place in it yet. */
const newestOf = (messages: ChatMessage[]) => messages.find(({ state }) => state === 'ok' || state === 'undecryptable')

/** Mark what columns or a smart folder list read, without opening it. */
export async function markChatsRead(sources: ChatSource[]) {
  if (!sources.some(({ accountId }) => isChatSource(accountId))) return
  let failed = false
  let chats = chatsOf(sources)
  if (chats$.archived.peek() || !chats$.list.peek()) {
    // Only the archived ones are at hand then, or none yet.
    try {
      const { chats: list, folders } = await invoke<ChatList>('chat.list', { archived: false })
      chats = [...new Set(sources.flatMap((source) => chatsIn(source, list, folders ?? [])))]
    } catch (error) {
      console.error(error)
      failed = true
    }
  }
  // One by one: a service may turn away who asks for much at once.
  for (const chat of chats) {
    if (!chat.unread || chat.invited || isPaused(chat.account_id)) continue
    const key = chatKey(chat)
    const read = () => readPage(key, '', '', PAGE)
    try {
      let page = await read()
      if (page.missing_newest) {
        await invoke('chat.fetch', { ...chatOf(key), before: 0 })
        page = await read()
      }
      const newest = newestOf(page.messages)
      if (newest) await invoke('chat.markRead', { account_id: chat.account_id, message_id: newest.id })
    } catch (error) {
      console.error(error)
      failed = true
    }
  }
  if (failed) showToast(t('notification.markReadFailed'), 'error')
}

/** Tell the service that the open chat is read up to its newest message. */
export function markOpenChatRead() {
  const chat = timeline$.chat.peek()
  // A thread isn't all there is to read.
  if (!chat?.unread || timeline$.thread.peek() || isPaused(chat.account_id)) return
  const newest = newestOf(timeline$.messages.peek())
  if (newest) void invoke('chat.markRead', { account_id: chat.account_id, message_id: newest.id }).catch(console.error)
}

/** Send a command about the open chat or a message in it, and show the outcome
 *  at once. Whether it was accepted. */
export async function chatCommand(command: string, params: Record<string, unknown>): Promise<boolean> {
  try {
    await invoke(command, params)
  } catch (error) {
    showToast(errorMessage(error, command), 'error')
    return false
  }
  // Not waited for: the command is done, however busy the chat.
  void refreshTimeline()
  return true
}

/** Find messages in one account's chats, in all with an empty `account_id`, or
 *  only in the chat `chat_id`. */
export function searchChats(query: string, account_id: string, chat_id = 0): Promise<ChatHits> {
  return invoke<ChatHits>('chat.search', { query, account_id, ...(chat_id && { chat_id }) })
}

/** Whether a chat has messages to search: one the user hasn't joined has none. */
export const isSearchable = (chat: Chat | null | undefined) => !!chat && !chat.invited

/** Search the open chat. False if there is none, or only a thread of it. */
export function openChatSearch(): boolean {
  const key = chats$.selected.peek()
  const chat = timeline$.chat.peek() ?? chats$.list.peek()?.find((chat) => chatKey(chat) === key)
  if (!key || timeline$.thread.peek() || !isSearchable(chat)) return false
  chats$.searching.set(key)
  chats$.searchFocus.set(chats$.searchFocus.peek() + 1)
  return true
}

/** Change where a chat is listed, or whether it is announced. */
export function setChat(chat: Chat, change: { muted?: boolean; pinned?: boolean; archived?: boolean }) {
  void chatCommand('chat.set', { account_id: chat.account_id, chat_id: chat.id, ...change }).then(loadChats)
}

/** Leave a chat once the user agrees. */
export async function confirmLeaveChat(chat: Chat) {
  const confirmed = await confirmAction({
    title: chatText('leave'),
    message: chatText('confirmLeave', { name: chat.title || chatText('unknown') }),
    confirmLabel: chatText('leave'),
    tone: 'danger',
  })
  if (!confirmed) return
  if (!(await chatCommand('chat.leave', { account_id: chat.account_id, chat_id: chat.id }))) return
  dropChats((key) => key === chatKey(chat))
  await loadChats()
}

/** Join a chat by its address or a link to it, or begin one with a person by
 *  theirs, and open it. False for a space, which isn't one. */
export async function joinChat(account_id: string, address: string): Promise<boolean> {
  const { chat_id } = await invoke<ChatJoined>('chat.join', { account_id, address })
  await loadChats()
  if (chat_id) void openChat({ account_id, id: chat_id })
  return !!chat_id
}

/** Whether a chat has members to list: those of a channel only its admins see. */
export const hasMembers = (chat: Chat) =>
  chat.kind === 'group' && chat.joined && !chat.invited && !isPaused(chat.account_id)

/** List a chat's members beside it, with `open` to show the chat itself unless
 *  it is on screen. */
export function showMembers(chat: Chat, open: (chat: Chat) => unknown) {
  const key = chatKey(chat)
  if (chatOnScreen() !== key) void open(chat)
  chats$.members.set(key)
}

/** Show the chat with somebody, and begin it if there is none. */
export async function writeToPerson({ account_id, actor }: Person): Promise<void> {
  const { chat_id } = await invoke<ChatJoined>('chat.writeTo', { account_id, actor })
  await loadChats()
  void openChat({ account_id, id: chat_id })
}

/** Join a chat this account was invited to, or turn it down. */
export async function answerInvitation(chat: Chat, accept: boolean) {
  const params = { account_id: chat.account_id, chat_id: chat.id, accept }
  if (!(await chatCommand('chat.answerInvitation', params))) return
  await loadChats()
  // A space is no chat once joined.
  const gone = !accept || !chats$.list.peek()?.some((other) => chatKey(other) === chatKey(chat))
  if (gone) dropChats((key) => key === chatKey(chat))
}

/** Take up a chat that a stranger began, or delete it and maybe hear nothing
 *  from them again. */
export async function answerRequest(chat: Chat, answer: 'accept' | 'delete' | 'block') {
  if (answer !== 'accept') {
    const group = chat.kind !== 'direct'
    const [message, confirm]: [ChatLabel, ChatLabel] =
      answer === 'block'
        ? ['confirmBlockRequest', 'blockRequest']
        : group
          ? ['confirmLeaveRequest', 'leaveRequest']
          : ['confirmDeleteRequest', 'deleteRequest']
    const confirmed = await confirmAction({
      title: chatText(confirm),
      message: chatText(message, { name: chat.title || chatText('unknown') }),
      confirmLabel: chatText(confirm),
      tone: 'danger',
    })
    if (!confirmed) return
  }
  const { account_id, id: chat_id } = chat
  const accept = answer === 'accept'
  if (!(await chatCommand('chat.answerInvitation', { account_id, chat_id, accept, block: answer === 'block' }))) return
  if (!accept) dropChats((key) => key === chatKey(chat))
  await loadChats()
}

/** Open the add-account dialog at a chat service, `returning` to sign in again
 *  to an account there. */
export function addChatAccount(service: string, returning = false) {
  chats$.assign({ adding: service, returning })
  ui$.setupOpen.set(true)
}

/** Show one account's chats in the main pane, or with an empty id everybody's,
 *  as the rail's calendar item does the calendar. */
export function openChats(accountId = '') {
  if (accountId !== chats$.account.peek()) {
    chats$.assign({ account: accountId, folder: '', requests: false })
    if (chats$.archived.peek()) showArchivedChats(false)
  }
  const current = compose$.currentChat.peek()
  if (accountId && current && chatOf(current).account_id !== accountId) closeCurrentChat()
  if (isNarrowWindow()) ui$.contactsOpen.set(false)
  ui$.calendarOpen.set(false)
  ui$.scheduledOpen.set(false)
  ui$.chatsOpen.set(true)
  ui$.chatBeside.set(false)
  syncOpenChat()
}

const CHAT_THREAD = 'meron-chat#'

/** Open the chat whose notification was clicked. False for one of mail. */
export function openNotifiedChat(threadId: string): boolean {
  if (!threadId.startsWith(CHAT_THREAD)) return false
  const [account_id, id] = threadId.slice(CHAT_THREAD.length).split('#')
  // A board stays, with the chat beside it, as for mail, where there is room
  // for both.
  if (kanban$.activeBoardId.peek() && !ui$.chatsOpen.peek() && !isNarrowWindow()) {
    const chat = { account_id, id: Number(id) }
    leaveMainViews({ keepCurrent: true })
    makeRoomBeside(chat)
    // At its newest message, also in a tab left further back.
    void openChat(chat)
    return true
  }
  // Among all chats it is there too.
  openChats(ui$.chatsOpen.peek() && !chats$.account.peek() ? '' : account_id)
  void openChat({ account_id, id: Number(id) })
  return true
}

/** Change how Meron treats an account, on this computer only. */
export async function setChatAccount(account_id: string, change: Omit<ChatSetAccountParams, 'account_id'>) {
  await chatCommand('chat.setAccount', { account_id, ...change })
  await loadChatAccounts()
}

export async function signOutOfChat(accountId: string, anyway: boolean) {
  await invoke('chat.signOut', { account_id: accountId, anyway })
  dropChats((key) => chatOf(key).account_id === accountId)
  forgetAttachments(accountId)
  forgetDrafts(accountId)
  await Promise.all([loadChatAccounts(), loadChats()])
  if (!chats$.accounts.peek().length) ui$.chatsOpen.set(false)
}

/** The same once the user agrees. */
export async function confirmSignOutOfChat(account: ChatAccount) {
  const service = serviceName(account.service)
  const confirmed = await confirmAction({
    title: chatText('signOut'),
    message: chatText('confirmSignOut', { name: account.name, service }),
    confirmLabel: chatText('signOut'),
    tone: 'danger',
  })
  if (!confirmed) return
  chats$.leaving[account.id].set(true)
  try {
    await signOutOfChat(account.id, false)
  } catch (error) {
    // Leaving a session open there is for the user to decide.
    const anyway = await confirmAction({
      title: chatText('signOut'),
      message: chatText('signOutFailed', { service, error: errorMessage(error, '') }),
      confirmLabel: chatText('removeAnyway'),
      tone: 'danger',
    })
    if (anyway) await signOutOfChat(account.id, true).catch((failure) => showToast(errorMessage(failure, ''), 'error'))
  } finally {
    chats$.leaving[account.id].delete()
  }
}

/** Follow what happens in the accounts, for as long as the app runs. */
export function watchChats() {
  const eventsOn = (window as any).runtime?.EventsOn
  const typingTimers = new Map<string, ReturnType<typeof setTimeout>>()
  const stopTyping = (key: string) => {
    clearTimeout(typingTimers.get(key))
    typingTimers.delete(key)
    chats$.typing[key].delete()
  }
  const reload = () => {
    void loadChatAccounts()
    void loadChats()
  }
  const offChanged = eventsOn?.('chat.changed', (detail: { account_id: string; chat_ids: number[] }) => {
    reload()
    chats$.changes.set((count) => count + 1)
    const { account_id, chat_ids } = detail
    // What was being typed has likely arrived.
    for (const id of chat_ids) stopTyping(chatKey({ account_id, id }))
    const open = chatOf(timeline$.key.peek())
    if (open.account_id === account_id && (!chat_ids.length || chat_ids.includes(open.chat_id))) void refreshTimeline()
  })
  // By any window: this one may have read the draft before that.
  const offSaved = eventsOn?.('chat.draftSaved', (saved: { account_id: string; chat_id: number }) => {
    const { key, thread } = timeline$.peek()
    const open = chatKey({ account_id: saved.account_id, id: saved.chat_id }) === key
    if (open && isWritten(draftKey(key, thread))) return
    void loadChats()
    if (open) void refreshTimeline()
  })
  const offTyping = eventsOn?.('chat.typing', (detail: { account_id: string; chat_id: number; name: string }) => {
    const key = chatKey({ account_id: detail.account_id, id: detail.chat_id })
    clearTimeout(typingTimers.get(key))
    chats$.typing[key].set(detail.name)
    typingTimers.set(
      key,
      setTimeout(() => stopTyping(key), TYPING_MS),
    )
  })
  const offRefused = eventsOn?.('chat.refused', ({ text, reason }: { text: string; reason: string }) =>
    showToast(text ? chatText('editRefused', { text, reason }) : chatText('refused', { reason }), 'error'),
  )
  const offReady = eventsOn?.('ready', () => {
    reload()
    // One in a tab since the last time, which there was nothing to ask about yet.
    if (timeline$.error.peek()) void refreshTimeline()
  })
  // On a server: what happened while its events didn't come is only in its answers.
  const offOpened = eventsOn?.(STREAM_OPENED_EVENT, () => {
    reload()
    chats$.changes.set((count) => count + 1)
    if (timeline$.key.peek()) void refreshTimeline()
  })
  reload()
  const offShown = observe(() => {
    chatOnScreen()
    queueMicrotask(syncOpenChat)
  })
  // The same chat may be open in another window, where the user goes on.
  const handOver = () => void handOverDrafts().then(loadChats)
  const takeOver = () => {
    if (timeline$.key.peek()) void refreshTimeline()
    void loadChats()
  }
  window.addEventListener('blur', handOver)
  window.addEventListener('focus', takeOver)
  window.addEventListener('pagehide', saveDrafts)
  return () => {
    window.removeEventListener('blur', handOver)
    window.removeEventListener('focus', takeOver)
    window.removeEventListener('pagehide', saveDrafts)
    offShown()
    offChanged?.()
    offSaved?.()
    offTyping?.()
    offRefused?.()
    offReady?.()
    offOpened?.()
    typingTimers.forEach((timer) => clearTimeout(timer))
  }
}
