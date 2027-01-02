import { afterEach, expect, it } from 'bun:test'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import type { Message } from '../../types'
import { mail$ } from '../../states/mail'
import { ui$ } from '../../states/ui'
import { ThreadTagItem } from './ThreadTagItem'

type SetTags = { thread_id: string; add: string[]; remove: string[] }

const THREAD = 'acc#INBOX#thread'

// A core holding `tags`, whose mail.setTags answers wait for `gate` when given.
function stubCore(tags: string[], counts: { tag: string; count: number }[], gate?: Promise<void>) {
  const calls: SetTags[] = []
  let held = tags
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: SetTags) => {
          if (command === 'mail.tagList') return { tags: counts }
          if (command !== 'mail.setTags') return {}
          calls.push(payload)
          await gate
          held = [...held.filter((tag) => !payload.remove.includes(tag)), ...payload.add].sort()
          return { tags: held }
        },
      },
    },
  }
  mail$.threads.set([{ thread_id: THREAD, tags } as Message])
  return calls
}

const flyoutRows = () =>
  Array.from(document.querySelectorAll('[data-thread-context-menu] button')).map((button) => [
    button.textContent,
    button.getAttribute('aria-pressed'),
  ])

afterEach(() => {
  cleanup()
  delete (window as any).go
  mail$.threads.set([])
  ui$.tagThreadIds.set([])
})

it('lists the thread tags, then the most used others, and keeps rows in place across toggles', async () => {
  const calls = stubCore(
    ['work'],
    [
      { tag: 'rare', count: 1 },
      { tag: 'work', count: 5 },
      { tag: 'common', count: 9 },
    ],
  )
  const view = render(<ThreadTagItem key={THREAD} threadIds={[THREAD]} close={() => {}} />)
  await waitFor(() => expect(view.getByRole('button').getAttribute('aria-haspopup')).toBe('menu'))
  fireEvent.click(view.getByText('Tags'))
  await waitFor(() =>
    expect(flyoutRows()).toEqual([
      ['work', 'true'],
      ['common', 'false'],
      ['rare', 'false'],
      ['Add a tag', null],
    ]),
  )

  fireEvent.click(view.getByText('common'))
  await waitFor(() => expect(flyoutRows()[1]).toEqual(['common', 'true']))
  fireEvent.click(view.getByText('work'))
  await waitFor(() => expect(flyoutRows()[0]).toEqual(['work', 'false']))

  expect(calls.map(({ add, remove }) => ({ add, remove }))).toEqual([
    { add: ['common'], remove: [] },
    { add: [], remove: ['work'] },
  ])
  expect(flyoutRows().map(([label]) => label)).toEqual(['work', 'common', 'rare', 'Add a tag'])
})

it('lets two quick clicks on one row cancel out', async () => {
  let release = () => {}
  const gate = new Promise<void>((resolve) => {
    release = resolve
  })
  const calls = stubCore([], [{ tag: 'common', count: 9 }], gate)
  const view = render(<ThreadTagItem key={THREAD} threadIds={[THREAD]} close={() => {}} />)
  await waitFor(() => expect(view.getByRole('button').getAttribute('aria-haspopup')).toBe('menu'))
  fireEvent.click(view.getByText('Tags'))
  await waitFor(() => expect(flyoutRows().length).toBe(2))

  fireEvent.click(view.getByText('common'))
  fireEvent.click(view.getByText('common'))
  release()

  await waitFor(() => expect(calls.length).toBe(2))
  expect(calls.map(({ add, remove }) => ({ add, remove }))).toEqual([
    { add: ['common'], remove: [] },
    { add: [], remove: ['common'] },
  ])
  await waitFor(() => expect(flyoutRows()[0]).toEqual(['common', 'false']))
})

it('stays open while the pointer crosses to the flyout, and closes once it has left', async () => {
  stubCore(['work'], [])
  const view = render(<ThreadTagItem key={THREAD} threadIds={[THREAD]} close={() => {}} />)
  const row = view.getByText('Tags').closest('div') as HTMLElement
  fireEvent.mouseEnter(row)
  await waitFor(() => expect(flyoutRows().length).toBe(2))

  fireEvent.mouseLeave(row)
  fireEvent.mouseEnter(row)
  await new Promise((resolve) => setTimeout(resolve, 250))
  expect(flyoutRows().length).toBe(2)

  fireEvent.mouseLeave(row)
  await waitFor(() => expect(flyoutRows().length).toBe(0))
})

it('lets a click from a reopened menu cancel out one still in flight', async () => {
  let release = () => {}
  const gate = new Promise<void>((resolve) => {
    release = resolve
  })
  const calls = stubCore([], [{ tag: 'common', count: 9 }], gate)
  const open = async () => {
    const view = render(<ThreadTagItem key={THREAD} threadIds={[THREAD]} close={() => {}} />)
    await waitFor(() => expect(view.getByRole('button').getAttribute('aria-haspopup')).toBe('menu'))
    fireEvent.click(view.getByText('Tags'))
    await waitFor(() => expect(flyoutRows().length).toBe(2))
    fireEvent.click(view.getByText('common'))
    return view
  }
  ;(await open()).unmount()
  await open()
  release()

  await waitFor(() => expect(calls.length).toBe(2))
  expect(calls.map(({ add, remove }) => ({ add, remove }))).toEqual([
    { add: ['common'], remove: [] },
    { add: [], remove: ['common'] },
  ])
})

it('keeps toggling from its own answers once the thread has left every view', async () => {
  const calls = stubCore(['work'], [])
  const view = render(<ThreadTagItem key={THREAD} threadIds={[THREAD]} close={() => {}} />)
  fireEvent.click(view.getByText('Tags'))
  await waitFor(() => expect(flyoutRows().length).toBe(2))

  fireEvent.click(view.getByText('work'))
  await waitFor(() => expect(flyoutRows()[0]).toEqual(['work', 'false']))
  mail$.threads.set([])
  fireEvent.click(view.getByText('work'))
  await waitFor(() => expect(flyoutRows()[0]).toEqual(['work', 'true']))
  fireEvent.click(view.getByText('work'))
  await waitFor(() => expect(flyoutRows()[0]).toEqual(['work', 'false']))

  expect(calls.map(({ add, remove }) => ({ add, remove }))).toEqual([
    { add: [], remove: ['work'] },
    { add: ['work'], remove: [] },
    { add: [], remove: ['work'] },
  ])
})

it('opens the tag dialog from the row when there is nothing to list', async () => {
  stubCore([], [])
  let closed = 0
  const view = render(<ThreadTagItem key={THREAD} threadIds={[THREAD]} close={() => closed++} />)
  fireEvent.click(view.getByText('Tags'))
  expect(closed).toBe(1)
  expect(ui$.tagThreadIds.peek()).toEqual([THREAD])
})

it('hands adding a tag to the dialog', async () => {
  stubCore(['work'], [])
  let closed = 0
  const view = render(<ThreadTagItem key={THREAD} threadIds={[THREAD]} close={() => closed++} />)
  fireEvent.click(view.getByText('Tags'))
  await waitFor(() => expect(flyoutRows().length).toBe(2))
  fireEvent.click(view.getByText('Add a tag'))
  expect(closed).toBe(1)
  expect(ui$.tagThreadIds.peek()).toEqual([THREAD])
})

it('tells tags all, some or none of several threads have apart, and changes only the one clicked', async () => {
  const held: Record<string, string[]> = { a: ['shared', 'work'], b: ['shared'], c: ['own', 'shared'] }
  const calls: SetTags[] = []
  let refuse = ''
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: SetTags) => {
          if (command === 'mail.tagList') return { tags: [{ tag: 'common', count: 9 }] }
          if (command !== 'mail.setTags') return {}
          calls.push(payload)
          if (payload.thread_id === refuse) throw new Error('no such thread')
          const kept = held[payload.thread_id].filter((tag) => !payload.remove.includes(tag))
          held[payload.thread_id] = [...kept, ...payload.add].sort()
          return { tags: held[payload.thread_id] }
        },
      },
    },
  }
  mail$.threads.set(Object.entries(held).map(([thread_id, tags]) => ({ thread_id, tags }) as Message))
  const view = render(<ThreadTagItem threadIds={['a', 'b', 'c']} close={() => {}} />)
  fireEvent.click(view.getByText('Tags'))
  await waitFor(() =>
    expect(flyoutRows()).toEqual([
      ['shared', 'true'],
      ['own', 'mixed'],
      ['work', 'mixed'],
      ['common', 'false'],
      ['Add a tag', null],
    ]),
  )

  // Given to those without it, and only then taken from all.
  fireEvent.click(view.getByText('work'))
  await waitFor(() => expect(flyoutRows()[2]).toEqual(['work', 'true']))
  expect(calls.map((call) => call.thread_id)).toEqual(['b', 'c'])
  fireEvent.click(view.getByText('shared'))
  await waitFor(() => expect(flyoutRows()[0]).toEqual(['shared', 'false']))
  expect(held).toEqual({ a: ['work'], b: ['work'], c: ['own', 'work'] })
  expect(mail$.threads.peek().map((thread) => thread.tags)).toEqual([['work'], ['work'], ['own', 'work']])

  refuse = 'b'
  fireEvent.click(view.getByText('common'))
  await waitFor(() => expect(flyoutRows()[3]).toEqual(['common', 'mixed']))
  expect(held.b).toEqual(['work'])

  fireEvent.click(view.getByText('Add a tag'))
  expect(ui$.tagThreadIds.peek()).toEqual(['a', 'b', 'c'])
})
