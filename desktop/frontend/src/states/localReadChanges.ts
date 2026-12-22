import type { Message } from '../types'

// Read/unread changes the reader made here, until the server has them.
//
// A conversation read sent before such a change reached the core can answer
// after the change was shown, with the flag as it was: putting that answer on
// screen undoes the change, leaving the message unread while the server has it
// read (or the other way round). Each change is stamped; a read is stamped when
// it is sent; a read sent before a change was confirmed keeps the change, and
// the first read sent after it trusts the core again. The core keeps a sync
// that read the server before the change from writing the old flag back, so
// that read has the change.

interface Change {
  unread: boolean
  /** When the change was made. */
  stamp: number
  /** When the core confirmed it; undefined while it is on its way. */
  confirmed?: number
  confirmedAt?: number
}

interface ScopedChange extends Change {
  /** The messages it covers, of those a read returned. */
  covers: (message: Message, newestInThread: boolean) => boolean
  /** A folder's change: it reaches a message's reactions by their own folder. */
  byFolder?: boolean
}

/**
 * `message` once its unread mails that `inFolder` accepts are read. Reactions
 * shown on it may be in other folders than it is (see `unread_mails`), so it
 * stays unread while any other is left. Fully read, it keeps the list: a failed
 * write turns it unread again.
 */
export function withFolderRead(message: Message, inFolder: (mail: Message) => boolean): Message {
  if (!message.unread) return message
  const mails = message.unread_mails
  if (!mails?.length) return inFolder(message) ? { ...message, unread: false } : message
  const left = mails.filter((mail) => !inFolder({ ...message, folder_id: mail.folder_id }))
  if (left.length === mails.length) return message
  return left.length ? { ...message, unread_mails: left } : { ...message, unread: false }
}

// Long past any read that could have been sent before a change was confirmed.
// A read sent after that trusts the core, so an entry this old does nothing.
const FORGET_AFTER_MS = 60_000

let clock = 0
// By message id, and by key for a change to messages not all loaded here: a
// thread, or a folder.
const changes = new Map<string, Change>()
const scoped = new Map<string, ScopedChange>()

/** Whether the change to a message took; a boolean answers for all of them. */
type Took = boolean | ((id: string) => boolean)

function begin<T extends Change>(
  entries: Map<string, T>,
  keys: Iterable<string>,
  make: (stamp: number) => T,
): (took: Took) => void {
  forgetOld()
  const stamp = ++clock
  const ids = Array.from(keys)
  for (const id of ids) entries.set(id, make(stamp))
  return (took) => {
    const confirmed = ++clock
    for (const id of ids) {
      const change = entries.get(id)
      // A later change to the same messages owns the entry now.
      if (change?.stamp !== stamp) continue
      // A failed change is rolled back by its caller: nothing to keep.
      if (typeof took === 'function' ? took(id) : took) {
        change.confirmed = confirmed
        change.confirmedAt = Date.now()
      } else entries.delete(id)
    }
  }
}

function forgetOld() {
  const before = Date.now() - FORGET_AFTER_MS
  for (const entries of [changes, scoped] as Map<string, Change>[]) {
    for (const [key, change] of entries) {
      if (change.confirmedAt !== undefined && change.confirmedAt < before) entries.delete(key)
    }
  }
}

/** Records a change to these messages; call the result with whether it took. */
export function beginReadChange(messageIds: Iterable<string>, unread: boolean): (took: Took) => void {
  return begin(changes, messageIds, (stamp) => ({ unread, stamp }))
}

/**
 * Records a change to a thread, loaded or not: to every message in it, or with
 * `newestOnly` to its newest. Call the result with whether it took.
 */
export function beginThreadReadChange(
  threadId: string,
  unread: boolean,
  { newestOnly = false } = {},
): (took: boolean) => void {
  const covers = (message: Message, newest: boolean) => message.thread_id === threadId && (newest || !newestOnly)
  // Apart from the whole-thread change: "read, then unread" leaves both in force.
  const key = `${newestOnly ? 'newest' : 'thread'}\n${threadId}`
  return begin(scoped, [key], (stamp) => ({ unread, stamp, covers }))
}

/** Records a change to every message in a folder; call the result with whether it took. */
export function beginFolderReadChange(
  accountId: string,
  folderId: string,
  unread: boolean,
  inFolder: (message: Message) => boolean,
): (took: boolean) => void {
  const covers = (message: Message) => message.account_id === accountId && inFolder(message)
  return begin(scoped, [`folder\n${accountId}\n${folderId}`], (stamp) => ({ unread, stamp, covers, byFolder: true }))
}

/** Taken just before a read of messages is sent. */
export function readStamp(): number {
  return ++clock
}

/**
 * `messages` as read by a request sent at `stamp`, with the changes it predates
 * kept. An older page has no thread's newest message: pass `olderPage`.
 */
export function withLocalReadChanges(messages: Message[], stamp: number, { olderPage = false } = {}): Message[] {
  if (changes.size === 0 && scoped.size === 0) return messages
  const newest = new Map<string, Message>()
  for (const message of olderPage ? [] : messages) {
    const known = newest.get(message.thread_id)
    if (!known || message.date >= known.date) newest.set(message.thread_id, message)
  }
  return messages.map((message) => {
    // The change the reader made last decides, confirmed or not.
    let change = changes.get(message.id)
    const byMail = !!message.unread_mails?.length
    for (const candidate of scoped.values()) {
      if (
        !(byMail && candidate.byFolder) &&
        (!change || candidate.stamp > change.stamp) &&
        candidate.covers(message, newest.get(message.thread_id) === message)
      )
        change = candidate
    }
    // Sent after the core had the change: what it says is current.
    const current = (made: Change) => made.confirmed !== undefined && made.confirmed < stamp
    let shown = message
    if (change && !current(change) && message.unread !== change.unread) shown = { ...message, unread: change.unread }
    if (!byMail) return shown
    for (const candidate of scoped.values()) {
      if (!candidate.byFolder || candidate.unread || current(candidate)) continue
      if (change && candidate.stamp < change.stamp) continue
      shown = withFolderRead(shown, (mail) => candidate.covers(mail, false))
    }
    return shown
  })
}

/** For tests. */
export function resetLocalReadChanges() {
  changes.clear()
  scoped.clear()
}
