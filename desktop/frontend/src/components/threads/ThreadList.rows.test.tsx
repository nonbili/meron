import { afterEach, beforeEach, expect, it, mock } from 'bun:test'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import { accounts$ } from '../../states/accounts'
import { mail$ } from '../../states/mail'
import { ui$ } from '../../states/ui'
import type { Account, Message } from '../../types'

// Counts the rows drawn, by the sender each asks an avatar for (the header's is an
// account's, named by its address).
const drawn: string[] = []
mock.module('../avatar/Avatar', () => ({
  Avatar: ({ name }: { name: string }) => {
    if (!name.includes('@')) drawn.push(name)
    return null
  },
}))
const { ThreadList } = await import('./ThreadList')

const thread = (id: string) =>
  ({
    id,
    thread_id: id,
    account_id: 'acc-1',
    folder_id: 'INBOX',
    from_name: id,
    from_addr: 'grace@example.com',
    to: '',
    subject: `About ${id}`,
    preview: '',
    date: 100,
    unread: false,
  }) as Message

const previousGo = (window as any).go
beforeEach(() => {
  ;(window as any).go = { main: { App: { Invoke: async () => ({ messages: [], next: '' }) } } }
  accounts$.set([{ id: 'acc-1', email: 'ada@example.com', provider: 'imap' } as Account])
  ui$.assign({ selectedAccount: 'acc-1', selectedFolder: 'INBOX', selectedThread: '', filterMode: 'all', query: '' })
  mail$.assign({ threads: [thread('one'), thread('two'), thread('three')], threadsCursor: '' })
})
afterEach(() => {
  cleanup()
  mail$.threads.set([])
  accounts$.set([])
  ui$.assign({ selectedAccount: '', selectedThread: '' })
  ;(window as any).go = previousGo
})

it('redraws only the rows that change', async () => {
  const view = render(<ThreadList />)
  expect(new Set(drawn)).toEqual(new Set(['one', 'two', 'three']))

  drawn.length = 0
  await act(async () => ui$.selectedThread.set('two'))
  expect(new Set(drawn)).toEqual(new Set(['two']))

  drawn.length = 0
  await act(async () =>
    mail$.threads.set(mail$.threads.peek().map((row) => (row.id === 'three' ? { ...row, starred: true } : row))),
  )
  expect(new Set(drawn)).toEqual(new Set(['three']))

  // A row that wasn't redrawn still acts on the list as it is now.
  await act(async () => void fireEvent.click(view.getByText('About one')))
  expect(ui$.selectedThread.peek()).toBe('one')
})
