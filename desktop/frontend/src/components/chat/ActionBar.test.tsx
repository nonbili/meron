import { testAccount } from '../../test/account'
import { afterEach, beforeEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import { ConversationActionBar } from './ActionBar'
import { accounts$ } from '../../states/accounts'
import { mail$ } from '../../states/mail'
import {
  DEFAULT_CONVERSATION_FOOTER_ACTIONS,
  sanitizeConversationFooterActions,
  sanitizeConversationToolbar,
  settings$,
} from '../../states/settings'
import { ui$ } from '../../states/ui'
import type { Message } from '../../types'

const thread: Message = {
  id: 'm1',
  thread_id: 't-1',
  message_id: 'm1@example.com',
  date: 1,
  account_id: 'acc-1',
  folder_id: 'INBOX',
  from_name: 'Alice',
  from_addr: 'alice@example.com',
  to: 'me@example.com',
  subject: 'Plans',
  preview: '',
  body: 'Hi',
  unread: false,
  starred: false,
  has_attachments: false,
}
const names = (view: ReturnType<typeof render>) =>
  [...view.container.querySelectorAll('footer button')].map((button) => button.textContent)

beforeEach(() => {
  ;(window as any).go = { main: { App: { Invoke: async () => ({}) } } }
  accounts$.set([testAccount({ id: 'acc-1', email: 'me@example.com', display_name: 'Me' })])
  mail$.threads.set([thread])
  mail$.messages.set([thread])
  ui$.selectedThread.set('t-1')
})
afterEach(() => {
  cleanup()
  settings$.conversationFooterActions.set(DEFAULT_CONVERSATION_FOOTER_ACTIONS)
  ui$.selectedThread.set('')
  ui$.tagThreadIds.set([])
  mail$.threads.set([])
  mail$.messages.set([])
  accounts$.set([])
  delete (window as any).go
})

it('has reply, forward and delete unless chosen otherwise', () => {
  const view = render(<ConversationActionBar thread={thread} />)
  // No Reply all: it would reach nobody else.
  expect(names(view)).toEqual(['Reply', 'Forward', 'Delete'])
})

it('shows the chosen buttons in their order', async () => {
  settings$.conversationFooterActions.set(['star', 'archive', 'move', 'unread', 'tags', 'reply'])
  const view = render(<ConversationActionBar thread={{ ...thread, starred: false }} />)
  expect(names(view)).toEqual(['Star', 'Archive thread', 'Move to...', 'Mark as unread', 'Tags', 'Reply'])

  // The live thread's state, not the one it was given.
  act(() => mail$.threads.set([{ ...thread, starred: true, unread: true }]))
  expect(names(view)).toContain('Unstar')
  expect(names(view)).toContain('Mark as read')

  fireEvent.click(view.getByRole('button', { name: 'Tags' }))
  expect(ui$.tagThreadIds.peek()).toEqual(['t-1'])

  await act(async () => {
    fireEvent.click(view.getByRole('button', { name: 'Move to...' }))
  })
  expect(document.querySelector('.menu-surface')?.textContent).toContain('Copy to')
})

it('lets marking unread be pinned to the toolbar too', () => {
  expect(sanitizeConversationToolbar(['unread', 'archive', 'reply'])).toEqual(['unread', 'archive'])
})

it('is not there with every button off', () => {
  settings$.conversationFooterActions.set([])
  const view = render(<ConversationActionBar thread={thread} />)
  expect(view.container.innerHTML).toBe('')
})

it('reads stored buttons, leaving out unknown ones', () => {
  expect(sanitizeConversationFooterActions(['move', 'nope', 'reply', 3])).toEqual(['move', 'reply'])
  expect(sanitizeConversationFooterActions([])).toEqual([])
  expect(sanitizeConversationFooterActions('reply')).toBeNull()
})
