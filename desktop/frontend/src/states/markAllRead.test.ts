import { testAccount } from '../test/account'
import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import type { Message } from '../types'
import { accounts$ } from './accounts'
import { kanban$ } from './kanban'
import { listFilterKey, mail$, threadListViewKey } from './mail'
import { markAccountInboxRead, markAllRead, markViewRead } from './mailFlags'
import { settings$ } from './settings'
import { ui$ } from './ui'

const account = (id: string) =>
  testAccount({
    id,
    email: `${id}@example.com`,
    display_name: id,
    provider: 'custom',
    auth_type: 'password',
    imap_host: '',
    imap_port: 993,
    smtp_host: '',
    smtp_port: 465,
    tls: true,
  })

const message = (overrides: Partial<Message> = {}): Message => ({
  id: 'acc-1:INBOX:thread-1#1',
  account_id: 'acc-1',
  folder_id: 'INBOX',
  thread_id: 'acc-1#INBOX#thread-1',
  from_name: 'Sender',
  from_addr: 'sender@example.com',
  to: 'me@example.com',
  subject: 'Subject',
  preview: '',
  body: '',
  date: 1,
  unread: true,
  starred: false,
  has_attachments: false,
  ...overrides,
})

describe('markAllRead', () => {
  let previousGo: unknown
  let release = () => {}
  let calls: Array<{ command: string; payload: any }> = []
  let markAllReadResult: unknown = {}
  // The unread counts the server's folder list answers with after the write.
  let serverUnread: Record<string, number> = {}

  beforeEach(() => {
    previousGo = (window as any).go
    accounts$.set([account('acc-1'), account('acc-2')] as any)
    ui$.selectedAccount.set('unified')
    ui$.selectedFolder.set('inbox')
    mail$.folders.set([
      { id: 'inbox', account_id: 'unified', name: 'Inbox', role: 'inbox', unread: 57, delimiter: '', notify: false },
    ])
    mail$.foldersByAccount.set({
      'acc-1': [
        { id: 'INBOX', account_id: 'acc-1', name: 'Inbox', role: 'inbox', unread: 50, delimiter: '', notify: false },
      ],
      'acc-2': [
        { id: 'INBOX', account_id: 'acc-2', name: 'Inbox', role: 'inbox', unread: 7, delimiter: '', notify: false },
      ],
    })
    mail$.threads.set([
      message(),
      message({ id: 'acc-2:INBOX:t2#1', account_id: 'acc-2', thread_id: 'acc-2#INBOX#t2' }),
    ])
    mail$.messages.set(mail$.threads.get())
    calls = []
    markAllReadResult = {}
    serverUnread = {}
    const gate = new Promise<void>((resolve) => (release = resolve))
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: any) => {
            calls.push({ command, payload })
            if (command === 'mail.folderList') {
              return {
                folders: [
                  {
                    id: 'INBOX',
                    account_id: payload.account_id,
                    name: 'Inbox',
                    role: 'inbox',
                    unread: serverUnread[payload.account_id] ?? 0,
                  },
                ],
              }
            }
            if (command === 'mail.markAllRead') {
              await gate
              return markAllReadResult
            }
            return {}
          },
        },
      },
    }
  })

  afterEach(() => {
    release()
    if (previousGo === undefined) delete (window as any).go
    else (window as any).go = previousGo
  })

  it('clears the side navigation folder badges before the backend answers', async () => {
    const pending = markAllRead()

    expect(mail$.foldersByAccount['acc-1'][0].unread.get()).toBe(0)
    expect(mail$.foldersByAccount['acc-2'][0].unread.get()).toBe(0)
    expect(mail$.folders[0].unread.get()).toBe(0)
    release()
    await pending
  })

  it('marks a custom view through one write and clears only its folders', async () => {
    const folder = (id: string, unread: number, role = '') => ({
      id,
      account_id: 'acc-1',
      name: id,
      role,
      unread,
      delimiter: '/',
      notify: false,
    })
    mail$.foldersByAccount['acc-1'].set([folder('INBOX', 50, 'inbox'), folder('INBOX/one', 3), folder('INBOX/two', 4)])
    settings$.customViews.set([
      {
        id: 'v1',
        name: 'Addresses',
        folders: [
          { accountId: 'acc-1', folderId: 'INBOX/one' },
          { accountId: 'acc-1', folderId: 'INBOX/two' },
        ],
      },
    ])
    ui$.selectedAccount.set('view:v1')
    const pending = markAllRead()

    expect(mail$.foldersByAccount['acc-1'].get().map((item) => item.unread)).toEqual([50, 0, 0])
    release()
    await pending
    expect(calls.filter((call) => call.command === 'mail.markAllRead').map((call) => call.payload)).toEqual([
      { account_id: 'view:v1', folder_id: 'inbox' },
    ])
    settings$.customViews.set([])
  })

  it('drops a waiting view read when the view is edited meanwhile', async () => {
    const view = { id: 'v1', name: 'Work', folders: [{ accountId: 'acc-1', folderId: 'INBOX' }] }
    settings$.customViews.set([view])
    const inbox = markAccountInboxRead('acc-1')
    const pending = markViewRead('view:v1')
    settings$.customViews.set([{ ...view, folders: [...view.folders, { accountId: 'acc-2', folderId: 'INBOX' }] }])
    release()
    await Promise.all([inbox, pending])

    const marked = calls.filter((call) => call.command === 'mail.markAllRead')
    expect(marked.map((call) => call.payload.account_id)).toEqual(['acc-1'])
    settings$.customViews.set([])
  })

  it('re-reads the columns of an open board that can show the view', async () => {
    settings$.customViews.set([{ id: 'v1', name: 'Work', folders: [{ accountId: 'acc-1', folderId: 'INBOX' }] }])
    settings$.kanbanBoards.set([
      {
        id: 'b1',
        name: 'Board',
        columns: [
          { accountId: 'acc-1', folderId: 'INBOX' },
          { accountId: 'acc-2', folderId: 'INBOX' },
        ],
      },
    ] as any)
    kanban$.activeBoardId.set('b1')
    release()
    await markViewRead('view:v1')
    await Promise.resolve()

    const reads = calls.filter((call) => call.command === 'mail.threadList').map((call) => call.payload.account_id)
    expect(reads).toContain('acc-1')
    expect(reads).not.toContain('acc-2')
    kanban$.activeBoardId.set('')
    settings$.customViews.set([])
  })

  it('marks rows another list shows when a view over the same folder is marked read', async () => {
    settings$.customViews.set([{ id: 'v1', name: 'Work', folders: [{ accountId: 'acc-1', folderId: 'INBOX' }] }])
    ui$.selectedAccount.set('acc-1')
    ui$.selectedFolder.set('INBOX')
    const pending = markViewRead('view:v1')

    expect(mail$.threads.get().map((thread) => thread.unread)).toEqual([false, true])
    expect(mail$.messages.get().map((item) => item.unread)).toEqual([false, true])
    release()
    await pending
    settings$.customViews.set([])
  })

  it('leaves search hits from outside a view unread', async () => {
    settings$.customViews.set([{ id: 'v1', name: 'Work', folders: [{ accountId: 'acc-1', folderId: 'INBOX' }] }])
    ui$.selectedAccount.set('view:v1')
    mail$.threads.set([message(), message({ id: 'other', folder_id: 'Elsewhere', thread_id: 'acc-1#Elsewhere#t' })])
    mail$.messages.set(mail$.threads.get())
    release()
    await markAllRead()

    expect(mail$.threads.get().map((thread) => thread.unread)).toEqual([false, true])
    expect(mail$.messages.get().map((item) => item.unread)).toEqual([false, true])
    settings$.customViews.set([])
  })

  it('marks only the matches a saved search view shows, thread by thread', async () => {
    settings$.customViews.set([
      { id: 'v1', name: 'Boss', query: 'from:boss', folders: [{ accountId: 'acc-1', folderId: 'INBOX' }] },
    ])
    ui$.selectedAccount.set('view:v1')
    mail$.threads.set([message()])
    mail$.messages.set(mail$.threads.get())
    // Until its search answers, the rows on screen are the last list's.
    release()
    await markAllRead()
    expect(mail$.threads.get().map((thread) => thread.unread)).toEqual([true])
    expect(calls.filter((call) => call.command.startsWith('mail.mark'))).toEqual([])

    mail$.threadsLoadedKey.set(
      threadListViewKey(
        'view:v1',
        ui$.selectedFolder.get(),
        ui$.query.get(),
        listFilterKey(ui$.filterMode.get(), ui$.attachmentsOnly.get()),
      ),
    )
    await markAllRead()

    expect(mail$.threads.get().map((thread) => thread.unread)).toEqual([false])
    expect(calls.filter((call) => call.command === 'mail.markAllRead')).toEqual([])
    expect(calls.filter((call) => call.command === 'mail.markRead').map((call) => call.payload)).toEqual([
      { thread_id: 'acc-1#INBOX#thread-1' },
    ])
    settings$.customViews.set([])
  })

  it('marks nothing for a saved search view that is not on screen', async () => {
    settings$.customViews.set([
      { id: 'v1', name: 'Boss', query: 'from:boss', folders: [{ accountId: 'acc-1', folderId: 'INBOX' }] },
    ])
    mail$.threads.set([message()])
    release()
    await markViewRead('view:v1')

    expect(mail$.threads.get().map((thread) => thread.unread)).toEqual([true])
    expect(calls.filter((call) => call.command.startsWith('mail.mark'))).toEqual([])
    settings$.customViews.set([])
  })

  it('leaves feed items on screen alone when a view that is not is marked read', async () => {
    settings$.customViews.set([{ id: 'v1', name: 'Work', folders: [{ accountId: 'acc-1', folderId: 'INBOX' }] }])
    mail$.threads.set([message({ id: 'feed', account_id: 'rss-1', folder_id: 'inbox', thread_id: 'rss-1#rss#news' })])
    const pending = markViewRead('view:v1')
    expect(mail$.threads[0].unread.get()).toBe(true)
    release()
    await pending

    expect(calls.some((call) => call.command === 'mail.markRead')).toBe(false)
    expect(calls.filter((call) => call.command === 'mail.markAllRead')).toHaveLength(1)
    settings$.customViews.set([])
  })

  it('puts rows and badges back when a unified write fails for an account', async () => {
    markAllReadResult = { ok: false, failures: [{ account_id: 'acc-2', message: 'Offline' }] }
    serverUnread = { 'acc-2': 7 }
    release()
    await markAllRead()

    expect(mail$.foldersByAccount['acc-2'][0].unread.get()).toBe(7)
    expect(mail$.threads.get().every((thread) => thread.unread)).toBe(true)
  })

  it('leaves a view and conversation opened while the write was pending alone on failure', async () => {
    markAllReadResult = { ok: false, failures: [{ account_id: 'acc-2', message: 'Offline' }] }
    serverUnread = { 'acc-2': 7 }
    const pending = markAllRead()

    // The user moves to acc-1's Archive and opens a conversation there.
    const other = message({
      id: 'acc-1:Archive:t9#1',
      folder_id: 'Archive',
      thread_id: 'acc-1#Archive#t9',
      unread: false,
      subject: 'Other',
    })
    const acc1Folders = [
      { id: 'INBOX', account_id: 'acc-1', name: 'Inbox', role: 'inbox', unread: 50, delimiter: '', notify: false },
      { id: 'Archive', account_id: 'acc-1', name: 'Archive', role: 'archive', unread: 0, delimiter: '', notify: false },
    ]
    ui$.selectedAccount.set('acc-1')
    ui$.selectedFolder.set('Archive')
    mail$.folders.set(acc1Folders)
    mail$.threads.set([other])
    mail$.messages.set([other])
    release()
    await pending

    expect(mail$.threads.get()).toEqual([other])
    expect(mail$.messages.get()).toEqual([other])
    // The unified write's folder refresh must not replace acc-1's folder list
    // with the unified one it started from.
    expect(mail$.folders.get().map((folder) => folder.account_id)).toEqual(['acc-1', 'acc-1'])
    expect(mail$.folders.get().some((folder) => folder.id === 'Archive')).toBe(true)
    expect(mail$.foldersByAccount['acc-2'][0].unread.get()).toBe(7)
    expect(calls.some((call) => call.command === 'mail.threadList')).toBe(false)
  })

  it('marks unified Starred item by item rather than as a folder', async () => {
    ui$.selectedFolder.set('starred')
    release()
    await markAllRead()

    expect(calls.filter((call) => call.command === 'mail.markAllRead')).toEqual([])
    expect(
      calls
        .filter((call) => call.command === 'mail.markRead')
        .map((call) => call.payload.thread_id)
        .sort(),
    ).toEqual(['acc-1#INBOX#thread-1', 'acc-2#INBOX#t2'])
  })
})
