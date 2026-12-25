import { afterEach, beforeEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'

window.history.replaceState({}, '', '/?threadWindow=session&chat=1')
const { ChatWindow } = await import('./ChatWindow')
const { chatWindow } = await import('./lib/windowSession')
const { attached$ } = await import('./states/chatFiles')
const { drafts$, forgetDrafts } = await import('./states/chatDrafts')
const { chats$, signOutOfChat } = await import('./states/chats')
const { closeChat } = await import('./states/chatTabs')

const bob = {
  account_id: 'a1',
  id: 7,
  title: 'Bob',
  kind: 'direct',
  can_send: true,
  can_send_files: true,
  joined: true,
}
const eve = { ...bob, id: 8, title: 'Eve' }
let calls: { command: string; params: any }[]
let events: Record<string, (detail: any) => void>
let draft: string
let accounts: unknown[]
const called = (command: string) => calls.filter((call) => call.command === command).map(({ params }) => params)

beforeEach(() => {
  calls = []
  events = {}
  draft = 'half a tho'
  accounts = [{ id: 'a1', service: 'matrix', name: 'Ada' }]
  const w = window as any
  w.runtime = { ...w.runtime, EventsOn: (name: string, on: any) => ((events[name] = on), () => delete events[name]) }
  const file = { id: 'f', key: 'outgoing/f', filename: 'plan.txt', mime: 'text/plain', size: 3 }
  const answers: Record<string, (params: any) => unknown> = {
    'threadWindow.get': () => ({ chat: { account_id: 'a1', chat_id: 7, files: [file] } }),
    'app.prefsGet': () => ({ prefs: {} }),
    'chat.accounts': () => ({ services: ['matrix'], accounts }),
    'chat.list': () => ({ chats: [bob, eve], folders: [] }),
    'chat.messages': ({ chat_id }) => ({
      chat: chat_id === 7 ? bob : eve,
      messages: [],
      next: '',
      missing_newest: false,
      draft: draft && chat_id === 7 ? { text: draft, mentions: [], reply_to: null } : null,
    }),
  }
  const Invoke = async (command: string, params: any) => {
    calls.push({ command, params })
    return answers[command]?.(params) ?? { ok: true }
  }
  w.go = { main: { App: { Invoke } } }
})

afterEach(() => {
  cleanup()
  closeChat()
  forgetDrafts('a1')
  attached$.set({ files: {}, reading: {} })
})

const input = (view: ReturnType<typeof render>) => view.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement

it('shows its chat with what was being written, and saves that when it closes', async () => {
  expect(chatWindow).toBe(true)
  const view = render(<ChatWindow session="session" />)
  await view.findByText('plan.txt')
  await waitFor(() => expect(input(view).value).toBe('half a tho'))
  expect(document.title).toBe('Bob — Meron')
  fireEvent.change(input(view), { target: { value: 'half a thought' } })
  await act(async () => events['threadWindow.closeRequested']({ session: 'session', request: 1 }))
  await waitFor(() => expect(called('threadWindow.close')).toHaveLength(1))
  expect(called('chat.saveDraft').at(-1)).toMatchObject({ chat_id: 7, text: 'half a thought' })
})

it('goes by what another window wrote meanwhile', async () => {
  const view = render(<ChatWindow session="session" />)
  await waitFor(() => expect(input(view).value).toBe('half a tho'))
  await act(async () => void fireEvent.blur(window))
  draft = 'written elsewhere'
  await act(async () => void fireEvent.focus(window))
  await waitFor(() => expect(input(view).value).toBe('written elsewhere'))
  await act(async () => void fireEvent.blur(window))
  // Sent there.
  draft = ''
  await act(async () => void fireEvent.focus(window))
  await waitFor(() => expect(input(view).value).toBe(''))
  // Something else happening, and saves that come late, don't end that.
  await act(async () => void fireEvent.blur(window))
  draft = 'one'
  await act(async () => events['chat.changed']({ account_id: 'a1', chat_ids: [7] }))
  await waitFor(() => expect(input(view).value).toBe('one'))
  draft = 'one two'
  await act(async () => void fireEvent.focus(window))
  await waitFor(() => expect(input(view).value).toBe('one two'))
  draft = 'one two three'
  await act(async () => events['chat.draftSaved']({ account_id: 'a1', chat_id: 7 }))
  await waitFor(() => expect(input(view).value).toBe('one two three'))
  // What is typed here is kept from that.
  fireEvent.change(input(view), { target: { value: 'mine' } })
  draft = 'old'
  await act(async () => void fireEvent.focus(window))
  expect(drafts$.text['a1:7'].peek()).toBe('mine')
})

it('comes back to its chat, and closes with its account', async () => {
  const view = render(<ChatWindow session="session" />)
  await view.findByRole('region', { name: 'Bob' })
  await act(async () => events['threadWindow.showChat']({ session: 'session', chat: { account_id: 'a1', chat_id: 8 } }))
  await view.findByRole('region', { name: 'Eve' })
  expect(called('threadWindow.close')).toEqual([])
  await act(() => signOutOfChat('a1', true))
  expect(chats$.selected.peek()).toBe('')
  await waitFor(() => expect(called('threadWindow.close').length).toBeGreaterThan(0))
})

it('closes once its account, the only one, was removed in another window', async () => {
  const view = render(<ChatWindow session="session" />)
  await view.findByRole('region', { name: 'Bob' })
  accounts = []
  await act(async () => events['chat.changed']({ account_id: 'a1', chat_ids: [] }))
  await waitFor(() => expect(called('threadWindow.close').length).toBeGreaterThan(0))
})
