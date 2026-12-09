import { afterEach, expect, it } from 'bun:test'
import { loadMoreMessages, loadThread, mail$ } from './mail'
import { markMessageReadState, markMessagesRead, markThreadRead, markThreadUnread } from './mailFlags'
import {
  beginFolderReadChange,
  beginReadChange,
  beginThreadReadChange,
  readStamp,
  resetLocalReadChanges,
  withLocalReadChanges,
} from './localReadChanges'
import { ensureThreadData, threadData$, threadRequests } from './threadData'
import { ui$ } from './ui'
import type { Message } from '../types'

const message = (id: string, unread: boolean): Message => ({
  thread_id: 't',
  id,
  date: 1,
  account_id: 'acc',
  folder_id: 'INBOX',
  from_name: 'A',
  from_addr: 'a@example.com',
  to: '',
  subject: 'Subject',
  preview: '',
  body: 'Body',
  unread,
  starred: false,
  has_attachments: false,
})

afterEach(() => {
  resetLocalReadChanges()
  mail$.messages.set([])
  mail$.threads.set([])
  threadData$.set({})
  threadRequests.clear()
  ui$.selectedThread.set('')
  delete (window as any).go
})

const unreadOf = (messages: Message[]) => messages.map((item) => [item.id, item.unread])

it('keeps a change from a read sent before it was confirmed, and trusts the first read sent after', () => {
  const stale = readStamp()
  const settle = beginReadChange(['a'], false)
  expect(unreadOf(withLocalReadChanges([message('a', true), message('b', true)], stale))).toEqual([
    ['a', false],
    ['b', true],
  ])
  const during = readStamp()
  settle(true)
  expect(unreadOf(withLocalReadChanges([message('a', true)], during))).toEqual([['a', false]])

  // Sent after the core had it: another device may have changed it since.
  const after = readStamp()
  expect(unreadOf(withLocalReadChanges([message('a', true)], after))).toEqual([['a', true]])
  expect(unreadOf(withLocalReadChanges([message('a', true)], readStamp()))).toEqual([['a', true]])
})

it('forgets a change that failed, which its caller rolls back', () => {
  const stamp = readStamp()
  beginReadChange(['a'], false)(false)
  expect(unreadOf(withLocalReadChanges([message('a', true)], stamp))).toEqual([['a', true]])
})

it('lets a later change to the same message win', () => {
  const stamp = readStamp()
  const first = beginReadChange(['a'], false)
  beginReadChange(['a'], true)
  first(true)
  expect(unreadOf(withLocalReadChanges([message('a', false)], stamp))).toEqual([['a', true]])
})

it('settles each message of a change by whether its own write took', () => {
  const stamp = readStamp()
  beginReadChange(['a', 'b'], false)((id) => id === 'a')
  expect(unreadOf(withLocalReadChanges([message('a', true), message('b', true)], stamp))).toEqual([
    ['a', false],
    ['b', true],
  ])
})

it('keeps a later change to a message whose earlier change failed partway', () => {
  const stamp = readStamp()
  const markRead = beginReadChange(['a', 'b'], false)
  beginReadChange(['a'], true)
  markRead((id) => id === 'a')
  expect(unreadOf(withLocalReadChanges([message('a', false)], stamp))).toEqual([['a', true]])
})

it('applies a thread-wide change to messages that were not loaded when it was made', () => {
  const stamp = readStamp()
  const settle = beginThreadReadChange('t', false)
  expect(unreadOf(withLocalReadChanges([message('later', true)], stamp))).toEqual([['later', false]])
  settle(true)
  // A message marked unread after the thread was read stays unread.
  const afterwards = readStamp()
  beginReadChange(['later'], true)
  expect(unreadOf(withLocalReadChanges([message('later', false)], afterwards))).toEqual([['later', true]])
  resetLocalReadChanges()
})

it('lets a newer confirmed change to a message outrank an older thread change still on its way', () => {
  const markThread = beginThreadReadChange('t', false)
  beginReadChange(['a'], true)(true)
  const stamp = readStamp()
  expect(unreadOf(withLocalReadChanges([message('a', true)], stamp))).toEqual([['a', true]])
  markThread(true)
})

it('applies a newest-only thread change to the newest message the read returns', () => {
  const stamp = readStamp()
  beginThreadReadChange('t', true, { newestOnly: true })
  const older = { ...message('older', false), date: 1 }
  const newer = { ...message('newer', false), date: 2 }
  expect(unreadOf(withLocalReadChanges([older, newer], stamp))).toEqual([
    ['older', false],
    ['newer', true],
  ])
})

it('forgets a confirmed change after a minute', () => {
  const realNow = Date.now
  try {
    const stamp = readStamp()
    beginThreadReadChange('gone', false)(true)
    const gone = { ...message('m', true), thread_id: 'gone' }
    expect(unreadOf(withLocalReadChanges([gone], stamp))).toEqual([['m', false]])
    Date.now = () => realNow() + 120_000
    // Forgetting happens as the next change is recorded.
    beginReadChange(['x'], false)(true)
    expect(unreadOf(withLocalReadChanges([gone], stamp))).toEqual([['m', true]])
  } finally {
    Date.now = realNow
  }
})

it('keeps a newer confirmed message change ahead of an older thread change on every read', () => {
  const markThread = beginThreadReadChange('t', false)
  beginReadChange(['a'], true)(true)
  for (let read = 0; read < 2; read++) {
    expect(unreadOf(withLocalReadChanges([message('a', true)], readStamp()))).toEqual([['a', true]])
  }
  markThread(true)
})

it('applies a folder-wide change to the messages in that folder only', () => {
  const stamp = readStamp()
  beginFolderReadChange('acc', 'INBOX', false, (item) => item.folder_id === 'INBOX')
  const elsewhere = { ...message('sent', true), folder_id: 'Sent' }
  const otherAccount = { ...message('other', true), account_id: 'other' }
  expect(unreadOf(withLocalReadChanges([message('a', true), elsewhere, otherAccount], stamp))).toEqual([
    ['a', false],
    ['sent', true],
    ['other', true],
  ])
})

function backend(handlers: Record<string, (payload: any) => unknown>) {
  ;(window as any).go = {
    main: { App: { Invoke: async (command: string, payload: any) => (handlers[command] ?? (() => ({})))(payload) } },
  }
}

it('does not let a thread read sent before "mark read" put the message back to unread', async () => {
  let answerRead!: (result: unknown) => void
  backend({
    'mail.threadRead': () =>
      new Promise((resolve) => {
        answerRead = resolve
      }),
  })
  ui$.selectedThread.set('t')
  mail$.messages.set([message('a', true)])

  // A sync's refresh is on its way when the reader's mark read goes out.
  const refresh = loadThread('t')
  await markMessagesRead('t', ['a'])
  expect(unreadOf(mail$.messages.peek())).toEqual([['a', false]])

  answerRead({ messages: [message('a', true)] })
  await refresh
  expect(unreadOf(mail$.messages.peek())).toEqual([['a', false]])
})

it('does not let a thread read sent before "mark unread" put the message back to read', async () => {
  let answerRead!: (result: unknown) => void
  backend({
    'mail.threadRead': () =>
      new Promise((resolve) => {
        answerRead = resolve
      }),
  })
  ui$.selectedThread.set('t')
  mail$.messages.set([message('a', false)])

  const refresh = loadThread('t')
  await markMessageReadState(message('a', false), false)
  answerRead({ messages: [message('a', false)] })
  await refresh
  expect(unreadOf(mail$.messages.peek())).toEqual([['a', true]])
})

function pendingThreadRead() {
  const answer: { read?: (result: unknown) => void } = {}
  backend({
    'mail.threadRead': () =>
      new Promise((resolve) => {
        answer.read = resolve
      }),
  })
  return answer
}

it('does not let a thread read sent before "mark thread read" put its messages back to unread', async () => {
  const answer = pendingThreadRead()
  ui$.selectedThread.set('t')
  mail$.messages.set([message('a', true)])

  const refresh = loadThread('t')
  await markThreadRead('t')
  // The reply also carries a message this view had not loaded.
  answer.read!({ messages: [message('a', true), message('b', true)] })
  await refresh
  expect(unreadOf(mail$.messages.peek())).toEqual([
    ['a', false],
    ['b', false],
  ])
})

it('does not let a thread read sent before "mark thread unread" put its newest message back to read', async () => {
  const answer = pendingThreadRead()
  ui$.selectedThread.set('t')
  mail$.messages.set([message('a', false)])

  const refresh = loadThread('t')
  await markThreadUnread('t')
  answer.read!({ messages: [message('a', false)] })
  await refresh
  expect(unreadOf(mail$.messages.peek())).toEqual([['a', true]])
})

it('does not let a thread read sent before "mark unread" from the list put an unopened thread back to read', async () => {
  const answer = pendingThreadRead()
  ui$.selectedThread.set('t')
  // The thread is listed, not loaded.
  mail$.threads.set([{ ...message('a', false), thread_id: 't' }])

  const refresh = loadThread('t')
  await markThreadUnread('t')
  answer.read!({ messages: [message('a', false)] })
  await refresh
  expect(unreadOf(mail$.messages.peek())).toEqual([['a', true]])
})

it('keeps both a thread read and the newest-only unread that followed it', () => {
  const stamp = readStamp()
  beginThreadReadChange('t', false)(true)
  beginThreadReadChange('t', true, { newestOnly: true })(true)
  const older = { ...message('older', true), date: 1 }
  const newer = { ...message('newer', false), date: 2 }
  expect(unreadOf(withLocalReadChanges([older, newer], stamp))).toEqual([
    ['older', false],
    ['newer', true],
  ])
})

it('keeps a thread read on an older page loaded while it was on its way', async () => {
  const answer = pendingThreadRead()
  ui$.selectedThread.set('t')
  const data = ensureThreadData('t')
  data.assign({ messages: [{ ...message('new', true), date: 3 }], cursor: 'earlier' })
  mail$.threads.set([{ ...message('new', true), date: 3 }])

  const more = loadMoreMessages('t')
  await markThreadRead('t')
  beginThreadReadChange('t', true, { newestOnly: true })
  answer.read!({ messages: [{ ...message('old', true), date: 1 }] })
  await more
  // Read, and not the thread's newest, which this page does not hold.
  expect(unreadOf(data.messages.peek()).find(([id]) => id === 'old')).toEqual(['old', false])
})
