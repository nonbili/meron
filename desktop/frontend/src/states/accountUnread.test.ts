import { describe, expect, it } from 'bun:test'
import type { Account, Folder } from '../types'
// Initialize the account/boot dependency graph before importing mail folders.
import './accounts'
import { accountUnread } from './mailFolders'

const folder = (id: string, role: string, unread: number) => ({ id, account_id: 'a', name: id, role, unread }) as Folder

describe('accountUnread', () => {
  const folders = [folder('INBOX', 'inbox', 2), folder('News', 'folder', 3), folder('Tech', 'folder', 4)]

  it('counts only the Inbox of a mail account', () => {
    const account = { id: 'mail', provider: 'imap', auth_type: 'password' } as Account
    expect(accountUnread(account, account.id, folders)).toBe(2)
  })

  it('counts every folder of a feed account', () => {
    const account = { id: 'rss-1', provider: 'rss', auth_type: 'rss' } as Account
    expect(accountUnread(account, account.id, folders)).toBe(9)
    expect(accountUnread(account, account.id, [folder('INBOX', 'inbox', 0), folder('News', 'folder', 5)])).toBe(5)
    expect(accountUnread(account, account.id, undefined)).toBe(0)
  })
})
