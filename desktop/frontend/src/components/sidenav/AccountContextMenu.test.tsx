import { testAccount } from '../../test/account'
import { afterEach, beforeEach, expect, it } from 'bun:test'
import { cleanup, render } from '@testing-library/react'
import { mail$ } from '../../states/mail'
import type { Folder } from '../../types'
import { AccountContextMenu } from './AccountContextMenu'

let previousFolders: Record<string, Folder[]>

beforeEach(() => {
  previousFolders = mail$.foldersByAccount.peek()
})

afterEach(() => {
  cleanup()
  mail$.foldersByAccount.set(previousFolders)
})

const folders = (accountId: string, inboxId: string, inboxUnread = 0): Folder[] => [
  {
    id: inboxId,
    account_id: accountId,
    name: 'Inbox',
    role: 'inbox',
    unread: inboxUnread,
    delimiter: '',
    notify: false,
  },
  { id: 'News', account_id: accountId, name: 'News', role: 'folder', unread: 4, delimiter: '', notify: false },
]

const markAllRead = (account: ReturnType<typeof testAccount>) => {
  const view = render(<AccountContextMenu account={account} x={0} y={0} onClose={() => {}} />)
  return view.getByRole('button', { name: 'Mark all as read' }) as HTMLButtonElement
}

it('offers Mark all as read on a feed account whose unread articles are all filed in folders', () => {
  const account = testAccount({ id: 'rss-1', email: 'rss-1.local', provider: 'rss', auth_type: 'rss' })
  // Its Inbox ("All feeds") counts the articles filed in its folders too.
  mail$.foldersByAccount.set({ 'rss-1': folders('rss-1', 'inbox', 4) })

  expect(markAllRead(account).disabled).toBe(false)
})

it('keeps Mark all as read off on a mail account whose Inbox is read', () => {
  const account = testAccount({ id: 'mail-1', email: 'one@example.com' })
  mail$.foldersByAccount.set({ 'mail-1': folders('mail-1', 'INBOX') })

  expect(markAllRead(account).disabled).toBe(true)
})
