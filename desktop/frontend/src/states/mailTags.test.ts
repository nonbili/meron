import { afterEach, expect, it } from 'bun:test'
import { waitFor } from '@testing-library/react'
import type { Message } from '../types'
import { mail$ } from './mail'
import { accounts$ } from './accounts'
import { testAccount } from '../test/account'
import { kanban$, kanbanBoardColumnKey, kanbanColumnKey } from './kanban'
import { setThreadsTags, toggleThreadTags } from './mailTags'
import { settings$ } from './settings'
import { clearBulkSelection, selectedBulkItems, setBulkSelection, ui$ } from './ui'

afterEach(() => {
  delete (window as any).go
  clearBulkSelection()
  kanban$.activeBoardId.set('')
  kanban$.threads.set({})
  settings$.kanbanBoards.set([])
  accounts$.set([])
  mail$.threads.set([])
  ui$.query.set('')
  ui$.selectedAccount.set('')
})

it('deselects the threads a tag column no longer lists, and no others', async () => {
  const column = { accountId: 'acc', folderId: 'INBOX', query: 'tag:todo' }
  settings$.kanbanBoards.set([{ id: 'board', name: 'Board', columns: [column] }])
  kanban$.activeBoardId.set('board')
  const held: Record<string, string[]> = { a: ['todo'], b: ['todo'] }
  const listed = () =>
    Object.entries(held)
      .filter(([, tags]) => tags.includes('todo'))
      .map(([thread_id, tags]) => ({ id: thread_id, thread_id, account_id: 'acc', date: 1, tags }) as Message)
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          if (command === 'mail.setTags') {
            held[payload.thread_id] = held[payload.thread_id].filter((tag) => !payload.remove.includes(tag))
            return { tags: held[payload.thread_id] }
          }
          return { threads: listed(), next_cursor: '' }
        },
      },
    },
  }
  kanban$.threads.set({ [kanbanColumnKey(column)]: listed() })
  const groupKey = `kanban:${kanbanBoardColumnKey('board', column)}`
  setBulkSelection(
    ['a', 'b'].map((threadId) => ({
      key: `${groupKey}:${threadId}`,
      groupKey,
      threadId,
      accountId: 'acc',
      folderId: 'INBOX',
      surface: 'kanban',
      kind: 'mail',
      unread: false,
      starred: false,
      draft: false,
      trash: false,
    })),
  )

  await setThreadsTags(['a'], [], ['todo'])
  await waitFor(() => expect(selectedBulkItems().map((item) => item.threadId)).toEqual(['b']))
})

it('leaves a search alone that is not for the tag, and knows of threads it left out', async () => {
  const calls: string[] = []
  ui$.selectedAccount.set('acc')
  ui$.query.set('tag:todo')
  const thread = (id: string, tags: string[]) => ({ id, thread_id: id, account_id: 'acc', date: 1, tags }) as Message
  mail$.threads.set([thread('a', ['todo', 'work']), thread('b', ['todo'])])
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string) => {
          calls.push(command)
          return command === 'mail.setTags' ? { tags: ['todo', 'work'] } : { threads: [], next_cursor: '' }
        },
      },
    },
  }
  // A menu opened before `a` got the tag.
  const shown = new Map([
    ['a', ['todo']],
    ['b', ['todo']],
  ])
  const tags = await toggleThreadTags(['a', 'b'], 'work', () => shown)
  expect(tags.get('a')).toEqual(['todo', 'work'])
  expect(tags.get('b')).toEqual(['todo', 'work'])
  expect(calls).toEqual(['mail.setTags'])
})

it('reads a search for a tag again once the tag is taken off', async () => {
  accounts$.set([testAccount({ id: 'acc', email: 'me@example.com' })])
  ui$.selectedAccount.set('acc')
  ui$.selectedFolder.set('INBOX')
  ui$.query.set('tag:todo')
  setBulkSelection([
    {
      key: 'thread-list:a',
      groupKey: 'thread-list:acc',
      threadId: 'a',
      accountId: 'acc',
      folderId: 'INBOX',
      surface: 'thread-list',
      kind: 'mail',
      unread: false,
      starred: false,
      draft: false,
      trash: false,
    },
  ])
  const thread = { id: 'a', thread_id: 'a', account_id: 'acc', folder_id: 'INBOX', date: 1, tags: ['todo'] } as Message
  mail$.threads.set([thread])
  let release = () => {}
  const live = new Promise<void>((resolve) => {
    release = resolve
  })
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          if (command === 'mail.setTags') return { tags: [] }
          // The server's part of the search is slow.
          if (command === 'mail.threadList' && payload.refresh) await live
          return { threads: [], folders: [], next_cursor: '' }
        },
      },
    },
  }
  await setThreadsTags(['a'], [], ['todo'])
  await waitFor(() => expect(mail$.threads.peek()).toEqual([]))
  expect(selectedBulkItems()).toEqual([])
  release()
})
