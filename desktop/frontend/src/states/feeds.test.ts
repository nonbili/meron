import { testAccount } from '../test/account'
import { beforeEach, describe, expect, it } from 'bun:test'
import type { Account, Message } from '../types'
import { accounts$ } from './accounts'
import { nextRssAccountDisplayName, removeFeed, renameFeed } from './feeds'
import { kanban$ } from './kanban'
import { mail$ } from './mail'
import { ui$ } from './ui'

const feed = (overrides: Partial<Message> = {}): Message => ({
  id: 'rss-account:rss:feed-1#item-1',
  account_id: 'rss-account',
  folder_id: 'rss',
  thread_id: 'rss-account#rss#feed-1',
  from_name: 'Example Feed',
  from_addr: 'https://example.com/feed.xml',
  to: '',
  subject: 'Example Feed',
  preview: 'Latest item',
  body: '',
  date: 1,
  unread: true,
  starred: false,
  has_attachments: false,
  ...overrides,
})

describe('removeFeed', () => {
  const calls: { command: string; payload: unknown }[] = []

  beforeEach(() => {
    calls.length = 0
    kanban$.activeBoardId.set('')
    accounts$.set([
      testAccount({
        id: 'rss-account',
        email: 'rss-account.local',
        display_name: 'Feeds',
        provider: 'rss',
        auth_type: 'rss',
        imap_host: '',
        imap_port: 0,
        smtp_host: '',
        smtp_port: 0,
        tls: false,
      }),
    ])
    mail$.threads.set([feed()])
    mail$.threadsCursor.set('older-page')
    mail$.threadAccountCursors.set({})
    mail$.folders.set([
      { id: 'rss', account_id: 'rss-account', name: 'Feeds', role: 'inbox', unread: 1, delimiter: '', notify: false },
    ])
    mail$.foldersByAccount.set({})
    ui$.selectedAccount.set('rss-account')
    ui$.selectedFolder.set('rss')
    ui$.selectedThread.set('rss-account#rss#feed-1')
    ui$.query.set('')
    ui$.filterMode.set('all')
    ui$.editFeed.set({ threadId: 'rss-account#rss#feed-1', name: 'Example Feed' })
    ui$.toast.set('')
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: unknown) => {
            calls.push({ command, payload })
            if (command === 'mail.threadList') return { threads: [] }
            if (command === 'mail.folderList') {
              return {
                folders: [{ id: 'rss', account_id: 'rss-account', name: 'Feeds', role: 'inbox', unread: 0 }],
              }
            }
            return { ok: true }
          },
        },
      },
    }
  })

  it('removes the deleted feed from the visible thread list', async () => {
    await removeFeed('rss-account#rss#feed-1')

    expect(calls.find((call) => call.command === 'mail.threadList')?.payload).toMatchObject({ refresh: true })
    expect(mail$.threads.get()).toEqual([])
    expect(ui$.selectedThread.get()).toBe('')
    expect(ui$.editFeed.get()).toBeNull()
  })
})

describe('renameFeed', () => {
  beforeEach(() => {
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string) => (command === 'rss.renameFeed' ? { ok: true, title: 'Reuters' } : {}),
        },
      },
    }
  })

  it('shows the new name on a Kanban card, which the mail list reload skips', async () => {
    kanban$.activeBoardId.set('board-1')
    kanban$.threads.set({
      column: [feed({ id: 'rss-account#rss#feed-1', from_name: 'Old', subject: 'Old' })],
      starred: [feed({ from_name: 'Old', subject: 'A starred article' })],
    })

    await renameFeed('rss-account#rss#feed-1', 'Reuters')

    expect(kanban$.threads.get().column[0]).toMatchObject({ from_name: 'Reuters', subject: 'Reuters' })
    // An article of the feed keeps its own title.
    expect(kanban$.threads.get().starred[0]).toMatchObject({ from_name: 'Reuters', subject: 'A starred article' })
    kanban$.activeBoardId.set('')
    kanban$.threads.set({})
  })
})

describe('nextRssAccountDisplayName', () => {
  const rssAccount = (overrides: Partial<Account>): Account =>
    testAccount({
      id: 'rss-1',
      email: 'rss-1.local',
      display_name: '',
      provider: 'rss',
      auth_type: 'rss',
      imap_host: '',
      imap_port: 0,
      smtp_host: '',
      smtp_port: 0,
      tls: false,
      ...overrides,
    }) as Account

  it('defaults to RSS when no feed account exists', () => {
    expect(nextRssAccountDisplayName([])).toBe('RSS')
    expect(nextRssAccountDisplayName([rssAccount({ id: 'acc1', provider: 'gmail', auth_type: 'gmail_oauth' })])).toBe(
      'RSS',
    )
  })

  it('skips names already taken by feed accounts', () => {
    const accounts = [rssAccount({ display_name: 'RSS' }), rssAccount({ id: 'rss-2', display_name: 'rss1' })]
    expect(nextRssAccountDisplayName(accounts)).toBe('RSS2')
  })
})
