import { afterEach, expect, it } from 'bun:test'

import type { Message } from '../types'
import { beginFolderReadChange, readStamp, resetLocalReadChanges, withLocalReadChanges } from './localReadChanges'
import { threadData$, threadRequests } from './threadData'
import { ui$ } from './ui'
import { mail$ } from './mail'
import {
  markAccountInboxRead,
  markAllRead,
  markMessageReadState,
  markMessagesRead,
  markThreadUnread,
} from './mailFlags'

// A read message of ours in Sent with two unread reactions to it in the inbox.
const sent = {
  thread_id: 't',
  id: 'acc#Sent#uid:5',
  date: 1,
  account_id: 'acc',
  folder_id: 'Sent',
  from_name: 'Bob',
  from_addr: 'bob@example.com',
  to: '',
  subject: 'Subject',
  preview: '',
  body: 'Body',
  unread: true,
  unread_mails: [
    { id: 'acc#INBOX#uid:7', folder_id: 'INBOX' },
    { id: 'acc#INBOX#uid:8', folder_id: 'INBOX' },
  ],
  starred: false,
  has_attachments: false,
} satisfies Message
const card: Message = { ...sent, id: 'card', folder_id: 'INBOX', unread_mails: undefined, unread_count: 3 }

let failAllRead = false
let marked: { folder: string; message_ids: string[] }[] = []

function setup() {
  marked = []
  failAllRead = false
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          if (command === 'mail.markRead') marked.push({ folder: payload.folder, message_ids: payload.message_ids })
          if (command === 'mail.markAllRead' && failAllRead) throw new Error('offline')
          if (command === 'mail.threadRead') return { messages: [sent] }
          return {}
        },
      },
    },
  }
  mail$.messages.set([sent])
  mail$.threads.set([card])
}

afterEach(() => {
  resetLocalReadChanges()
  mail$.messages.set([])
  mail$.threads.set([])
  threadData$.set({})
  threadRequests.clear()
  ui$.selectedThread.set('')
  ui$.selectedAccount.set('')
  ui$.selectedFolder.set('')
  delete (window as any).go
})

for (const [name, read] of [
  ['scrolling past', () => markMessagesRead('t', [sent.id])],
  ['marking by hand', () => markMessageReadState(sent, true)],
] as const) {
  it(`${name} a message reads the reactions on it, in their own folder`, async () => {
    setup()
    await read()
    expect(marked).toEqual([{ folder: 'INBOX', message_ids: ['acc#INBOX#uid:7', 'acc#INBOX#uid:8'] }])
    expect(mail$.messages.peek()[0].unread).toBe(false)
    expect(mail$.threads.peek()[0].unread_count).toBe(1)
  })
}

it('marking a thread unread learns from the core which reaction that made unread', async () => {
  setup()
  ui$.selectedThread.set('t')
  const reactions = [{ emoji: '👍', from_name: 'Alice', from_addr: 'alice@example.com', outgoing: false }]
  mail$.messages.set([{ ...sent, unread: false, unread_mails: undefined, reactions }])
  mail$.threads.set([{ ...card, unread: false, unread_count: 0 }])
  await markThreadUnread('t')
  await new Promise((resolve) => setTimeout(resolve, 0))
  expect(mail$.messages.peek()[0].unread_mails).toEqual(sent.unread_mails)
})

it('reading the inbox reads a sent message whose unread reactions are there', async () => {
  setup()
  await markAccountInboxRead('acc')
  expect(mail$.messages.peek()[0].unread).toBe(false)
})

it('reading the inbox leaves reactions in other folders unread', async () => {
  setup()
  const elsewhere = { id: 'acc#Archive#uid:9', folder_id: 'Archive' }
  mail$.messages.set([{ ...sent, unread_mails: [...sent.unread_mails, elsewhere] }])
  await markAccountInboxRead('acc')
  expect(mail$.messages.peek()[0]).toMatchObject({ unread: true, unread_mails: [elsewhere] })
})

it('keeps a folder read over an older answer, by the folder each reaction is in', () => {
  const stamp = readStamp()
  const settle = beginFolderReadChange('acc', 'INBOX', false, (mail) => mail.folder_id === 'INBOX')
  expect(withLocalReadChanges([sent], stamp)[0].unread).toBe(false)
  // Reading Sent would not have read them.
  resetLocalReadChanges()
  beginFolderReadChange('acc', 'Sent', false, (mail) => mail.folder_id === 'Sent')
  expect(withLocalReadChanges([sent], stamp)[0].unread).toBe(true)
  settle(true)
})

it('marking a folder read reads only the reactions in it, and a failure puts them back', async () => {
  const elsewhere = { id: 'acc#Archive#uid:9', folder_id: 'Archive' }
  const unread_mails = [...sent.unread_mails, elsewhere]
  for (const fails of [false, true]) {
    setup()
    failAllRead = fails
    ui$.selectedAccount.set('acc')
    ui$.selectedFolder.set('INBOX')
    mail$.messages.set([{ ...sent, unread_mails }])
    await markAllRead()
    expect(mail$.messages.peek()[0]).toMatchObject({ unread: true, unread_mails: fails ? unread_mails : [elsewhere] })
  }
})
