import { testAccount } from '../test/account'
import { describe, expect, it } from 'bun:test'
import type { Account, Folder, Message } from '../types'
import {
  filterThreads,
  folderMenuName,
  isAllFeedsThreadId,
  isRssAccount,
  labelThreads,
  newestThreadFirst,
} from './threadActions'

const thread = (overrides: Partial<Message>): Message =>
  ({ thread_id: 't', unread: false, starred: false, ...overrides }) as Message

const threads = [
  thread({ thread_id: 'a', unread: true }),
  thread({ thread_id: 'b', starred: true }),
  thread({ thread_id: 'c' }),
]

describe('filterThreads', () => {
  it("returns all threads for mode 'all'", () => {
    expect(filterThreads(threads, 'all')).toEqual(threads)
  })

  it("keeps only unread threads for mode 'unread'", () => {
    expect(filterThreads(threads, 'unread').map((t) => t.thread_id)).toEqual(['a'])
  })

  it("keeps only starred threads for mode 'starred'", () => {
    expect(filterThreads(threads, 'starred').map((t) => t.thread_id)).toEqual(['b'])
  })

  it('keeps RSS feeds containing starred items without marking the feed starred', () => {
    const feed = thread({ thread_id: 'feed', starred: false, has_starred_items: true })
    expect(filterThreads([...threads, feed], 'starred').map((t) => t.thread_id)).toEqual(['b', 'feed'])
  })

  it('keeps the open thread visible via keepId even when it no longer matches', () => {
    expect(filterThreads(threads, 'unread', 'c').map((t) => t.thread_id)).toEqual(['a', 'c'])
  })

  it('keeps threads listed in keepIds', () => {
    expect(filterThreads(threads, 'starred', undefined, { c: true }).map((t) => t.thread_id)).toEqual(['b', 'c'])
  })

  it('combines the attachments toggle with the read-state mode', () => {
    const files = [
      thread({ thread_id: 'unread-files', unread: true, has_attachments: true }),
      thread({ thread_id: 'read-files', has_attachments: true }),
      thread({ thread_id: 'unread-plain', unread: true }),
    ]
    const ids = (list: Message[]) => list.map((t) => t.thread_id)
    expect(ids(filterThreads(files, 'all', undefined, undefined, true))).toEqual(['unread-files', 'read-files'])
    expect(ids(filterThreads(files, 'unread', undefined, undefined, true))).toEqual(['unread-files'])
  })
})

describe('isRssAccount', () => {
  const account = (overrides: Partial<Account>): Account =>
    testAccount({
      id: 'acc1',
      email: 'me@example.com',
      display_name: 'Me',
      provider: 'imap',
      auth_type: 'password',
      imap_host: '',
      imap_port: 993,
      smtp_host: '',
      smtp_port: 465,
      tls: true,
      ...overrides,
    })

  it('detects rss provider, rss auth_type, and rss- id prefix', () => {
    expect(isRssAccount(account({ provider: 'rss' }), 'x')).toBe(true)
    expect(isRssAccount(account({ auth_type: 'rss' }), 'x')).toBe(true)
    expect(isRssAccount(undefined, 'rss-feeds')).toBe(true)
  })

  it('is false for a plain mail account', () => {
    expect(isRssAccount(account({ provider: 'gmail', auth_type: 'gmail_oauth' }), 'acc1')).toBe(false)
  })
})

describe('the RSS "All" card', () => {
  it('is told apart from feeds by its thread id', () => {
    expect(isAllFeedsThreadId('rss-a#rss#all')).toBe(true)
    expect(isAllFeedsThreadId('rss-a#rss#feed-1')).toBe(false)
    expect(isAllFeedsThreadId('rss-a#rss#all.TmV3cw')).toBe(true)
    expect(isAllFeedsThreadId('rss-a#rss#all.TmV3cw#feed-1#item')).toBe(false)
  })

  it('stays first among cards as new as it', () => {
    const all = thread({ thread_id: 'rss-a#rss#all', all_feeds: true, date: 200 })
    const rows = [
      thread({ thread_id: 'rss-a#rss#feed-1', date: 100 }),
      thread({ thread_id: 'rss-a#rss#feed-2', date: 200 }),
      all,
    ]
    expect(rows.sort(newestThreadFirst).map((row) => row.thread_id)).toEqual([
      'rss-a#rss#all',
      'rss-a#rss#feed-2',
      'rss-a#rss#feed-1',
    ])
  })

  it('takes the app’s name for it and leaves feeds alone', () => {
    const feed = thread({ thread_id: 'rss-a#rss#feed-1', from_name: 'Feed', subject: 'Feed' })
    const rows = [thread({ thread_id: 'rss-a#rss#all', all_feeds: true, from_name: 'All', subject: 'All' }), feed]
    const labelled = labelThreads(rows)
    expect(labelled[0]).toMatchObject({ from_name: 'All articles', subject: 'All articles' })
    expect(labelled[1]).toBe(feed)
    expect(labelThreads([feed])[0]).toBe(feed)
    expect(labelThreads(undefined)).toEqual([])
  })
})

describe('folderMenuName', () => {
  const folder = (role: string, account_id = 'acc') => ({ id: 'x', account_id, name: 'INBOX', role }) as Folder

  it('names an inbox as the header does', () => {
    expect(folderMenuName(folder('inbox'), 'INBOX')).toBe('Inbox')
    expect(folderMenuName(folder('inbox'), 'INBOX', true)).toBe('All feeds')
  })

  it('leaves other folders, and the unified inbox, their names', () => {
    expect(folderMenuName(folder(''), 'Travel')).toBe('Travel')
    expect(folderMenuName(folder('inbox', 'unified'), 'Unified inbox')).toBe('Unified inbox')
    expect(folderMenuName(undefined, 'Projects')).toBe('Projects')
  })
})
