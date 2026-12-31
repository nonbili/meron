import { threadWindowSession } from '../lib/windowSession'
import { standaloneCompose } from '../lib/composeWindow'
import { forgetThreadView, restoreThreadView, snapshotThreadView } from './threadView'
import { arrayMove } from '@dnd-kit/sortable'
import { t } from '../lib/i18n'
import { isNarrowWindow } from '../lib/useNarrowWindow'
import type { ComposeDraft, Message, MessageTab } from '../types'
import { invoke } from '../lib/bridge'
import { persistableAttachments } from '../lib/composerMedia'
import { composeAttachmentsLoading } from './composeSessions'
import { CONVERSATION_PAGE_SIZE } from '../lib/pagination'
import { leaveMainViews, ui$, showToast, showUndoToast } from './ui'
import { contextualErrorMessage } from '../lib/errors'
import { draftSaveErrorMessage } from '../lib/draftSaveErrors'
import { inlineRichStyles, prepareInlineImages } from '../components/composer/composerHelpers'
import { accounts$, accountIdentities } from './accounts'
import { findLocalThread, mergeRefreshedThreadMessages, normalizeMessageId } from './mail'
import { mail$ } from './mailState'
import { isLocalSendId } from './pendingSends'
import { ensureThreadData } from './threadData'
import { isBodyBlankWithoutSignature } from '../lib/signature'
import { closeCurrentConversation, kanban$ } from './kanban'
import { settings$ } from './settings'
import { resolveConversationMode, revealRemote, thread$ } from './thread'
import {
  closeComposeSession,
  forgetComposeSession,
  getComposeSession,
  pruneComposeSessions,
  setDraftUnsaved,
  type SavedDraft,
  trackDraftSave,
} from './composeSessions'
import {
  loadPersistedTabs,
  compose$,
  COMPOSE_TABS_KEY,
  newDraftMessageId,
  TAB_VIEW_KEY,
  type PersistedComposeTab,
  type PersistedMailTab,
} from './composeState'
import { discardClosedDraft } from './quickReply'
import { withSignatureForAccount } from './compose'
import { hasDefaultReplyTo, withDefaultsForAccount, withoutAddedDefaults } from '../lib/composeDefaults'
import { composedContent } from './composeQuote'
import { draftIdOfFailedSave, saveComposedDraft } from './composeSend'

// Return to the Current conversation tab, restoring the thread it was showing
// before a thread tab took over selectedThread.
export function activateConversationTab() {
  ui$.selectedThread.set(compose$.conversationThread.peek())
  compose$.activeTab.set('')
}

// Activation trail of tab ids ("" = Current), oldest first. Closing the active
// tab walks this back to the tab you were on before opening it — e.g. opening a
// message in a new tab from a thread tab and closing it returns to that thread
// tab, not whatever happens to sit next in the strip.
const tabHistory: string[] = []
compose$.activeTab.onChange(({ value }) => {
  // Collapse immediate repeats so re-activating the current tab is a no-op.
  if (tabHistory[tabHistory.length - 1] === value) return
  tabHistory.push(value)
  if (tabHistory.length > 50) tabHistory.shift()
})

// Drop the closed tab from the trail, then return the most recent entry that's
// still a live tab (or "" for Current). Pops dead entries as it goes.
function popToPreviousTab(closedId: string, remaining: MessageTab[]): string {
  for (let i = tabHistory.length - 1; i >= 0; i--) {
    if (tabHistory[i] === closedId) tabHistory.splice(i, 1)
  }
  while (tabHistory.length > 0) {
    const candidate = tabHistory[tabHistory.length - 1]
    if (candidate === '' || remaining.some((tab) => tab.id === candidate)) return candidate
    tabHistory.pop()
  }
  return ''
}

// Recover auxiliary editor buffers into the main session after a restart.
export async function restoreThreadWindowDrafts() {
  if (threadWindowSession || standaloneCompose) return
  const keys = Array.from({ length: localStorage.length }, (_, i) => localStorage.key(i)).filter(
    (key): key is string => !!key && /^meron-thread-.+-(tabs|view)$/.test(key),
  )
  let sessions: string[]
  try {
    sessions = await invoke<string[]>('threadWindow.sessions')
  } catch {
    return
  }
  if (!Array.isArray(sessions)) return
  for (const key of keys) {
    const [, session, kind] = key.match(/^meron-thread-(.+)-(tabs|view)$/)!
    if (sessions.includes(session)) continue
    if (kind === 'view') {
      if (localStorage.getItem(key.replace(/-view$/, '-tabs')) === null) localStorage.removeItem(key)
      continue
    }
    const recovered = loadPersistedTabs(key).filter((tab) => tab.compose)
    const current = compose$.tabs.peek()
    const held = new Set(
      current.flatMap((tab) => (tab.compose ? [normalizeMessageId(tab.compose.draftMessageId)] : [])),
    )
    const extra = recovered.filter((tab) => !held.has(normalizeMessageId(tab.compose!.draftMessageId)))
    if (extra.length) compose$.tabs.set([...current, ...extra])
    try {
      const persisted = loadPersistedTabs(COMPOSE_TABS_KEY)
      if (
        recovered.every((tab) =>
          persisted.some(
            (saved) =>
              saved.compose &&
              normalizeMessageId(saved.compose.draftMessageId) === normalizeMessageId(tab.compose!.draftMessageId),
          ),
        )
      ) {
        localStorage.removeItem(key)
        localStorage.removeItem(key.replace(/-tabs$/, '-view'))
      }
    } catch {
      /* Leave the recovery buffer intact if storage is unavailable. */
    }
  }
}

// Persist the tabs on every tab change. A compose draft keeps its attachments
// as references to their files (composer_media.go), so on boot the tabs come
// back with them. Thread and reader tabs are stored as references.
const threadTabScopes = (tabs: MessageTab[]) =>
  new Set(tabs.filter((tab) => tab.kind === 'thread').map((tab) => `${tab.id}:${tab.threadId}`))
// Off once signed out of the web version: nothing may be written back.
let persisting = true
const PERSISTED_TABS = /^meron-(compose-tabs|tab-view|standalone-compose-(tabs|view)|thread-.+-(tabs|view))$/

/** Removes the tabs kept in this browser, drafts included, for signing out. */
export function forgetPersistedTabs() {
  persisting = false
  try {
    const keys = Array.from({ length: localStorage.length }, (_, i) => localStorage.key(i))
    for (const key of keys) if (key && PERSISTED_TABS.test(key)) localStorage.removeItem(key)
  } catch {
    // No storage, so nothing kept.
  }
}
let knownTabs = new Set(compose$.tabs.peek().map((tab) => tab.id))
let previousThreadTabScopes = threadTabScopes(compose$.tabs.peek())
compose$.tabs.onChange(({ value: tabs }) => {
  const scopes = threadTabScopes(tabs)
  for (const key of previousThreadTabScopes) if (!scopes.has(key)) forgetThreadView(key)
  previousThreadTabScopes = scopes

  // A message started here, which its first autosave hasn't written yet.
  for (const { id, compose } of tabs)
    if (!knownTabs.has(id) && compose?.draftMessageId?.startsWith('local-draft-')) setDraftUnsaved(id, true)
  knownTabs = new Set(tabs.map((tab) => tab.id))
  pruneComposeSessions(knownTabs)
  if (!persisting) return
  const persisted = tabs.flatMap<PersistedComposeTab | PersistedMailTab>((t) => {
    if (t.kind !== 'compose') {
      const {
        id,
        kind,
        messageId,
        threadId,
        accountId,
        folderId,
        columnKey,
        subject,
        from,
        fromAddr,
        feedIcon,
        chatId,
      } = t
      return [
        {
          id,
          kind,
          messageId,
          threadId,
          accountId,
          folderId,
          columnKey,
          subject,
          from,
          fromAddr,
          feedIcon,
          viewMode: t.viewMode,
          chatId,
        },
      ]
    }
    if (!t.compose) return []
    // Text of encrypted mail never goes to localStorage (plain files on disk):
    // neither text from encrypted mail nor a message being written encrypted.
    // Such a draft is autosaved encrypted to Drafts, so it comes back from
    // there rather than with the tabs.
    if (t.compose.sensitiveSource || t.compose.decryptedInBody || t.compose.encryptedDraft || t.compose.encrypt)
      return []
    const attachments = persistableAttachments(t.compose.attachments)
    // Complete only once the draft's own attachments are in: until then
    // recovery takes the server copy's.
    const attachmentsKept = !composeAttachmentsLoading(t.id)
    return [{ id: t.id, subject: t.subject, compose: { ...t.compose, attachments, attachmentsKept } }]
  })
  try {
    localStorage.setItem(COMPOSE_TABS_KEY, JSON.stringify(persisted))
  } catch {
    // localStorage quota exceeded — drop silently.
  }
})

function persistTabView() {
  if (!persisting) return
  try {
    localStorage.setItem(
      TAB_VIEW_KEY,
      JSON.stringify({
        activeTab: compose$.activeTab.peek(),
        conversationThread: compose$.conversationThread.peek(),
      }),
    )
  } catch {
    // localStorage quota exceeded — drop silently.
  }
}
compose$.activeTab.onChange(persistTabView)
compose$.conversationThread.onChange(persistTabView)

// Keep reader snapshots in sync with the loaded conversation: the body when
// background fetching completes, and the read and star flags whenever they
// change there, so the tab's menu still toggles the right way once that
// conversation is no longer loaded.
mail$.messages.onChange(({ value: messages }) => {
  const byId = new Map(messages.map((message) => [message.id, message]))
  for (const [index, tab] of compose$.tabs.peek().entries()) {
    if (tab.kind !== 'reader') continue
    const message = byId.get(tab.messageId)
    if (!message) continue
    if (tab.bodyMissing && !message.body_missing) {
      compose$.tabs[index].assign({
        body: message.body,
        bodyHtml: message.body_html,
        bodyMissing: false,
        attachments: message.attachments,
        // The bottom bar forwards from this: without the body it would send
        // an empty forward with none of the attachments the reader now shows.
        message,
      })
    } else if (tab.message && (tab.message.unread !== message.unread || tab.message.starred !== message.starred)) {
      compose$.tabs[index].assign({ message: { ...tab.message, unread: message.unread, starred: message.starred } })
    }
  }
})

// Open a single message in its own reader tab. The HTML is already on the
// message (shipped with threadRead), so this is instant — no fetch. Re-opening
// an already-open message just re-activates its tab.
// What the tab strip's avatar needs, as ThreadListItem draws it: a feed item
// shows its feed's icon rather than resolving the sender address.
function tabAvatar(message: Message): Pick<MessageTab, 'fromAddr' | 'feedIcon'> {
  if (message.feed_url) return { feedIcon: message.feed_icon }
  return { fromAddr: message.from_addr }
}

function readerTab(message: Message): MessageTab {
  const account = accounts$.get().find((acc) => acc.id === message.account_id)
  const preferHtml = account?.conversation_html ?? true
  return {
    id: message.id,
    kind: 'reader',
    messageId: message.id,
    threadId: message.thread_id,
    // Carried so the tab can resolve this message's remote-content policy.
    accountId: message.account_id,
    revealRemote: !!thread$.revealedRemote.peek()[message.id],
    // Snapshotted at open time: the From address alone misses an alias or a
    // send still in flight (the same rule useMessageView applies in the
    // conversation).
    outgoing:
      !!message.send_status ||
      message.outgoing === true ||
      (!!account &&
        accountIdentities(account).some(
          (identity) => identity.email.trim().toLowerCase() === message.from_addr.trim().toLowerCase(),
        )),
    subject: message.subject || '(no subject)',
    from: message.from_name || message.from_addr,
    ...tabAvatar(message),
    fromRaw: message.from_name ? `${message.from_name} <${message.from_addr}>` : message.from_addr,
    to: message.to,
    cc: message.cc,
    bcc: message.bcc,
    replyTo: message.reply_to,
    date: message.date,
    body: message.body,
    bodyHtml: message.body_html,
    bodyMissing: message.body_missing,
    attachments: message.attachments,
    viewMode: message.body_html && preferHtml ? 'html' : 'plain',
    message,
  }
}

export function openMessageTab(message: Message) {
  if (isNarrowWindow()) ui$.contactsOpen.set(false)
  const existing = compose$.tabs.get().find((tab) => tab.messageId === message.id)
  if (existing) {
    compose$.activeTab.set(existing.id)
    return
  }
  const tab = readerTab(message)
  compose$.tabs.push(tab)
  compose$.activeTab.set(tab.id)
}

// Put the persisted view back on screen. Call once at boot, after the kanban
// session: a board's conversation is its open card. The conversation behind a
// reader or compose tab stays unloaded until the user returns to it, so
// restoring never reads a thread that isn't on screen.
export function restoreTabSession() {
  const onBoard = !!kanban$.activeBoardId.peek()
  if (onBoard) {
    compose$.conversationThread.set(kanban$.paneThreadId.peek())
  } else {
    kanban$.paneThreadId.set('')
    kanban$.paneColumnKey.set('')
  }
  const active = compose$.tabs.peek().find((tab) => tab.id === compose$.activeTab.peek())
  const conversation = compose$.conversationThread.peek()
  if (active?.kind === 'thread') ui$.selectedThread.set(active.threadId)
  else if (!active && conversation) ui$.selectedThread.set(conversation)
  else if (!active) closeCurrentConversation()
  if (compose$.activeTab.peek() || conversation) ui$.mobilePane.set('conversation')
  void reconcileRestoredTabs()
}

async function restoredThreadPage(threadId: string, cursor: string) {
  return invoke<{ messages: Message[]; next_cursor?: string }>('mail.threadRead', {
    thread_id: threadId,
    limit: CONVERSATION_PAGE_SIZE,
    ...(cursor ? { before_cursor: cursor } : {}),
  })
}

// Check each restored conversation against the mailbox, one at a time: anything
// deleted or moved while the app was closed closes, and reader tabs get their
// bodies back. A failed read proves nothing (offline, say), so it closes nothing.
async function reconcileRestoredTabs() {
  const threadIds = new Set(
    compose$.tabs
      .peek()
      .filter((tab) => tab.kind === 'thread' || tab.kind === 'reader')
      .map((tab) => tab.threadId),
  )
  if (compose$.conversationThread.peek()) threadIds.add(compose$.conversationThread.peek())
  for (const threadId of threadIds) {
    try {
      const wanted = new Set(
        compose$.tabs
          .peek()
          .filter((tab) => tab.kind === 'reader' && tab.threadId === threadId)
          .map((tab) => tab.messageId),
      )
      const found = new Map<string, Message>()
      const cursors = new Set<string>()
      let cursor = ''
      let empty = true
      do {
        cursors.add(cursor)
        const page = await restoredThreadPage(threadId, cursor)
        if (page.messages.length > 0) empty = false
        for (const message of page.messages) if (wanted.has(message.id)) found.set(message.id, message)
        cursor = page.next_cursor ?? ''
      } while (cursor && !cursors.has(cursor) && found.size < wanted.size)

      const tabs = compose$.tabs.peek()
      closeMessageTabs(
        tabs
          .filter((tab) => tab.threadId === threadId && (empty || (tab.kind === 'reader' && !found.has(tab.messageId))))
          .map((tab) => tab.id),
      )
      if (empty && compose$.conversationThread.peek() === threadId) closeCurrentConversation()
      for (const [index, tab] of compose$.tabs.peek().entries()) {
        const message = tab.kind === 'reader' ? found.get(tab.messageId) : undefined
        if (message) compose$.tabs[index].assign({ ...readerTab(message), viewMode: tab.viewMode })
      }
    } catch (error) {
      console.error('restoring tab failed', error)
    }
  }
}

/** Whether a conversation may open in a tab of its own. Off in Settings, every
 *  conversation shows in Current, one at a time. A thread window's tabs are
 *  its own, and stay. */
export function conversationTabsEnabled() {
  return !!threadWindowSession || settings$.conversationTabs.peek()
}

// Show a conversation in Current rather than in a tab of its own, as a pick in
// a list does. On a board Current is the open card: a caller that knows the
// card's column sets it after (see setKanbanPaneCard).
function showInCurrent(threadId: string) {
  const toCurrent = showPickedThread(threadId)
  if (!toCurrent) return false
  // Set even when selectedThread was this thread already, which the mirror
  // into conversationThread skips.
  compose$.conversationThread.set(threadId)
  if (kanban$.activeBoardId.peek() && kanban$.paneThreadId.peek() !== threadId) {
    kanban$.paneThreadId.set(threadId)
    kanban$.paneColumnKey.set('')
  }
  return true
}

// Open a conversation itself as a tab. The tab stores enough thread metadata to
// render even when the current mailbox/rail selection does not contain it.
// `first` puts a new tab at the start of the strip, where Current sits. With
// conversation tabs off it shows in Current instead; returns whether it did.
export function openThreadTab(thread: Message, { first = false } = {}): boolean {
  if (isNarrowWindow()) ui$.contactsOpen.set(false)
  // The conversation shows in the mail pane, which the calendar replaces —
  // even when its tab is the active one already, so no tab change says so.
  leaveMainViews({ keepCurrent: true })
  if (!first && !conversationTabsEnabled()) return showInCurrent(thread.thread_id)
  const id = `thread-${thread.thread_id}`
  const existing = compose$.tabs.get().find((tab) => tab.id === id)
  // The conversation in Current gets a tab of its own: it moves there, as a
  // keep does, rather than showing twice (see spec/tabs.json).
  if (!existing && !first && !threadWindowSession && currentConversationThread() === thread.thread_id) {
    promoteCurrent(thread)
    return false
  }
  if (!existing) {
    const tab = threadTab(thread)
    if (first) compose$.tabs.unshift(tab)
    else compose$.tabs.push(tab)
  }
  // Activate the tab before retargeting selectedThread so the conversationThread
  // mirror skips this change and the Current tab keeps its own thread.
  compose$.activeTab.set(id)
  ui$.selectedThread.set(thread.thread_id)
  ui$.mobilePane.set('conversation')
  return false
}

export function threadTab(thread: Message): MessageTab {
  return {
    id: `thread-${thread.thread_id}`,
    kind: 'thread',
    messageId: '',
    threadId: thread.thread_id,
    accountId: thread.account_id,
    folderId: thread.folder_id,
    subject: thread.subject || '(no subject)',
    from: thread.from_name || thread.from_addr,
    ...tabAvatar(thread),
    body: '',
    viewMode: 'plain',
  }
}

// The conversation the Current tab shows: on a board the open card, elsewhere
// the one picked in the list.
export function currentConversationThread() {
  return kanban$.activeBoardId.peek() ? kanban$.paneThreadId.peek() : compose$.conversationThread.peek()
}

// Show a conversation picked in a list. One kept in a tab of its own shows
// there, never twice; any other shows in Current. Returns whether it went to
// Current.
export function showPickedThread(threadId: string) {
  const kept = compose$.tabs.peek().find((tab) => tab.kind === 'thread' && tab.threadId === threadId)
  if (!kept) ui$.chatBeside.set(false)
  // Leave any open tab first so the selectedThread retarget is recorded as the
  // Current tab's thread (conversationThread) rather than skipped.
  compose$.activeTab.set(kept?.id ?? '')
  ui$.selectedThread.set(threadId)
  ui$.mobilePane.set('conversation')
  return !kept
}

// Keep the conversation Current shows, as a double click does in VS Code: it
// becomes a tab of its own in Current's place, and the next pick in a list
// opens a new Current. A thread window's Current is the window's own
// conversation and stays. With conversation tabs off there is nothing to keep.
export async function keepCurrentTab() {
  if (threadWindowSession || !conversationTabsEnabled()) return
  const threadId = currentConversationThread()
  if (!threadId) return
  const messages = ensureThreadData(threadId).messages.peek()
  let thread = findLocalThread(threadId) ?? newestMessage(messages)
  let read: Message[] = []
  if (!thread) {
    // Not loaded here (Current behind another tab since a restart, on a thread
    // from another folder): read it first.
    const activeTab = compose$.activeTab.peek()
    try {
      read = (await readThroughMessage(threadId, '')).messages
    } catch (error) {
      showToast(error instanceof Error ? error.message : t('compose.toast.couldNotOpenNotificationThread'), 'error')
      return
    }
    // The user moved on while it was read: what Current or the strip shows now
    // is theirs, and the keep no longer applies to it.
    if (currentConversationThread() !== threadId || compose$.activeTab.peek() !== activeTab) return
    thread = newestMessage(read)
    if (!thread) {
      showToast(t('compose.toast.couldNotOpenNotificationThread'), 'error')
      return
    }
  }
  promoteCurrent(thread)
  // Seed the conversation so a reply has its Message-ID at once (see
  // openThreadTabById).
  if (read.length > 0 && ui$.selectedThread.peek() === threadId) mail$.messages.set(read)
}

// Move the conversation in Current to a tab of its own in Current's place.
function promoteCurrent(thread: Message) {
  const threadId = thread.thread_id
  const tabId = `thread-${threadId}`
  // The reading position (scroll, opened messages) goes along with it.
  restoreThreadView(
    `${tabId}:${threadId}`,
    snapshotThreadView(
      threadId,
      ensureThreadData(threadId)
        .messages.peek()
        .map((message) => message.id),
    ),
  )
  // So does the board column it was opened from, which next and previous
  // step through.
  const columnKey = kanban$.paneColumnKey.peek()
  openThreadTab(thread, { first: true })
  if (columnKey) setThreadTabColumn(threadId, columnKey)
  if (!compose$.tabs.peek().some((tab) => tab.id === tabId)) return
  closeCurrentConversation()
}

/** Remember the board column a thread tab's card was opened from. */
export function setThreadTabColumn(threadId: string, columnKey: string) {
  const index = compose$.tabs.peek().findIndex((tab) => tab.kind === 'thread' && tab.threadId === threadId)
  if (index !== -1 && compose$.tabs[index].columnKey.peek() !== columnKey) compose$.tabs[index].columnKey.set(columnKey)
}

// A double click on a conversation in a list keeps it. Its first click showed
// it in Current, which openThreadTab then moves to a tab of its own, unless it
// was kept already or the click opened something else. With conversation tabs
// off it stays in Current.
export function keepThread(thread: Message) {
  if (!conversationTabsEnabled()) return
  openThreadTab(thread)
}

export function newestMessage(messages: Message[]): Message | null {
  return messages.reduce<Message | null>((newest, message) => {
    if (!newest) return message
    return message.date > newest.date ? message : newest
  }, null)
}

// Reads a conversation's newest page and, when `messageId` is not on it, older
// pages until it is. A jump only finds a message that is on screen.
async function readThroughMessage(threadId: string, messageId: string) {
  let messages: Message[] = []
  let cursor = ''
  const visited = new Set<string>()
  do {
    visited.add(cursor)
    const page = await restoredThreadPage(threadId, cursor)
    messages = [...(page.messages ?? []), ...messages]
    cursor = page.next_cursor ?? ''
  } while (messageId && !messages.some((message) => message.id === messageId) && cursor && !visited.has(cursor))
  return { messages, cursor }
}

// Seeds the pages read before the switch: the thread's load starts from them,
// and the jump is spent on the first render of this thread. Replies still
// sending are kept, as a refresh keeps them.
function seedJump(threadId: string, messageId: string, fetched: Message[], cursor: string): Message[] {
  const data = ensureThreadData(threadId)
  const current = data.messages.peek()
  // History already paged in further back than this read stays, with its
  // cursor, as it does when loadThread refreshes the newest page.
  const first = fetched[0]
  const older =
    cursor && first
      ? current.filter(
          (message) =>
            !isLocalSendId(message.id) && message.date <= first.date && !fetched.some((item) => item.id === message.id),
        )
      : []
  const messages = mergeRefreshedThreadMessages(current, [...older, ...fetched], threadId)
  if (older.length) cursor = data.cursor.peek()
  data.assign({ messages, cursor })
  if (ui$.selectedThread.peek() === threadId) {
    mail$.messages.set(messages)
    mail$.messagesCursor.set(cursor)
    mail$.messagesCursorThread.set(threadId)
  }
  if (messages.some((item) => item.id === messageId)) thread$.pendingScrollMessageId.set(messageId)
  return messages
}

/** Scroll the conversation already showing to `messageId` and expand it, paging
 *  its older history in first: a reader window asked to show another message. */
export async function jumpToMessage(threadId: string, messageId: string) {
  if (!threadId || !messageId) return
  const { messages, cursor } = await readThroughMessage(threadId, messageId)
  seedJump(threadId, messageId, messages, cursor)
}

/**
 * Open a thread in its own tab from an id alone — a notification tap, a task's
 * mail link, an MCP client's open_message. `notFoundMessage` is the toast for a
 * thread the read cannot find (deleted, expunged), since each caller knows what
 * the user was pointing at. With `messageId`, that message is scrolled to and
 * expanded.
 */
export async function openThreadTabById(
  threadId: string,
  notFoundMessage = t('compose.toast.couldNotOpenNotificationThread'),
  messageId = '',
) {
  if (!threadId) return
  if (isNarrowWindow()) ui$.contactsOpen.set(false)
  // The conversation shows in the mail pane, which the calendar replaces —
  // even when its tab is the active one already, so no tab change says so.
  leaveMainViews({ keepCurrent: true })
  const id = `thread-${threadId}`
  const existing = compose$.tabs.get().find((tab) => tab.id === id)
  if (existing && !messageId) {
    compose$.activeTab.set(id)
    ui$.selectedThread.set(threadId)
    ui$.mobilePane.set('conversation')
    return
  }

  try {
    const read = await readThroughMessage(threadId, messageId)
    const message = newestMessage(read.messages)
    if (!message) {
      showToast(notFoundMessage, 'error')
      return
    }
    const messages = messageId ? seedJump(threadId, messageId, read.messages, read.cursor) : read.messages
    // Opens the tab again if it was closed while the pages were read.
    openThreadTab(message)
    // Seed the conversation with the messages we just fetched so the reply target
    // (and its Message-ID) is available immediately. Without this, a reply sent
    // before the selectedThread effect re-fetches falls back to the thread card,
    // which carries no Message-ID, and the reply lands unthreaded.
    if (ui$.selectedThread.get() === message.thread_id) {
      mail$.messages.set(messages)
    }
  } catch (error) {
    showToast(error instanceof Error ? error.message : notFoundMessage, 'error')
  }
}

// Merge a partial draft into a compose tab, keeping the tab label in sync with
// the subject line.
export function updateComposeDraft(id: string, partial: Partial<ComposeDraft>) {
  compose$.tabs.set(
    compose$.tabs.get().map((tab) => {
      if (tab.id !== id || !tab.compose) return tab
      const compose = {
        ...tab.compose,
        ...withDefaultsForAccount(tab.compose, withSignatureForAccount(tab.compose, partial), accounts$.peek()),
      }
      const subject = partial.subject !== undefined ? partial.subject.trim() || t('notify.newMessage') : tab.subject
      return { ...tab, compose, subject }
    }),
  )
}

// Remove a tab once saves have drained; remote cleanup may still be running.
export function finishClosingMessageTab(id: string) {
  const tabs = compose$.tabs.get()
  const index = tabs.findIndex((tab) => tab.id === id)
  if (index === -1) return
  forgetComposeSession(id)
  const next = tabs.filter((tab) => tab.id !== id)
  compose$.tabs.set(next)
  if (compose$.activeTab.get() === id) {
    const chats = ui$.chatsOpen.peek()
    // It waited behind the chats view, where another chat stays on screen.
    if (chats && tabs[index].kind !== 'chat') {
      popToPreviousTab(id, next)
      // Before activeTab, so that Current keeps its own.
      ui$.selectedThread.set('')
      compose$.activeTab.set('')
      return
    }
    // The chats view has no place for mail.
    const others = chats ? next.filter((tab) => tab.kind === 'chat') : next
    const target = popToPreviousTab(id, others)
    const chatInCurrent = chats || ui$.chatBeside.peek()
    // Falling back to the Current tab needs a conversation to fall back to.
    // With none — a tab opened from tasks or a notification over an empty pane
    // — Current is not even offered in the strip (and in kanban view it would
    // close the pane), so hand over to a tab that's still open instead.
    const current = chatInCurrent ? compose$.currentChat.peek() : compose$.conversationThread.get()
    const fallback = !target && !current ? others.at(-1)?.id : ''
    const resolved = fallback || target
    const nextTab = resolved ? next.find((tab) => tab.id === resolved) : null
    if (!nextTab && chatInCurrent) {
      compose$.activeTab.set('')
      if (!chats) ui$.selectedThread.set('')
    } else if (!nextTab) {
      activateConversationTab()
      // Nothing left to show: a narrow window goes back to the list, since the
      // way back lives in the conversation's header.
      if (!currentConversationThread()) ui$.mobilePane.set('threads')
    } else if (nextTab.kind === 'thread') {
      compose$.activeTab.set(nextTab.id)
      ui$.selectedThread.set(nextTab.threadId)
    } else {
      compose$.activeTab.set(nextTab.id)
      if (nextTab.kind === 'chat') ui$.selectedThread.set('')
    }
  }
}

// Bring a closed compose tab back as it was, or go to the tab already holding
// that draft: it may have been reopened from Drafts in the meantime.
export function reopenComposeTab(tab: MessageTab, compose: ComposeDraft) {
  if (isNarrowWindow()) ui$.contactsOpen.set(false)
  // The composer opens in the mail pane, which the calendar replaces.
  leaveMainViews({ keepCurrent: true })
  const draftId = normalizeMessageId(compose.draftMessageId)
  const open = compose$.tabs
    .peek()
    .find((t) => t.id === tab.id || (t.compose && normalizeMessageId(t.compose.draftMessageId) === draftId))
  if (!open) compose$.tabs.set([...compose$.tabs.peek(), { ...tab, compose }])
  compose$.activeTab.set(open?.id ?? tab.id)
}

// Bring back a compose tab whose last save failed. The tab is the only copy of
// these edits, so it always comes back. If the draft was reopened from Drafts
// meanwhile, that tab holds an older copy under the same id: this one becomes a
// draft of its own, so neither can overwrite or discard the other.
export function restoreComposeTabAfterFailedSave(tab: MessageTab, compose: ComposeDraft) {
  leaveMainViews({ keepCurrent: true })
  const draftId = normalizeMessageId(compose.draftMessageId)
  const held = compose$.tabs.peek().some((t) => t.compose && normalizeMessageId(t.compose.draftMessageId) === draftId)
  const restored = held ? { ...compose, draftMessageId: newDraftMessageId(), sourceDraft: undefined } : compose
  compose$.tabs.set([...compose$.tabs.peek(), { ...tab, compose: restored }])
  setDraftUnsaved(tab.id, true)
  compose$.activeTab.set(tab.id)
}

// The single close entry point used by tab buttons, hotkeys and the palette.
// Mounted composers register their save queue here so no caller can bypass it.
export async function closeMessageTab(id: string) {
  const tabs = compose$.tabs.get()
  const index = tabs.findIndex((tab) => tab.id === id)
  if (index === -1) return
  if (tabs[index].kind !== 'compose') return finishClosingMessageTab(id)
  const draft = tabs[index].compose
  if (!draft) return finishClosingMessageTab(id)
  return closeComposeSession(id, async () => {
    const remoteId = draft.draftMessageId?.startsWith('local-draft-') ? undefined : draft.draftMessageId
    finishClosingMessageTab(id)
    if (remoteId || draft.sourceDraft) {
      await discardClosedDraft({
        threadId: draft.sourceDraft?.threadId ?? '',
        messageId: draft.sourceDraft?.messageId ?? '',
        folderId: draft.sourceDraft?.folderId ?? '',
        accountId: draft.accountId,
        draftMessageId: remoteId,
        // A reply escalated out of a conversation has no draft row of its
        // own to take the card away with it; the conversation's card stays
        // and only its Draft badge goes.
        replyThreadId: draft.sourceDraft ? '' : tabs[index].threadId,
      })
    }
  })
}

// Close several tabs at once, e.g. those showing a renamed folder's mail.
// Compose tabs are skipped: closing one discards its draft, which a bulk close
// must never do behind the user's back. (The tab strip's bulk close uses
// closeMessageTabsKeepingDrafts, which saves them to Drafts instead.)
export function closeMessageTabs(ids: string[]) {
  const wanted = new Set(ids)
  const closing = compose$.tabs
    .get()
    .filter((tab) => wanted.has(tab.id) && tab.kind !== 'compose')
    .map((tab) => tab.id)
  // Close the active tab last, so it falls back to a tab that stays open.
  const active = compose$.activeTab.get()
  for (const id of closing) if (id !== active) finishClosingMessageTab(id)
  if (closing.includes(active)) finishClosingMessageTab(active)
}

/**
 * A new message (not a reply, forward or reopened draft) with no recipients
 * but its account's defaults, no subject or attachments and nothing in its body but the signature, if any.
 */
export function isUnwrittenNewMessage(draft: ComposeDraft): boolean {
  const { cc, bcc } = withoutAddedDefaults(draft)
  return (
    !draft.sourceDraft &&
    !draft.inReplyTo &&
    !draft.quote &&
    !draft.to.trim() &&
    !cc.trim() &&
    !bcc.trim() &&
    (!draft.replyTo.trim() || hasDefaultReplyTo(draft)) &&
    !draft.subject.trim() &&
    draft.attachments.length === 0 &&
    isBodyBlankWithoutSignature(draft, draft.signature)
  )
}

/** Writes a compose tab's draft to Drafts and returns the id it is under. */
export async function writeComposeDraft(draft: ComposeDraft): Promise<string> {
  let content = composedContent(draft)
  let attachments = draft.attachments
  if (draft.rich) {
    const prepared = await prepareInlineImages(content, attachments)
    content = inlineRichStyles(prepared.html)
    attachments = prepared.attachments
  }
  return saveComposedDraft({
    accountId: draft.accountId,
    from: draft.fromEmail,
    to: draft.to.trim(),
    cc: draft.cc.trim(),
    bcc: draft.bcc.trim(),
    replyTo: draft.replyTo.trim(),
    subject: draft.subject.trim(),
    rich: draft.rich,
    content,
    inReplyTo: draft.inReplyTo,
    references: draft.references,
    forwards: draft.forwards,
    draftMessageId: draft.draftMessageId,
    attachments,
    encrypt: draft.encrypt,
    decryptedInBody: draft.decryptedInBody,
    sign: draft.sign,
  })
}

/**
 * Close a compose tab but keep the message in Drafts (Esc, and the tab strip's
 * bulk close). This works whether or not the tab's composer is mounted: the
 * save runs from the draft the tab holds. The tab closes at once, since a
 * Drafts server can take seconds. The last save then runs from a copy of the
 * draft, after any save already running (which, finding the tab gone, cleans
 * up any copy it allocated). If the save fails, the tab comes back with the
 * error, so nothing typed is lost. A standalone window keeps the editor
 * mounted until saving succeeds, since closing its webview destroys its work.
 *
 * A new message with nothing written in it goes through `discard` instead of
 * filling Drafts with empty mail. Returns the save, which resolves to the
 * saved draft (null when nothing was saved), or null when the tab can't
 * close this way (no account, or already sending or closing).
 */
export function closeComposeTabKeepingDraft(
  tabId: string,
  discard: () => Promise<void>,
): Promise<SavedDraft | null> | null {
  const session = getComposeSession(tabId)
  const closed = compose$.tabs.peek().find((t) => t.id === tabId)
  const current = closed?.compose
  if (!closed || !current?.accountId || session.savesStopped) return null
  const fetches = [...session.attachmentFetches]
  if (fetches.length === 0 && isUnwrittenNewMessage(current)) return discard().then(() => null)
  // Stop autosaving and let whatever is already running finish first.
  if (standaloneCompose || threadWindowSession) {
    session.savingToClose = true
    session.setClosingState?.(true)
  }
  session.savesStopped = true
  const drained = session.saveChain
  if (!standaloneCompose && !threadWindowSession) finishClosingMessageTab(tabId)
  const snapshot = current
  const save = drained
    .then(async (): Promise<SavedDraft | null> => {
      // A still-mounted standalone editor adopts an id allocated by the save we
      // just drained. Its final save must replace that copy, not allocate another.
      const current =
        standaloneCompose || threadWindowSession
          ? (compose$.tabs.peek().find((tab) => tab.id === tabId)?.compose ?? snapshot)
          : snapshot
      // The attachments still on their way, which the closed tab can't take in.
      const fetched = (await Promise.all(fetches)).flat()
      const closing = { ...current, attachments: [...current.attachments, ...fetched] }
      try {
        const draftMessageId = await writeComposeDraft(closing)
        if (standaloneCompose || threadWindowSession) finishClosingMessageTab(tabId)
        return { draftMessageId, reopen: () => reopenComposeTab(closed, { ...closing, draftMessageId }) }
      } catch (err) {
        console.error('Saving the draft on close failed:', err)
        // Reopened under the id the failed save was writing, so a copy that
        // landed anyway is replaced by the next save rather than duplicated.
        const draftMessageId = draftIdOfFailedSave(err) ?? current.draftMessageId
        if (standaloneCompose || threadWindowSession) {
          session.savesStopped = false
          updateComposeDraft(tabId, { draftMessageId })
        } else restoreComposeTabAfterFailedSave(closed, { ...closing, draftMessageId })
        showToast(draftSaveErrorMessage(err), 'error')
        return null
      }
    })
    .finally(() => {
      if (standaloneCompose || threadWindowSession) {
        session.savingToClose = false
        session.setClosingState?.(false)
      }
    })
  trackDraftSave(save, current)
  if ((standaloneCompose || threadWindowSession) && !session.closing) {
    // Grouped closes call this helper directly. Keep every other exit (tab ×,
    // window close) behind the same final save instead of racing a discard.
    const closing = save
      .then(() => {})
      .finally(() => {
        if (session.closing === closing) session.closing = undefined
      })
    session.closing = closing
  }
  return save
}

/** Says where closed drafts went, with a way to bring them all back. */
export function announceSavedDrafts(saved: SavedDraft[]) {
  if (saved.length === 0) return
  if (threadWindowSession) {
    // Saved drafts resume through their bubble and the main window. A local
    // snapshot action could reopen a draft its quick reply has since claimed.
    showToast(t('composer.status.savedToDrafts'))
    return
  }
  showUndoToast(
    t('composer.status.savedToDrafts'),
    () => {
      for (const draft of saved) draft.reopen()
    },
    'app',
    t('composer.actions.openDraft'),
  )
}

/**
 * The tab strip's close others/left/right/all. Unlike closeMessageTabs, this
 * closes compose tabs too, keeping their messages in Drafts as Esc does (never
 * discarding them, as the × does). One toast covers every saved draft.
 */
export function closeMessageTabsKeepingDrafts(ids: string[]) {
  const wanted = new Set(ids)
  const closing = compose$.tabs.get().filter((tab) => wanted.has(tab.id))
  // Close the active tab last, so it falls back to a tab that stays open.
  const active = compose$.activeTab.get()
  const ordered = [...closing.filter((tab) => tab.id !== active), ...closing.filter((tab) => tab.id === active)]
  const saves: Promise<SavedDraft | null>[] = []
  for (const tab of ordered) {
    if (tab.kind !== 'compose' || !tab.compose) {
      finishClosingMessageTab(tab.id)
      continue
    }
    // A tab already closing (its × or Esc) is left to that close.
    if (getComposeSession(tab.id).closing) continue
    const save = closeComposeTabKeepingDraft(tab.id, () => closeMessageTab(tab.id))
    if (save) saves.push(save)
  }
  if (saves.length === 0) return
  void Promise.all(saves).then((results) => announceSavedDrafts(results.filter((saved) => saved !== null)))
}

// Put a tab where another one sits, for reordering the strip. Either may have
// closed during the drag, in which case the order stands.
export function moveMessageTab(id: string, overId: string) {
  const tabs = compose$.tabs.get()
  const from = tabs.findIndex((tab) => tab.id === id)
  const to = tabs.findIndex((tab) => tab.id === overId)
  if (from === -1 || to === -1 || from === to) return
  compose$.tabs.set(arrayMove(tabs, from, to))
}

// Reveal a message's remote content in the conversation and on any reader tab
// already open for it. The tab keeps its own copy, which printing reads, and
// which outlives the session map being cleared when an account is removed — an
// inactive tab is unmounted, so it cannot copy this itself.
export function revealMessageRemote(messageId: string) {
  revealRemote(messageId)
  compose$.tabs.set(
    compose$.tabs
      .get()
      .map((tab) => (tab.kind === 'reader' && tab.messageId === messageId ? { ...tab, revealRemote: true } : tab)),
  )
}

/** Keeps a reader tab's copy of its message in step with a change made from
 *  the tab, for when the thread it came from is no longer loaded. */
export function patchTabMessage(id: string, patch: Partial<Message>) {
  compose$.tabs.set(
    compose$.tabs
      .get()
      .map((tab) => (tab.id === id && tab.message ? { ...tab, message: { ...tab.message, ...patch } } : tab)),
  )
}

export function setTabViewMode(id: string, mode: 'html' | 'plain') {
  compose$.tabs.set(compose$.tabs.get().map((tab) => (tab.id === id ? { ...tab, viewMode: mode } : tab)))
}

/** Switches what's in front between HTML and plain text, for the shortcut:
 *  a reader tab flips its own view, a conversation flips its account's
 *  session override, as the header's "View as" menu does. A thread tab's
 *  account comes from the tab. Returns false when there was nothing to switch. */
export function toggleConversationMode(accountId: string | undefined): boolean {
  const activeTabId = compose$.activeTab.peek()
  const tab = activeTabId ? compose$.tabs.peek().find((candidate) => candidate.id === activeTabId) : undefined
  if (tab?.kind === 'reader') {
    // A message with no HTML part reads the same either way.
    if (!tab.bodyHtml) return false
    setTabViewMode(tab.id, tab.viewMode === 'html' ? 'plain' : 'html')
    return true
  }
  if (tab?.kind === 'compose') return false
  const id = tab?.kind === 'thread' && tab.accountId ? tab.accountId : accountId
  const accounts = accounts$.peek()
  if (!id || !accounts.some((account) => account.id === id)) return false
  const current = resolveConversationMode(accounts, thread$.conversationModeOverrides.peek(), id)
  thread$.conversationModeOverrides[id].set(current === 'html' ? 'plain' : 'html')
  return true
}
