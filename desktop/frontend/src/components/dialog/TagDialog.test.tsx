import { afterEach, expect, it } from 'bun:test'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import type { Message } from '../../types'
import { mail$ } from '../../states/mail'
import { TagDialog } from './TagDialog'

type SetTags = { thread_id: string; add: string[]; remove: string[] }

afterEach(() => {
  cleanup()
  delete (window as any).go
  mail$.threads.set([])
})

it('shows how many of the threads have a tag, and gives it to the rest or takes it off', async () => {
  const held: Record<string, string[]> = { a: ['shared', 'work'], b: ['shared'] }
  const calls: SetTags[] = []
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: SetTags) => {
          if (command === 'mail.tagList') return { tags: [{ tag: 'work', count: 1 }] }
          if (command !== 'mail.setTags') return {}
          calls.push(payload)
          if (payload.add.includes('no good')) throw new Error('invalid tag')
          const kept = held[payload.thread_id].filter((tag) => !payload.remove.includes(tag))
          held[payload.thread_id] = [...new Set([...kept, ...payload.add])].sort()
          return { tags: held[payload.thread_id] }
        },
      },
    },
  }
  mail$.threads.set(Object.entries(held).map(([thread_id, tags]) => ({ thread_id, tags }) as Message))
  const view = render(<TagDialog threadIds={['a', 'b']} />)
  expect(view.getByLabelText('Remove shared').textContent).toBe('shared')
  expect(view.getByLabelText('Remove work').textContent).toBe('work1/2')

  fireEvent.click(await view.findByText('work', { selector: 'button:not([aria-label])' }))
  await waitFor(() => expect(view.getByLabelText('Remove work').textContent).toBe('work'))
  // Not to the one that has it, perhaps on only some of its messages.
  expect(calls.map((call) => call.thread_id)).toEqual(['b'])
  mail$.threads.set(
    mail$.threads.peek().map((thread) => ({ ...thread, tags: thread.thread_id === 'a' ? ['shared'] : [] })),
  )
  held.a = ['shared']
  held.b = []
  calls.length = 0
  const box = view.getByPlaceholderText('Add a tag')
  fireEvent.change(box, { target: { value: '#Shared' } })
  fireEvent.keyDown(box, { key: 'Enter' })
  await waitFor(() => expect(calls.map((call) => call.thread_id)).toEqual(['b']))
  await waitFor(() => expect((box as HTMLInputElement).value).toBe(''))
  held.a = held.b = ['shared', 'work']
  fireEvent.click(view.getByLabelText('Remove shared'))
  await waitFor(() => expect(view.queryByLabelText('Remove shared')).toBeNull())
  expect(held).toEqual({ a: ['work'], b: ['work'] })

  const input = view.getByPlaceholderText('Add a tag')
  fireEvent.change(input, { target: { value: 'no good' } })
  fireEvent.keyDown(input, { key: 'Enter' })
  expect(await view.findByText(/Use letters, numbers/)).toBeTruthy()
  expect(held).toEqual({ a: ['work'], b: ['work'] })
})

it('keeps a newer change when an older one is slow to be answered', async () => {
  const held: Record<string, string[]> = { a: ['one', 'two'], b: ['one', 'two'] }
  let release = () => {}
  const gate = new Promise<void>((resolve) => {
    release = resolve
  })
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: SetTags) => {
          if (command !== 'mail.setTags') return { tags: [] }
          const tags = held[payload.thread_id].filter((tag) => !payload.remove.includes(tag))
          held[payload.thread_id] = tags
          if (payload.thread_id === 'b' && payload.remove.includes('one')) await gate
          return { tags }
        },
      },
    },
  }
  mail$.threads.set(Object.entries(held).map(([thread_id, tags]) => ({ thread_id, tags }) as Message))
  const view = render(<TagDialog threadIds={['a', 'b']} />)
  fireEvent.click(view.getByLabelText('Remove one'))
  fireEvent.click(view.getByLabelText('Remove two'))
  await new Promise((resolve) => setTimeout(resolve, 20))
  release()
  await waitFor(() => expect(view.queryByLabelText('Remove two')).toBeNull())
  expect(view.queryByLabelText('Remove one')).toBeNull()
  expect(mail$.threads.peek().map((thread) => thread.tags)).toEqual([[], []])
})
