import { afterEach, expect, it } from 'bun:test'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import type { Account, Folder } from '../../types'
import { accounts$ } from '../../states/accounts'
import { mail$ } from '../../states/mail'
import { recentThreadTransfers$ } from '../../states/recentThreadTransfers'
import { settleConfirm, ui$, type BulkSelectionItem } from '../../states/ui'
import { BulkActionBar } from './BulkActionBar'
import { ThreadMoveCopyItems } from './ThreadMoveCopyItems'

afterEach(() => {
  accounts$.set([])
  mail$.foldersByAccount.set({})
  recentThreadTransfers$.set([])
})

it('lists up to three valid, account-scoped recent targets of each action inside its flyout', async () => {
  accounts$.set([
    { id: 'acc', email: 'me@example.com' },
    { id: 'other', email: 'other@example.com' },
  ] as Account[])
  const folder = (id: string): Folder => ({
    id,
    name: id,
    account_id: 'acc',
    role: '',
    unread: 0,
    delimiter: '',
    notify: false,
  })
  mail$.foldersByAccount.set({ acc: ['INBOX', 'Work', 'Receipts', 'Older', 'A', 'B', 'C'].map(folder) })
  recentThreadTransfers$.set([
    { action: 'move', sourceAccountId: 'other', targetAccountId: 'other', targetFolderId: 'Work' },
    ...['INBOX', 'Deleted', 'Work', 'Receipts', 'Older', 'A', 'B', 'C'].map((targetFolderId) => ({
      action: targetFolderId === 'Receipts' ? ('copy' as const) : ('move' as const),
      sourceAccountId: 'acc',
      targetAccountId: 'acc',
      targetFolderId,
    })),
  ])
  const view = render(
    <ThreadMoveCopyItems threadId="acc#INBOX#thread" accountId="acc" folderId="INBOX" close={() => {}} />,
  )
  try {
    expect(view.getAllByRole('button').map((button) => button.textContent)).toEqual(['Move to...', 'Copy to...'])
    fireEvent.click(view.getByText('Move to...'))
    const titles = () =>
      Array.from(document.querySelectorAll('[data-thread-context-menu] span[title]')).map((span) => span.textContent)
    await waitFor(() => expect(titles()).toEqual(['Work', 'Older', 'A', 'me@example.com', 'other@example.com']))
    fireEvent.click(view.getByText('Move to...'))
    fireEvent.click(view.getByText('Copy to...'))
    await waitFor(() => expect(titles()).toEqual(['Receipts', 'me@example.com', 'other@example.com']))
  } finally {
    cleanup()
  }
})

it('nests every account in Move to and forwards the selected account', async () => {
  accounts$.set([
    { id: 'acc', email: 'me@example.com' },
    { id: 'other', email: 'other@example.com' },
  ] as Account[])
  const folders = (account_id: string): Folder[] =>
    ['INBOX', 'Work'].map((id) => ({ id, name: id, account_id, role: '', unread: 0, delimiter: '', notify: false }))
  mail$.foldersByAccount.set({ acc: folders('acc'), other: folders('other') })
  const moves: string[][] = []
  const view = render(
    <ThreadMoveCopyItems
      threadId="acc#INBOX#thread"
      accountId="acc"
      folderId="INBOX"
      close={() => {}}
      onMove={(...args) => {
        moves.push(args)
      }}
    />,
  )
  try {
    fireEvent.click(view.getByText('Move to...'))
    // Each account opens its folders one level further out; the thread's own
    // account leaves out its source INBOX.
    fireEvent.click(view.getByText('me@example.com'))
    await waitFor(() => expect(view.getByText('Work')).toBeTruthy())
    expect(view.queryByText('INBOX')).toBeNull()
    fireEvent.click(view.getByText('me@example.com'))
    fireEvent.click(view.getByText('other@example.com'))
    fireEvent.click(view.getByText('INBOX'))
    expect(moves).toEqual([['acc#INBOX#thread', 'other', 'INBOX']])
  } finally {
    cleanup()
  }
})

const folderNamed = (id: string): Folder => ({
  id,
  name: id,
  account_id: 'acc',
  role: '',
  unread: 0,
  delimiter: '/',
  notify: false,
})

/** Answers folder commands as a server holding INBOX and what gets created. */
function fakeBackend() {
  const previousGo = (window as any).go
  const calls: { method: string; payload: any }[] = []
  const folders = [folderNamed('INBOX')]
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (method: string, payload: any) => {
          calls.push({ method, payload })
          if (method === 'mail.folderCreate') {
            const created = folderNamed(payload.name)
            folders.push(created)
            return { folders: [created] }
          }
          if (method === 'mail.folderList') return { folders }
          if (method === 'mail.move') return { ok: true, moved: 1 }
          return {}
        },
      },
    },
  }
  return { calls, restore: () => ((window as any).go = previousGo) }
}

it('moves a thread into a folder made from its Move to menu', async () => {
  const backend = fakeBackend()
  accounts$.set([{ id: 'acc', email: 'me@example.com' }] as Account[])
  mail$.foldersByAccount.set({ acc: [folderNamed('INBOX')] })
  const moves: string[][] = []
  const view = render(
    <ThreadMoveCopyItems
      threadId="acc#INBOX#thread"
      accountId="acc"
      folderId="INBOX"
      close={() => {}}
      onMove={(...args) => {
        moves.push(args)
      }}
    />,
  )
  try {
    fireEvent.click(view.getByText('Move to...'))
    fireEvent.click(view.getByText('New folder or label'))
    settleConfirm(false)
    await Promise.resolve()
    expect(moves).toEqual([])

    fireEvent.click(view.getByText('New folder or label'))
    ui$.confirm.input.value.set('Work/2027')
    settleConfirm(true)
    await waitFor(() => expect(moves).toEqual([['acc#INBOX#thread', 'acc', 'Work/2027']]))
  } finally {
    cleanup()
    backend.restore()
  }
})

it('moves every selected thread into a folder made from the bulk menu', async () => {
  const backend = fakeBackend()
  accounts$.set([{ id: 'acc', email: 'me@example.com' }] as Account[])
  mail$.foldersByAccount.set({ acc: [folderNamed('INBOX')] })
  const items = ['a', 'b'].map((id) => ({
    key: id,
    kind: 'mail' as const,
    threadId: `acc#INBOX#${id}`,
    accountId: 'acc',
    folderId: 'INBOX',
  })) as BulkSelectionItem[]
  const view = render(<BulkActionBar items={items} />)
  try {
    fireEvent.click(view.getByLabelText('More'))
    fireEvent.click(view.getByText('Move to...'))
    fireEvent.click(view.getByText('New folder or label'))
    ui$.confirm.input.value.set('Work')
    settleConfirm(true)
    const moved = () => backend.calls.filter((call) => call.method === 'mail.move').map((call) => call.payload)
    await waitFor(() =>
      expect(moved()).toEqual(
        items.map((item) => ({ thread_id: item.threadId, target_folder_id: 'Work', target_account_id: 'acc' })),
      ),
    )
  } finally {
    cleanup()
    backend.restore()
  }
})
