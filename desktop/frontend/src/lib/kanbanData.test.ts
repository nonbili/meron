import { compose$ } from '../states/composeState'
import { testAccount } from '../test/account'
import { beforeEach, describe, expect, it } from 'bun:test'
import { accounts$ } from '../states/accounts'
import { t } from './i18n'
import {
  editKanbanSearchColumn,
  getKanbanColumns,
  kanban$,
  narrowKanbanQuery,
  saveKanbanSearchColumn,
  setGlobalKanbanAttachmentsOnly,
  setGlobalKanbanFilter,
} from '../states/kanban'
import { mail$, releaseRemovedThread, suppressRemovedThread } from '../states/mail'
import { ui$ } from '../states/ui'
import { settings$ } from '../states/settings'
import type { Account, Folder } from '../types'
import {
  KANBAN_DROP_REASONS,
  columnReadsTags,
  columnTag,
  KANBAN_MOVE_MESSAGES,
  accountLabel,
  activeKanbanColumnAttachmentsOnly,
  activeKanbanColumnFilter,
  activeKanbanColumnQuery,
  columnDropTargetClass,
  restrictColumnDragToHorizontal,
  columnEmptyText,
  columnSearchActive,
  folderLabel,
  folderMatches,
  foreignFolderLabel,
  isUnifiedStarredColumn,
  isRSSAccount,
  kanbanColumnMatchesMailEvent,
  kanbanColumnUnreadCount,
  loadKanbanColumn,
  loadMoreKanbanColumn,
  mergeLabelFolders,
  nextFoldersSnapshot,
  resolveKanbanMove,
  searchColumnLabel,
  searchScopeColumn,
  searchTargets,
  subscribeKanbanMailReloads,
  syncFolderAndWait,
  syncKanbanColumn,
} from './kanbanData'

const account = (id: string): Account =>
  testAccount({
    id,
    email: `${id}@example.com`,
    display_name: id,
    provider: 'imap',
    auth_type: 'password',
    imap_host: '',
    imap_port: 993,
    smtp_host: '',
    smtp_port: 465,
    tls: true,
  })

beforeEach(() => {
  accounts$.set([])
  kanban$.threads.set({})
  kanban$.unreadCounts.set({})
  kanban$.loading.set({})
  kanban$.cursors.set({})
  kanban$.accountCursors.set({})
  kanban$.loadingMore.set({})
  kanban$.filters.set({})
  kanban$.globalFilter.set('all')
  kanban$.searchFolderScope.set('folder')
  mail$.readThreads.set({})
  mail$.foldersByAccount.set({})
  ;(window as any).go = undefined
  ;(window as any).runtime = undefined
})

const message = (overrides: Partial<import('../types').Message>): import('../types').Message => ({
  id: 'm',
  account_id: 'acc1',
  folder_id: 'INBOX',
  thread_id: 't',
  from_name: '',
  from_addr: '',
  to: '',
  subject: '',
  preview: '',
  body: '',
  date: 0,
  unread: false,
  starred: false,
  has_attachments: false,
  ...overrides,
})

describe('searchScopeColumn', () => {
  it("returns null for empty and 'all' scopes", () => {
    expect(searchScopeColumn('')).toBeNull()
    expect(searchScopeColumn('all')).toBeNull()
  })

  it('splits an account/folder scope on newline', () => {
    expect(searchScopeColumn('acc1\nINBOX')).toEqual({ accountId: 'acc1', folderId: 'INBOX' })
  })

  it('returns null for a malformed scope', () => {
    expect(searchScopeColumn('acc1')).toBeNull()
  })
})

describe('searchTargets', () => {
  const columns = [
    { accountId: 'acc1', folderId: 'INBOX' },
    { accountId: 'acc2', folderId: 'INBOX' },
  ]

  it("returns all columns for scope 'all'", () => {
    expect(searchTargets(columns, 'all')).toEqual(columns)
  })

  it('returns only the scoped column', () => {
    expect(searchTargets(columns, 'acc2\nINBOX')).toEqual([columns[1]])
  })

  it('reaches saved search columns, and scopes to one apart from its folder', () => {
    const saved = { accountId: 'acc1', folderId: 'INBOX', query: 'invoice' }
    expect(searchTargets([...columns, saved], 'all')).toEqual([...columns, saved])
    expect(searchTargets([...columns, saved], 'acc1\nINBOX\ninvoice')).toEqual([saved])
    expect(searchTargets([...columns, saved], 'acc1\nINBOX')).toEqual([columns[0]])
  })
})

describe('narrowKanbanQuery', () => {
  it('joins the board search to a saved query with AND', () => {
    expect(narrowKanbanQuery('from:boss', ' budget ')).toBe('from:boss\nAND budget')
    expect(narrowKanbanQuery('from:boss', '  ')).toBe('from:boss')
    expect(narrowKanbanQuery(undefined, ' budget ')).toBe('budget')
  })

  it('leaves the saved query as it is, quotes and groups left open too', () => {
    expect(narrowKanbanQuery('subject:"Q3 AND budget', 'paid')).toBe('subject:"Q3 AND budget\nAND paid')
    expect(narrowKanbanQuery('27" monitor', '24" monitor')).toBe('27" monitor\nAND 24" monitor')
    expect(narrowKanbanQuery('subject:"Q3', '  ')).toBe('subject:"Q3')
  })

  it('drops a leading OR left stray after the AND', () => {
    expect(narrowKanbanQuery('from:a', 'OR from:b')).toBe('from:a\nAND from:b')
    expect(narrowKanbanQuery('from:a', 'OR OR')).toBe('from:a')
    expect(narrowKanbanQuery('from:a', 'ORACLE')).toBe('from:a\nAND ORACLE')
    expect(narrowKanbanQuery(undefined, 'OR x')).toBe('OR x')
  })
})

describe('editKanbanSearchColumn', () => {
  const inbox = { accountId: 'acc1', folderId: 'INBOX' }
  const saved = { ...inbox, query: 'invoice' }
  const sent = { accountId: 'acc1', folderId: 'Sent' }

  beforeEach(() => {
    settings$.kanbanBoards.set([{ id: 'kb-1', name: 'Work', columns: [inbox, saved, sent] }])
    settings$.kanbanMinimizedColumns.set({})
  })

  it('changes the query in place and carries the column state over', () => {
    kanban$.filters['acc1\nINBOX\ninvoice'].set('unread')
    settings$.kanbanMinimizedColumns['kb-1\nacc1\nINBOX\ninvoice'].set(true)
    expect(editKanbanSearchColumn('kb-1', saved, ' receipt ')).toEqual({ ...inbox, query: 'receipt' })
    expect(getKanbanColumns('kb-1')).toEqual([inbox, { ...inbox, query: 'receipt' }, sent])
    expect(kanban$.filters['acc1\nINBOX\nreceipt'].get()).toBe('unread')
    expect(kanban$.filters['acc1\nINBOX\ninvoice'].get()).toBeUndefined()
    expect(settings$.kanbanMinimizedColumns['kb-1\nacc1\nINBOX\nreceipt'].get()).toBe(true)
  })

  it('refuses an empty, unchanged or duplicate query, and a plain folder column', () => {
    settings$.kanbanBoards.set([{ id: 'kb-1', name: 'Work', columns: [inbox, saved, { ...inbox, query: 'receipt' }] }])
    expect(editKanbanSearchColumn('kb-1', saved, '   ')).toBeNull()
    expect(editKanbanSearchColumn('kb-1', saved, 'invoice')).toBeNull()
    expect(editKanbanSearchColumn('kb-1', saved, 'receipt')).toBeNull()
    expect(editKanbanSearchColumn('kb-1', inbox, 'invoice')).toBeNull()
    expect(getKanbanColumns('kb-1')).toEqual([inbox, saved, { ...inbox, query: 'receipt' }])
  })
})

describe('saveKanbanSearchColumn', () => {
  const inbox = { accountId: 'acc1', folderId: 'INBOX' }
  const sent = { accountId: 'acc1', folderId: 'Sent' }

  beforeEach(() => {
    settings$.kanbanBoards.set([{ id: 'kb-1', name: 'Work', columns: [inbox, sent] }])
  })

  it('places the saved search right after the column it came from', () => {
    expect(saveKanbanSearchColumn('kb-1', inbox, '  invoice \n due ')).toEqual({ ...inbox, query: 'invoice due' })
    expect(getKanbanColumns('kb-1')).toEqual([inbox, { ...inbox, query: 'invoice due' }, sent])
  })

  it('refuses an empty query, a duplicate, and saving a saved search again', () => {
    expect(saveKanbanSearchColumn('kb-1', inbox, '   ')).toBeNull()
    const saved = saveKanbanSearchColumn('kb-1', inbox, 'invoice')!
    expect(saveKanbanSearchColumn('kb-1', inbox, 'invoice')).toBeNull()
    expect(saveKanbanSearchColumn('kb-1', saved, 'other')).toBeNull()
    expect(getKanbanColumns('kb-1')).toHaveLength(3)
  })
})

describe('columnEmptyText', () => {
  it('describes empty columns per filter mode', () => {
    expect(columnEmptyText('all', false, false)).toBe('No threads')
    expect(columnEmptyText('unread', false, false)).toBe('No unread threads')
    expect(columnEmptyText('starred', false, false)).toBe('No starred threads')
  })

  it('uses feed wording for RSS columns', () => {
    expect(columnEmptyText('all', false, false, true)).toBe('No feeds')
    expect(columnEmptyText('unread', false, false, true)).toBe('No unread feeds')
    expect(columnEmptyText('starred', false, false, true)).toBe('No starred feeds')
  })

  it('distinguishes no matches from matches hidden by a filter', () => {
    expect(columnEmptyText('all', true, false)).toBe('No matches')
    expect(columnEmptyText('unread', true, false)).toBe('No unread matches')
    expect(columnEmptyText('unread', true, true)).toBe('Matches hidden by Unread filter')
    expect(columnEmptyText('starred', true, true)).toBe('Matches hidden by Starred filter')
  })

  it('adds the attachments toggle to whatever the filter says', () => {
    expect(columnEmptyText('all', false, false, false, true)).toBe('No threads with attachments')
    expect(columnEmptyText('unread', false, false, false, true)).toBe('No unread threads with attachments')
    expect(columnEmptyText('all', true, true, false, true)).toBe('Matches hidden by Attachments filter')
  })
})

describe('columnSearchActive', () => {
  it('requires a non-blank query and a matching scope', () => {
    expect(columnSearchActive('k1', '', 'all')).toBe(false)
    expect(columnSearchActive('k1', '   ', 'all')).toBe(false)
    expect(columnSearchActive('k1', 'q', 'all')).toBe(true)
    expect(columnSearchActive('k1', 'q', 'k1')).toBe(true)
    expect(columnSearchActive('k1', 'q', 'k2')).toBe(false)
  })
})

describe('activeKanbanColumnQuery', () => {
  const column = { accountId: 'acc1', folderId: 'INBOX' }

  beforeEach(() => {
    kanban$.searchQuery.set('')
    kanban$.searchScope.set('all')
  })

  it('returns the trimmed board query when the search covers every column', () => {
    kanban$.searchQuery.set('  invoice ')
    expect(activeKanbanColumnQuery(column)).toBe('invoice')
  })

  it('returns the query only for the column the search is scoped to', () => {
    kanban$.searchQuery.set('invoice')
    kanban$.searchScope.set('acc1\nINBOX')
    expect(activeKanbanColumnQuery(column)).toBe('invoice')
    expect(activeKanbanColumnQuery({ accountId: 'acc1', folderId: 'Sent' })).toBe('')
  })

  it('is empty when there is no search', () => {
    kanban$.searchQuery.set('   ')
    expect(activeKanbanColumnQuery(column)).toBe('')
  })

  it('gives a saved search column only the board search, not its own query', () => {
    const saved = { ...column, query: 'invoice' }
    kanban$.searchQuery.set('')
    expect(activeKanbanColumnQuery(saved)).toBe('')
    kanban$.searchQuery.set('receipt')
    expect(activeKanbanColumnQuery(saved)).toBe('receipt')
  })
})

describe('setGlobalKanbanFilter', () => {
  it('clears per-column overrides so the new global filter applies everywhere', () => {
    const column = { accountId: 'acc1', folderId: 'INBOX' }
    kanban$.filters['acc1\nINBOX'].set('all')
    expect(activeKanbanColumnFilter(column)).toBe('all')

    setGlobalKanbanFilter('unread')

    expect(kanban$.filters.get()).toEqual({})
    expect(activeKanbanColumnFilter(column)).toBe('unread')
  })
})

describe('setGlobalKanbanAttachmentsOnly', () => {
  it('clears per-column overrides so the new global toggle applies everywhere', () => {
    const column = { accountId: 'acc1', folderId: 'INBOX' }
    kanban$.attachmentsOnly['acc1\nINBOX'].set(true)
    expect(activeKanbanColumnAttachmentsOnly(column)).toBe(true)

    setGlobalKanbanAttachmentsOnly(false)

    expect(kanban$.attachmentsOnly.get()).toEqual({})
    expect(activeKanbanColumnAttachmentsOnly(column)).toBe(false)
  })
})

describe('kanban column loading filters', () => {
  it('keeps a manual column sync pending until its completion event', async () => {
    const calls: string[] = []
    const handlers = new Map<string, (detail: unknown) => void>()
    ;(window as any).runtime = {
      EventsOn: (name: string, handler: (detail: unknown) => void) => {
        handlers.set(name, handler)
        return () => handlers.delete(name)
      },
    }
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string) => {
            calls.push(command)
            return command === 'mail.threadList' ? { threads: [], next_cursor: '' } : { online: true, queued: true }
          },
        },
      },
    }

    const sync = syncKanbanColumn({ accountId: 'acc1', folderId: 'INBOX' })
    let finished = false
    void sync.then(() => {
      finished = true
    })
    await Promise.resolve()

    expect(finished).toBe(false)
    expect(calls).toEqual(['mail.sync'])

    handlers.get('mail.synced')?.({ account: 'acc1', folder: 'INBOX' })
    await sync

    expect(calls).toEqual(['mail.sync', 'mail.threadList'])
    expect(finished).toBe(true)
    expect(handlers.size).toBe(0)
  })

  it('holds a background folder sync until that folder has landed', async () => {
    const handlers = new Map<string, (detail: unknown) => void>()
    ;(window as any).runtime = {
      EventsOn: (name: string, handler: (detail: unknown) => void) => {
        handlers.set(name, handler)
        return () => handlers.delete(name)
      },
    }
    ;(window as any).go = { main: { App: { Invoke: async () => ({ online: true, queued: true }) } } }

    let finished = false
    const sync = syncFolderAndWait('acc1', 'Later').then(() => {
      finished = true
    })
    await new Promise((resolve) => setTimeout(resolve))
    expect(finished).toBe(false)

    handlers.get('mail.synced')?.({ account: 'acc1', folder: 'Other' })
    await new Promise((resolve) => setTimeout(resolve))
    expect(finished).toBe(false)

    handlers.get('mail.synced')?.({ account: 'acc1', folder: 'Later' })
    await sync
    expect(handlers.size).toBe(0)
  })

  it('reloads a synced saved search column still narrowed by the board search', async () => {
    const handlers = new Map<string, (detail: unknown) => void>()
    ;(window as any).runtime = {
      EventsOn: (name: string, handler: (detail: unknown) => void) => {
        handlers.set(name, handler)
        return () => handlers.delete(name)
      },
    }
    const queries: string[] = []
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: any) => {
            if (command !== 'mail.threadList') return { online: true, queued: true }
            queries.push(payload.query)
            return { threads: [], next_cursor: '' }
          },
        },
      },
    }
    kanban$.searchQuery.set('receipt')
    kanban$.searchScope.set('all')
    try {
      const sync = syncKanbanColumn({ accountId: 'acc1', folderId: 'INBOX', query: 'invoice' })
      await Promise.resolve()
      handlers.get('mail.synced')?.({ account: 'acc1', folder: 'INBOX' })
      await sync
      expect(queries).toEqual(['invoice\nAND receipt'])
    } finally {
      kanban$.searchQuery.set('')
    }
  })

  it('waits for every account in a unified column before finishing sync', async () => {
    const handlers = new Map<string, (detail: unknown) => void>()
    ;(window as any).runtime = {
      EventsOn: (name: string, handler: (detail: unknown) => void) => {
        handlers.set(name, handler)
        return () => handlers.delete(name)
      },
    }
    accounts$.set([account('acc1'), account('acc2')])
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string) =>
            command === 'mail.threadList'
              ? { threads: [], next_cursor: '', folder_unreads: {} }
              : { online: true, queued: true },
        },
      },
    }

    const sync = syncKanbanColumn({ accountId: 'unified', folderId: 'inbox' })
    let finished = false
    void sync.then(() => {
      finished = true
    })
    await Promise.resolve()

    handlers.get('mail.newMessages')?.({ account: 'acc1', folder: 'inbox' })
    await Promise.resolve()
    expect(finished).toBe(false)

    handlers.get('mail.synced')?.({ account: 'acc2', folder: 'INBOX' })
    await sync

    expect(finished).toBe(true)
    expect(handlers.size).toBe(0)
  })

  it('sends the board attachments toggle alongside the read-state filter', async () => {
    const calls: { command: string; payload: any }[] = []
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: unknown) => {
            calls.push({ command, payload })
            return { threads: [], next_cursor: '', folder_unread: 0 }
          },
        },
      },
    }
    kanban$.globalFilter.set('unread')
    kanban$.globalAttachmentsOnly.set(true)
    try {
      await loadKanbanColumn({ accountId: 'acc1', folderId: 'INBOX' }, true)
      expect(calls.find((call) => call.command === 'mail.threadList')?.payload).toMatchObject({
        filter: 'unread',
        attachments: true,
      })
    } finally {
      kanban$.globalAttachmentsOnly.set(false)
      kanban$.globalFilter.set('all')
    }
  })

  it('reads a saved search column with its own query, narrowed by the board search', async () => {
    const calls: { command: string; payload: any }[] = []
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: unknown) => {
            calls.push({ command, payload })
            return { threads: [], next_cursor: '', folder_unread: 0 }
          },
        },
      },
    }
    await loadKanbanColumn({ accountId: 'acc1', folderId: 'INBOX', query: 'invoice' }, false, 'receipt')
    expect(calls.find((call) => call.command === 'mail.threadList')?.payload).toMatchObject({
      folder_id: 'INBOX',
      query: 'invoice\nAND receipt',
    })
  })

  it('sends the active global filter when loading a single-account column', async () => {
    const calls: { command: string; payload: unknown }[] = []
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: unknown) => {
            calls.push({ command, payload })
            return { threads: [], next_cursor: 'uid:10', folder_unread: 3 }
          },
        },
      },
    }
    kanban$.globalFilter.set('unread')

    await loadKanbanColumn({ accountId: 'acc1', folderId: 'INBOX' }, true)

    const threadListCalls = calls.filter((call) => call.command === 'mail.threadList').map((call) => call.payload)
    expect(threadListCalls).toHaveLength(1)
    expect(threadListCalls[0]).toMatchObject({
      account_id: 'acc1',
      folder_id: 'INBOX',
      filter: 'unread',
      refresh: true,
      before_cursor: undefined,
    })
    expect((threadListCalls[0] as { attachments?: boolean }).attachments).toBe(false)
    expect(activeKanbanColumnFilter({ accountId: 'acc1', folderId: 'INBOX' })).toBe('unread')
    expect(kanban$.unreadCounts['acc1\nINBOX'].get()).toBe(3)
    expect(mail$.foldersByAccount.acc1.get()?.[0]?.unread).toBe(3)
  })

  it('waits for a persisted never-synced folder before treating it as empty', async () => {
    const handlers = new Map<string, (detail: unknown) => void>()
    let reads = 0
    accounts$.set([account('acc1')])
    ;(window as any).runtime = {
      EventsOn: (name: string, handler: (detail: unknown) => void) => {
        handlers.set(name, handler)
        return () => handlers.delete(name)
      },
    }
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async () => {
            reads += 1
            return reads === 1
              ? { threads: [], folder_synced: false }
              : { threads: [message({ thread_id: 'synced' })], folder_synced: true }
          },
        },
      },
    }

    const load = loadKanbanColumn({ accountId: 'acc1', folderId: 'Archive' }, true)
    for (let attempt = 0; attempt < 10 && !handlers.has('mail.synced'); attempt += 1) {
      await Promise.resolve()
    }

    expect(kanban$.loading['acc1\nArchive'].get()).toBe(true)
    expect(reads).toBe(1)
    expect(handlers.has('mail.synced')).toBe(true)

    handlers.get('mail.synced')?.({ account: 'acc1', folder: 'Archive' })
    await load

    expect(reads).toBe(2)
    expect(kanban$.threads['acc1\nArchive'].get()[0]?.thread_id).toBe('synced')
    expect(kanban$.loading['acc1\nArchive'].get()).toBe(false)
  })

  it('reads on after a reload until the oldest card shown is back', async () => {
    // Each request answers one card whatever its limit — as an attachments
    // filter or a long thread can — so the read depth alone falls short.
    const pages: Record<string, { threads: import('../types').Message[]; next_cursor: string }> = {
      '': { threads: [message({ id: 't3', thread_id: 't3', date: 300 })], next_cursor: 'c1' },
      c1: { threads: [message({ id: 't2', thread_id: 't2', date: 200 })], next_cursor: 'c2' },
      c2: { threads: [message({ id: 't1', thread_id: 't1', date: 100 })], next_cursor: '' },
    }
    const calls: { before_cursor?: string; limit?: number }[] = []
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: { before_cursor?: string; limit?: number }) => {
            if (command !== 'mail.threadList') return {}
            calls.push(payload)
            return pages[payload.before_cursor ?? '']
          },
        },
      },
    }
    const column = { accountId: 'deep', folderId: 'INBOX' }
    const key = 'deep\nINBOX'

    await loadKanbanColumn(column)
    await loadMoreKanbanColumn(column)
    expect(kanban$.threads[key].get()?.map((thread) => thread.id)).toEqual(['t3', 't2'])

    calls.length = 0
    await loadKanbanColumn(column)

    expect(calls.map((call) => [call.before_cursor, call.limit])).toEqual([
      [undefined, 100],
      ['c1', 50],
    ])
    expect(kanban$.threads[key].get()?.map((thread) => thread.id)).toEqual(['t3', 't2'])
    expect(kanban$.cursors[key].get()).toBe('c2')
  })

  it('keeps using the active filter when loading more of a column', async () => {
    const calls: { command: string; payload: unknown }[] = []
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: unknown) => {
            calls.push({ command, payload })
            return { threads: [], next_cursor: '', folder_unread: command === 'mail.threadList' ? 2 : 0 }
          },
        },
      },
    }
    kanban$.globalFilter.set('unread')
    kanban$.cursors['acc1\nINBOX'].set('uid:10')
    kanban$.unreadCounts['acc1\nINBOX'].set(5)

    await loadMoreKanbanColumn({ accountId: 'acc1', folderId: 'INBOX' })

    const threadListCalls = calls.filter((call) => call.command === 'mail.threadList').map((call) => call.payload)
    expect(threadListCalls).toHaveLength(1)
    expect(threadListCalls[0]).toMatchObject({
      account_id: 'acc1',
      folder_id: 'INBOX',
      filter: 'unread',
      refresh: false,
      before_cursor: 'uid:10',
    })
    expect(kanban$.unreadCounts['acc1\nINBOX'].get()).toBe(5)
  })

  it('pages with the search and filters the cursor was issued for', async () => {
    const column = { accountId: 'acc1', folderId: 'Projects' }
    const key = 'acc1\nProjects'
    const calls: Record<string, unknown>[] = []
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: Record<string, unknown>) => {
            if (command === 'mail.threadList') calls.push(payload)
            return { threads: [], next_cursor: 'cursor-a' }
          },
        },
      },
    }
    kanban$.searchQuery.set('alpha')
    kanban$.searchScope.set('all')
    kanban$.globalAttachmentsOnly.set(true)
    await loadKanbanColumn(column, true, 'alpha')

    // The board has moved on to another search and filters, but the column
    // still holds search A's cursor until B's first page replaces it.
    kanban$.searchQuery.set('beta')
    kanban$.globalAttachmentsOnly.set(false)
    kanban$.filters[key].set('unread')
    await loadMoreKanbanColumn(column)

    expect(calls[1]).toMatchObject({
      query: 'alpha',
      filter: 'all',
      attachments: true,
      before_cursor: 'cursor-a',
    })
    kanban$.searchQuery.set('')
  })

  it('does not page a column while a reload is replacing it', async () => {
    const calls: string[] = []
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string) => {
            calls.push(command)
            return { threads: [], next_cursor: '' }
          },
        },
      },
    }
    kanban$.cursors['acc1\nINBOX'].set('uid:10')
    kanban$.loading['acc1\nINBOX'].set(true)

    await loadMoreKanbanColumn({ accountId: 'acc1', folderId: 'INBOX' })

    expect(calls).toEqual([])
  })

  it('sends one core-owned request for a unified column', async () => {
    const calls: { command: string; payload: unknown }[] = []
    accounts$.set([account('acc1'), { ...account('acc2'), included_in_unified: false }, account('acc3')])
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: unknown) => {
            calls.push({ command, payload })
            return { threads: [], next_cursor: '', folder_unread: 4, folder_unreads: { acc1: 2, acc3: 2 } }
          },
        },
      },
    }
    kanban$.globalFilter.set('unread')

    await loadKanbanColumn({ accountId: 'unified', folderId: 'inbox' }, true)

    const threadListCalls = calls.filter((call) => call.command === 'mail.threadList').map((call) => call.payload)
    expect(threadListCalls).toHaveLength(1)
    expect(threadListCalls[0]).toMatchObject({ account_id: 'unified', folder_id: 'inbox', filter: 'unread' })
    expect(kanban$.unreadCounts['unified\ninbox'].get()).toBe(4)
    expect(mail$.foldersByAccount.acc1.get()?.[0]?.unread).toBe(2)
    expect(mail$.foldersByAccount.acc3.get()?.[0]?.unread).toBe(2)
  })

  it('asks for a unified column by role and keeps its unreads out of the inbox badge', async () => {
    const calls: { command: string; payload: unknown }[] = []
    accounts$.set([account('acc1')])
    mail$.foldersByAccount.acc1.set([
      { account_id: 'acc1', id: 'INBOX', name: 'Inbox', role: 'inbox', unread: 7, delimiter: '', notify: false },
    ])
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: unknown) => {
            calls.push({ command, payload })
            return { threads: [], next_cursor: '', folder_unreads: { acc1: 1 } }
          },
        },
      },
    }
    kanban$.globalFilter.set('all')

    await loadKanbanColumn({ accountId: 'unified', folderId: 'trash' }, true)

    const threadListCalls = calls.filter((call) => call.command === 'mail.threadList').map((call) => call.payload)
    expect(threadListCalls).toHaveLength(1)
    // Both fields: folder_id keeps the request readable, folder_role is what the
    // core resolves per account.
    expect(threadListCalls[0]).toMatchObject({
      account_id: 'unified',
      folder_id: 'trash',
      folder_role: 'trash',
    })
    // Trash's unread count must not land on the side-nav's inbox badge.
    expect(mail$.foldersByAccount.acc1.get()?.[0]?.unread).toBe(7)
  })

  it('syncs each account own folder behind a unified non-inbox column', async () => {
    const calls: { command: string; payload: any }[] = []
    accounts$.set([account('acc1'), account('acc2')])
    // acc1 has a Sent folder; acc2's server does not, so it sits the sync out.
    mail$.foldersByAccount.acc1.set([
      { account_id: 'acc1', id: 'INBOX', name: 'Inbox', role: 'inbox', unread: 0, delimiter: '', notify: false },
      {
        account_id: 'acc1',
        id: '[Gmail]/Sent Mail',
        name: 'Sent',
        role: 'sent',
        unread: 0,
        delimiter: '',
        notify: false,
      },
    ])
    mail$.foldersByAccount.acc2.set([
      { account_id: 'acc2', id: 'INBOX', name: 'Inbox', role: 'inbox', unread: 0, delimiter: '', notify: false },
    ])
    const handlers = new Map<string, (detail: unknown) => void>()
    ;(window as any).runtime = {
      EventsOn: (name: string, handler: (detail: unknown) => void) => {
        handlers.set(name, handler)
        return () => handlers.delete(name)
      },
    }
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: unknown) => {
            calls.push({ command, payload })
            return command === 'mail.threadList' ? { threads: [], next_cursor: '' } : { online: true, queued: true }
          },
        },
      },
    }

    const sync = syncKanbanColumn({ accountId: 'unified', folderId: 'sent' })
    await Promise.resolve()
    handlers.get('mail.synced')?.({ account: 'acc1', folder: '[Gmail]/Sent Mail' })
    await sync

    const syncCalls = calls.filter((call) => call.command === 'mail.sync').map((call) => call.payload)
    expect(syncCalls).toEqual([{ account_id: 'acc1', folder: '[Gmail]/Sent Mail' }])
  })

  it('keeps a just-read thread in an unread column when the reload drops it', async () => {
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async () => ({ threads: [message({ thread_id: 't2', date: 200, unread: true })], next_cursor: '' }),
        },
      },
    }
    kanban$.globalFilter.set('unread')
    // t1 was showing and is the thread we just read; the unread refetch omits it.
    kanban$.threads['acc1\nINBOX'].set([message({ thread_id: 't1', date: 100, unread: false })])
    mail$.readThreads.set({ t1: true })

    await loadKanbanColumn({ accountId: 'acc1', folderId: 'INBOX' }, false)

    expect(kanban$.threads['acc1\nINBOX'].get().map((thread) => thread.thread_id)).toEqual(['t2', 't1'])
  })

  it('keeps an archived card out of a column reload and follows the open card', async () => {
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async () => ({
            threads: [
              message({ id: 't1', thread_id: 't1', date: 200 }),
              message({ id: 't2', thread_id: 't2', date: 100 }),
            ],
            next_cursor: '',
          }),
        },
      },
    }
    const column = { accountId: 'acc1', folderId: 'INBOX' }
    kanban$.activeBoardId.set('board')
    kanban$.paneColumnKey.set('board\nacc1\nINBOX')
    kanban$.paneThreadId.set('t1')
    ui$.selectedThread.set('t1')
    kanban$.threads['acc1\nINBOX'].set([
      message({ id: 't1', thread_id: 't1', date: 200 }),
      message({ id: 't2', thread_id: 't2', date: 100 }),
    ])
    await loadKanbanColumn(column, false)
    const undo = suppressRemovedThread('t1')
    try {
      await loadKanbanColumn(column, false)
      expect(kanban$.threads['acc1\nINBOX'].get().map((thread) => thread.thread_id)).toEqual(['t2'])
      expect(kanban$.paneThreadId.get()).toBe('t2')
      expect(ui$.selectedThread.get()).toBe('t2')
    } finally {
      undo()
      releaseRemovedThread('t1')
      kanban$.activeBoardId.set('')
      kanban$.paneThreadId.set('')
      kanban$.paneColumnKey.set('')
      ui$.selectedThread.set('')
    }
  })

  it('shows the next card in its own tab when a column reload drops the open card', async () => {
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async () => ({
            threads: [
              message({ id: 't1', thread_id: 't1', date: 200 }),
              message({ id: 't2', thread_id: 't2', date: 100 }),
            ],
            next_cursor: '',
          }),
        },
      },
    }
    const column = { accountId: 'acc1', folderId: 'INBOX' }
    kanban$.activeBoardId.set('board')
    kanban$.paneColumnKey.set('board\nacc1\nINBOX')
    compose$.tabs.set([{ id: 'thread-t2', kind: 'thread', threadId: 't2' } as never])
    compose$.activeTab.set('')
    kanban$.paneThreadId.set('t1')
    ui$.selectedThread.set('t1')
    compose$.conversationThread.set('t1')
    kanban$.threads['acc1\nINBOX'].set([
      message({ id: 't1', thread_id: 't1', date: 200 }),
      message({ id: 't2', thread_id: 't2', date: 100 }),
    ])
    await loadKanbanColumn(column, false)
    const undo = suppressRemovedThread('t1')
    try {
      await loadKanbanColumn(column, false)
      expect(kanban$.paneThreadId.get()).toBe('')
      expect(compose$.activeTab.get()).toBe('thread-t2')
      expect(compose$.conversationThread.get()).toBe('')
    } finally {
      undo()
      releaseRemovedThread('t1')
      kanban$.activeBoardId.set('')
      kanban$.paneThreadId.set('')
      kanban$.paneColumnKey.set('')
      ui$.selectedThread.set('')
      compose$.tabs.set([])
      compose$.activeTab.set('')
      compose$.conversationThread.set('')
    }
  })

  it('does not resurrect read threads when the column filter is All', async () => {
    ;(window as any).go = {
      main: { App: { Invoke: async () => ({ threads: [], next_cursor: '' }) } },
    }
    kanban$.globalFilter.set('all')
    kanban$.threads['acc1\nINBOX'].set([message({ thread_id: 't1', date: 100, unread: false })])
    mail$.readThreads.set({ t1: true })

    await loadKanbanColumn({ accountId: 'acc1', folderId: 'INBOX' }, false)

    expect(kanban$.threads['acc1\nINBOX'].get()).toEqual([])
  })

  it('loads unified starred items through the starred-items bridge', async () => {
    const calls: { command: string; payload: unknown }[] = []
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: unknown) => {
            calls.push({ command, payload })
            return {
              items: [
                {
                  id: 'old',
                  account_id: 'acc1',
                  folder_id: 'inbox',
                  thread_id: 't1',
                  from_name: 'Alice',
                  from_addr: 'a@example.com',
                  to: '',
                  subject: 'Old',
                  preview: 'quarterly report',
                  body: '',
                  date: 1704067200, // 2024-01-01T00:00:00Z
                  unread: false,
                  starred: true,
                  has_attachments: false,
                },
                {
                  id: 'new',
                  account_id: 'acc2',
                  folder_id: 'inbox',
                  thread_id: 't2',
                  from_name: 'Bob',
                  from_addr: 'b@example.com',
                  to: '',
                  subject: 'New quarterly',
                  preview: '',
                  body: '',
                  date: 1704153600, // 2024-01-02T00:00:00Z
                  unread: false,
                  starred: true,
                  has_attachments: false,
                },
              ],
            }
          },
        },
      },
    }

    await loadKanbanColumn({ accountId: 'unified', folderId: 'starred' }, true, 'quarterly')

    expect(calls).toEqual([
      {
        command: 'mail.starredItems',
        payload: { query: 'quarterly', filter: 'all', attachments: false, limit: 50, before_cursor: undefined },
      },
    ])
    expect(kanban$.threads['unified\nstarred'].get().map((item) => item.id)).toEqual(['old', 'new'])
    expect(kanban$.cursors['unified\nstarred'].get()).toBe('')
    expect(kanban$.accountCursors['unified\nstarred'].get()).toEqual({})
  })
})

describe('folderMatches', () => {
  it('matches the inbox role case-insensitively', () => {
    expect(folderMatches('inbox', 'INBOX')).toBe(true)
    expect(folderMatches('INBOX', 'inbox')).toBe(true)
  })

  it('matches other folders exactly', () => {
    expect(folderMatches('Archive', 'Archive')).toBe(true)
    expect(folderMatches('Archive', 'archive')).toBe(false)
  })

  it('is false when nothing synced', () => {
    expect(folderMatches('inbox', undefined)).toBe(false)
  })
})

describe('kanbanColumnUnreadCount', () => {
  it('uses the unread total returned with a mail column page', () => {
    expect(
      kanbanColumnUnreadCount({ accountId: 'acc1', folderId: 'inbox' }, 137, [
        message({ unread: true, unread_count: 1 }),
        message({ id: 'm2', thread_id: 't2', unread: true, unread_count: 1 }),
      ]),
    ).toBe(137)
  })

  it('trusts a zero total returned with the page', () => {
    expect(
      kanbanColumnUnreadCount({ accountId: 'acc1', folderId: 'inbox' }, 0, [
        message({ unread: true, unread_count: 1 }),
      ]),
    ).toBe(0)
  })

  it('falls back to loaded message totals before the first page returns', () => {
    expect(
      kanbanColumnUnreadCount({ accountId: 'acc1', folderId: 'inbox' }, undefined, [
        message({ unread: true, unread_count: 3 }),
      ]),
    ).toBe(3)
  })

  it('counts a saved search from its loaded matches, not the folder total', () => {
    expect(
      kanbanColumnUnreadCount({ accountId: 'acc1', folderId: 'inbox', query: 'invoice' }, 137, [
        message({ unread: true, unread_count: 2 }),
      ]),
    ).toBe(2)
  })

  it('always derives unified starred from its loaded items', () => {
    expect(
      kanbanColumnUnreadCount({ accountId: 'unified', folderId: 'starred' }, 99, [
        message({ unread: true, unread_count: 3 }),
        message({ id: 'm2', thread_id: 't2', unread: false, unread_count: 0 }),
      ]),
    ).toBe(3)
  })
})

describe('isRSSAccount', () => {
  const accounts = [
    { id: 'acc1', provider: 'rss', auth_type: '' },
    { id: 'acc2', provider: 'gmail', auth_type: 'oauth' },
  ]

  it('detects rss provider and rss- prefix', () => {
    expect(isRSSAccount('acc1', accounts)).toBe(true)
    expect(isRSSAccount('rss-anything', [])).toBe(true)
  })

  it('is false for mail accounts', () => {
    expect(isRSSAccount('acc2', accounts)).toBe(false)
  })
})

describe('labels', () => {
  const t = (key: string) =>
    ({
      'kanban.columns.unifiedInbox': 'Unified inbox',
      'kanban.columns.unifiedStarred': 'Unified starred',
      'kanban.columns.unifiedSent': 'Unified sent',
      'kanban.columns.unifiedDrafts': 'Unified drafts',
      'kanban.columns.unifiedArchive': 'Unified archive',
      'kanban.columns.unifiedJunk': 'Unified junk',
      'kanban.columns.unifiedTrash': 'Unified trash',
      'folders.roles.inbox': 'Inbox',
    })[key] ?? key

  const accounts = [
    { id: 'acc1', email: 'a@x.com', display_name: 'Alice' },
    { id: 'acc2', email: 'b@x.com', display_name: '' },
  ]

  it('accountLabel prefers display name, then email, then id', () => {
    expect(accountLabel('unified', accounts)).toBe('Unified')
    expect(accountLabel('acc1', accounts)).toBe('Alice')
    expect(accountLabel('acc2', accounts)).toBe('b@x.com')
    expect(accountLabel('missing', accounts)).toBe('missing')
  })

  it('folderLabel names unified, inbox, and stored folders', () => {
    const folders = [{ account_id: 'acc1', id: 'f1', name: 'Receipts' } as Folder]
    const accs = [account('acc1')]
    expect(folderLabel({ accountId: 'unified', folderId: 'inbox' }, folders, accs, t)).toBe('Unified inbox')
    expect(isUnifiedStarredColumn({ accountId: 'unified', folderId: 'starred' })).toBe(true)
    expect(folderLabel({ accountId: 'unified', folderId: 'starred' }, folders, accs, t)).toBe('Unified starred')
    expect(folderLabel({ accountId: 'acc1', folderId: 'INBOX' }, folders, accs, t)).toBe('Inbox')
    expect(folderLabel({ accountId: 'acc1', folderId: 'f1' }, folders, accs, t)).toBe('Receipts')
    expect(folderLabel({ accountId: 'acc1', folderId: 'f2' }, folders, accs, t)).toBe('f2')
  })

  it('folderLabel names local folders without an inbox after the account', () => {
    const local = { ...account('local'), display_name: 'Local Folders' }
    const folders = [{ account_id: 'local', id: 'INBOX', name: 'INBOX', delimiter: '/' } as Folder]
    expect(folderLabel({ accountId: 'local', folderId: 'inbox' }, [], [local], t)).toBe('Local Folders')
    // A local folder the user named "inbox" is stored as INBOX and is real.
    expect(folderLabel({ accountId: 'local', folderId: 'INBOX' }, folders, [local], t)).toBe('INBOX')
  })

  it('folderLabel names a nested folder by its last path segment', () => {
    const folders = [
      { account_id: 'acc1', id: '[Gmail]/Now', name: '[Gmail]/Now', delimiter: '/' } as Folder,
      { account_id: 'acc1', id: 'INBOX.Later', name: 'INBOX.Later', delimiter: '.' } as Folder,
    ]
    const accs = [account('acc1')]
    expect(folderLabel({ accountId: 'acc1', folderId: '[Gmail]/Now' }, folders, accs, t)).toBe('Now')
    expect(folderLabel({ accountId: 'acc1', folderId: 'INBOX.Later' }, folders, accs, t)).toBe('Later')
    expect(searchColumnLabel({ accountId: 'acc1', folderId: '[Gmail]/Now' }, folders, accs)).toBe('acc1 / Now')
  })

  it('folderLabel keeps an RSS feed title whole', () => {
    // Feed titles are not IMAP paths: a "/" in one is part of the name.
    const folders = [{ account_id: 'rss-1', id: 'feed1', name: 'News / Tech' } as Folder]
    expect(folderLabel({ accountId: 'rss-1', folderId: 'feed1' }, folders, [], t)).toBe('News / Tech')
  })

  it('searchColumnLabel names a unified column by its role', () => {
    const accs = [account('acc1')]
    expect(searchColumnLabel({ accountId: 'unified', folderId: 'sent' }, [], accs, t)).toBe('Unified sent')
    expect(searchColumnLabel({ accountId: 'unified', folderId: 'starred' }, [], accs, t)).toBe('Unified starred')
  })

  it('matches unified columns to each account own folder in sync events', () => {
    const byAccount = {
      acc1: [{ account_id: 'acc1', id: '[Gmail]/Sent Mail', name: 'Sent', role: 'sent' } as Folder],
    }
    expect(
      kanbanColumnMatchesMailEvent({ accountId: 'unified', folderId: 'sent' }, 'acc1', '[Gmail]/Sent Mail', byAccount),
    ).toBe(true)
    expect(kanbanColumnMatchesMailEvent({ accountId: 'unified', folderId: 'sent' }, 'acc1', 'INBOX', byAccount)).toBe(
      false,
    )
    expect(
      kanbanColumnMatchesMailEvent({ accountId: 'unified', folderId: 'inbox' }, 'acc1', undefined, byAccount),
    ).toBe(true)
    expect(
      kanbanColumnMatchesMailEvent({ accountId: 'unified', folderId: 'starred' }, 'acc1', 'INBOX', byAccount),
    ).toBe(true)
  })

  it('mergeLabelFolders flattens per-account folders after the base list', () => {
    const base = [{ account_id: 'acc1', id: 'f1', name: 'A' } as Folder]
    const byAccount = { acc2: [{ account_id: 'acc2', id: 'f2', name: 'B' } as Folder] }
    expect(mergeLabelFolders(base, byAccount).map((f) => f.id)).toEqual(['f1', 'f2'])
  })
})

describe('nextFoldersSnapshot', () => {
  const folder = (id: string): Folder => ({ account_id: 'acc1', id, name: id }) as Folder

  it('keeps the previous object so memoized derivations stay stable', () => {
    const current = { acc1: [folder('f1')] }
    const first = nextFoldersSnapshot({}, current)
    expect(nextFoldersSnapshot(first, current)).toBe(first)
  })

  // The bug this exists for: Legend-State replaces one account's array in place on
  // the *same* record object, so a picker memoized on that object never saw a
  // folder created in the app until the next restart.
  it('mints a new object when an account list is replaced in place', () => {
    const live: Record<string, Folder[]> = { acc1: [folder('f1')] }
    const first = nextFoldersSnapshot({}, live)
    live.acc1 = [folder('f1'), folder('created')]
    const second = nextFoldersSnapshot(first, live)
    expect(second).not.toBe(first)
    expect(second.acc1.map((item) => item.id)).toEqual(['f1', 'created'])
    expect(first.acc1.map((item) => item.id)).toEqual(['f1'])
  })

  it('mints a new object when an account appears or disappears', () => {
    const live: Record<string, Folder[]> = { acc1: [folder('f1')] }
    const first = nextFoldersSnapshot({}, live)
    live.acc2 = [folder('f2')]
    const second = nextFoldersSnapshot(first, live)
    expect(second).not.toBe(first)
    delete live.acc1
    expect(nextFoldersSnapshot(second, live)).not.toBe(second)
  })
})

describe('subscribeKanbanMailReloads', () => {
  const setup = () => {
    const handlers = new Map<string, (detail: { account?: string; folder?: string }) => void>()
    const calls: { command: string; payload: any }[] = []
    settings$.kanbanBoards.set([
      { id: 'board-a', name: 'A', columns: [{ accountId: 'acc1', folderId: 'INBOX' }] },
      { id: 'board-b', name: 'B', columns: [{ accountId: 'acc2', folderId: 'Archive' }] },
    ])
    kanban$.activeBoardId.set('board-a')
    kanban$.searchQuery.set('')
    kanban$.searchScope.set('all')
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: any) => {
            calls.push({ command, payload })
            return { threads: [], next_cursor: '', folder_unread: 0 }
          },
        },
      },
    }
    const unsubscribe = subscribeKanbanMailReloads((name, callback) => {
      handlers.set(name, callback)
      return () => handlers.delete(name)
    })
    const cleanup = () => {
      unsubscribe()
      kanban$.activeBoardId.set('')
    }
    return { calls, cleanup, handlers }
  }

  it('keeps a queued new-mail reload alive when the folder cache changes', async () => {
    const { calls, cleanup, handlers } = setup()
    try {
      handlers.get('mail.newMessages')?.({ account: 'acc1', folder: 'inbox' })
      mail$.foldersByAccount.acc1.set([
        { account_id: 'acc1', id: 'INBOX', name: 'Inbox', role: 'inbox', unread: 1, delimiter: '', notify: false },
      ])
      await Bun.sleep(275)

      expect(calls.filter((call) => call.command === 'mail.threadList').map((call) => call.payload)).toEqual([
        {
          account_id: 'acc1',
          folder_id: 'INBOX',
          query: '',
          scope: 'folder',
          filter: 'all',
          attachments: false,
          refresh: false,
          limit: 50,
        },
      ])
    } finally {
      cleanup()
    }
  })

  it("reloads a feed account's folder columns for its sync, which names its inbox", async () => {
    const { calls, cleanup, handlers } = setup()
    try {
      settings$.kanbanBoards.set([{ id: 'board-a', name: 'A', columns: [{ accountId: 'rss-a', folderId: 'News' }] }])
      handlers.get('mail.newMessages')?.({ account: 'rss-a', folder: 'inbox' })
      await Bun.sleep(275)

      expect(calls.filter((call) => call.command === 'mail.threadList').map((call) => call.payload.folder_id)).toEqual([
        'News',
      ])
    } finally {
      cleanup()
    }
  })

  it("reloads the account's columns for a sent copy, which names no folder", async () => {
    const { calls, cleanup, handlers } = setup()
    try {
      handlers.get('mail.sentCopyCached')?.({ account: 'acc1' })
      await Bun.sleep(275)

      expect(calls.filter((call) => call.command === 'mail.threadList').map((call) => call.payload)).toEqual([
        {
          account_id: 'acc1',
          folder_id: 'INBOX',
          query: '',
          scope: 'folder',
          filter: 'all',
          attachments: false,
          refresh: false,
          limit: 50,
        },
      ])
    } finally {
      cleanup()
    }
  })

  it('leaves other accounts alone when a sent copy is cached', async () => {
    const { calls, cleanup, handlers } = setup()
    try {
      handlers.get('mail.sentCopyCached')?.({ account: 'acc2' })
      await Bun.sleep(275)

      expect(calls.filter((call) => call.command === 'mail.threadList')).toEqual([])
    } finally {
      cleanup()
    }
  })

  it('resolves the active board and folder roles when each event arrives', async () => {
    const { calls, cleanup, handlers } = setup()
    try {
      kanban$.activeBoardId.set('board-b')
      settings$.kanbanBoards.set([
        { id: 'board-a', name: 'A', columns: [{ accountId: 'acc1', folderId: 'INBOX' }] },
        { id: 'board-b', name: 'B', columns: [{ accountId: 'unified', folderId: 'archive' }] },
      ])
      mail$.foldersByAccount.acc2.set([
        {
          account_id: 'acc2',
          id: 'All Mail',
          name: 'Archive',
          role: 'archive',
          unread: 0,
          delimiter: '',
          notify: false,
        },
      ])

      handlers.get('mail.synced')?.({ account: 'acc2', folder: 'All Mail' })
      await Bun.sleep(275)

      expect(calls.filter((call) => call.command === 'mail.threadList').map((call) => call.payload)).toEqual([
        {
          account_id: 'unified',
          folder_id: 'archive',
          folder_role: 'archive',
          query: '',
          scope: 'folder',
          filter: 'all',
          attachments: false,
          refresh: false,
          limit: 50,
        },
      ])
    } finally {
      cleanup()
    }
  })
})

describe('resolveKanbanMove with tag columns', () => {
  const mailAccounts = [
    { id: 'acc1', provider: 'imap', auth_type: 'password' },
    { id: 'acc2', provider: 'imap', auth_type: 'password' },
    { id: 'feed1', provider: 'rss', auth_type: 'rss' },
    { id: 'feed2', provider: 'rss', auth_type: 'rss' },
  ]
  const todo = { accountId: 'unified', folderId: 'inbox', query: 'tag:todo' }
  const doing = { accountId: 'unified', folderId: 'inbox', query: 'tag:doing' }
  const inbox = { accountId: 'acc1', folderId: 'INBOX' }
  const archive = { accountId: 'acc1', folderId: 'Archive' }
  const thread = message({ account_id: 'acc1', folder_id: 'INBOX' })

  it('only a lone tag term makes a tag column', () => {
    expect(columnTag(todo)).toBe('todo')
    expect(columnTag({ ...todo, query: 'tag:Todo' })).toBe('todo')
    expect(columnTag({ ...inbox, query: 'tag:todo is:unread' })).toBeUndefined()
    expect(columnTag(inbox)).toBeUndefined()
    expect(columnTag({ accountId: 'unified', folderId: 'starred', query: 'tag:todo' })).toBeUndefined()
    expect(columnReadsTags({ ...inbox, query: 'tag:todo is:unread' })).toBe(true)
    expect(columnReadsTags({ ...inbox, query: 'stag:x' })).toBe(false)
  })

  it('dropping on a tag column tags and leaves the mail in place', () => {
    expect(resolveKanbanMove(inbox, todo, thread, mailAccounts)).toEqual({ kind: 'tag', add: 'todo' })
  })

  it('dropping between tag columns swaps the tag', () => {
    expect(resolveKanbanMove(todo, doing, thread, mailAccounts)).toEqual({
      kind: 'tag',
      add: 'doing',
      remove: 'todo',
    })
    expect(resolveKanbanMove(todo, todo, thread, mailAccounts)).toEqual({ kind: 'noop' })
  })

  it('dropping out of a tag column removes the tag, moving only if the folder differs', () => {
    expect(resolveKanbanMove(todo, inbox, thread, mailAccounts)).toEqual({ kind: 'tag', remove: 'todo' })
    expect(resolveKanbanMove(todo, archive, thread, mailAccounts)).toEqual({
      kind: 'move',
      origin: inbox,
      removeTag: 'todo',
    })
  })

  it('a copy drag keeps the source column and its tag', () => {
    expect(resolveKanbanMove(todo, doing, thread, mailAccounts, true)).toEqual({ kind: 'tag', add: 'doing' })
    expect(resolveKanbanMove(todo, inbox, thread, mailAccounts, true)).toEqual({ kind: 'noop' })
    expect(resolveKanbanMove(todo, archive, thread, mailAccounts, true)).toEqual({ kind: 'copy', origin: inbox })
    expect(resolveKanbanMove(inbox, archive, thread, mailAccounts, true)).toEqual({ kind: 'copy', origin: inbox })
    expect(resolveKanbanMove(inbox, inbox, thread, mailAccounts, true)).toEqual({ kind: 'noop' })
  })

  it('a copy drag of a feed still moves it, and mail still cannot enter a feed', () => {
    const feed = { accountId: 'feed1', folderId: 'INBOX' }
    const otherFeed = { accountId: 'feed2', folderId: 'INBOX' }
    const item = message({ account_id: 'feed1', folder_id: 'INBOX' })
    expect(resolveKanbanMove(feed, otherFeed, item, mailAccounts, true)).toEqual({ kind: 'move', origin: feed })
    expect(resolveKanbanMove(inbox, feed, thread, mailAccounts, true)).toEqual({
      kind: 'blocked',
      reasonKey: KANBAN_DROP_REASONS.mailToFeed,
    })
  })

  it('a unified tag column refuses an account it leaves out', () => {
    const excluded = [{ id: 'acc1', provider: 'imap', auth_type: 'password', included_in_unified: false }]
    expect(resolveKanbanMove(inbox, todo, thread, excluded)).toEqual({
      kind: 'blocked',
      reasonKey: KANBAN_DROP_REASONS.savedSearchTarget,
    })
  })

  it('mail in the trash cannot join a tag column, which would not list it', () => {
    expect(resolveKanbanMove(inbox, todo, { ...thread, folder_role: 'trash' }, mailAccounts)).toEqual({
      kind: 'blocked',
      reasonKey: KANBAN_DROP_REASONS.savedSearchTarget,
    })
  })

  it("another account's tag column is refused", () => {
    const other = { accountId: 'acc2', folderId: 'INBOX', query: 'tag:todo' }
    expect(resolveKanbanMove(inbox, other, thread, mailAccounts)).toEqual({
      kind: 'blocked',
      reasonKey: KANBAN_DROP_REASONS.savedSearchTarget,
    })
  })
})

describe('resolveKanbanMove', () => {
  const mailAccounts = [
    { id: 'acc1', provider: 'imap', auth_type: 'password' },
    { id: 'acc2', provider: 'imap', auth_type: 'password' },
    { id: 'feed1', provider: 'rss', auth_type: 'rss' },
    { id: 'feed2', provider: 'rss', auth_type: 'rss' },
  ]
  const unified = { accountId: 'unified', folderId: 'inbox' }

  it('takes the origin from the card when dragging out of a unified column', () => {
    const thread = message({ account_id: 'acc2', folder_id: 'INBOX' })
    expect(resolveKanbanMove(unified, { accountId: 'acc1', folderId: 'Archive' }, thread, mailAccounts)).toEqual({
      kind: 'move',
      origin: { accountId: 'acc2', folderId: 'INBOX' },
    })
  })

  it('refuses a drop onto a saved search column', () => {
    const source = { accountId: 'acc1', folderId: 'Archive' }
    const target = { accountId: 'acc1', folderId: 'INBOX', query: 'invoice' }
    expect(resolveKanbanMove(source, target, message({}), mailAccounts)).toEqual({
      kind: 'blocked',
      reasonKey: KANBAN_DROP_REASONS.savedSearchTarget,
    })
  })

  it('uses the column itself as the origin for a single-account column', () => {
    const source = { accountId: 'acc1', folderId: 'INBOX' }
    expect(resolveKanbanMove(source, { accountId: 'acc1', folderId: 'Archive' }, message({}), mailAccounts)).toEqual({
      kind: 'move',
      origin: source,
    })
  })

  it('resolves the origin even when the card is missing from a single-account column', () => {
    const source = { accountId: 'acc1', folderId: 'INBOX' }
    expect(resolveKanbanMove(source, { accountId: 'acc2', folderId: 'INBOX' }, undefined, mailAccounts)).toEqual({
      kind: 'move',
      origin: source,
    })
  })

  it('does nothing when the card lands back on its own mailbox', () => {
    const thread = message({ account_id: 'acc1', folder_id: 'INBOX' })
    // Case-insensitively: a unified card reports "INBOX", the column stores "inbox".
    expect(resolveKanbanMove(unified, { accountId: 'acc1', folderId: 'inbox' }, thread, mailAccounts).kind).toBe('noop')
    const source = { accountId: 'acc1', folderId: 'INBOX' }
    expect(resolveKanbanMove(source, { accountId: 'acc1', folderId: 'INBOX' }, thread, mailAccounts).kind).toBe('noop')
  })

  it('does nothing when a card is dropped back on the unified or saved search column it came from', () => {
    const search = { accountId: 'acc1', folderId: 'INBOX', query: 'invoice' }
    for (const column of [unified, search]) {
      expect(resolveKanbanMove(column, { ...column }, message({}), mailAccounts)).toEqual({ kind: 'noop' })
      expect(resolveKanbanMove(column, { ...column }, message({}), mailAccounts, true)).toEqual({ kind: 'noop' })
    }
  })

  it('refuses a unified column as the drop target', () => {
    expect(resolveKanbanMove({ accountId: 'acc1', folderId: 'INBOX' }, unified, message({}), mailAccounts)).toEqual({
      kind: 'blocked',
      reasonKey: KANBAN_DROP_REASONS.unifiedTarget,
    })
  })

  it('refuses a unified drag whose card it cannot find', () => {
    expect(resolveKanbanMove(unified, { accountId: 'acc1', folderId: 'Archive' }, undefined, mailAccounts)).toEqual({
      kind: 'blocked',
      reasonKey: KANBAN_DROP_REASONS.unknownOrigin,
    })
  })

  it('refuses feed/mail mixes in either direction, resolving the feed through a unified column', () => {
    const feedItem = message({ account_id: 'feed1', folder_id: 'inbox' })
    expect(resolveKanbanMove(unified, { accountId: 'acc1', folderId: 'Archive' }, feedItem, mailAccounts)).toEqual({
      kind: 'blocked',
      reasonKey: KANBAN_DROP_REASONS.feedToMail,
    })
    expect(
      resolveKanbanMove(
        { accountId: 'acc1', folderId: 'INBOX' },
        { accountId: 'feed1', folderId: 'inbox' },
        message({}),
        mailAccounts,
      ),
    ).toEqual({ kind: 'blocked', reasonKey: KANBAN_DROP_REASONS.mailToFeed })
  })

  it('allows a feed to move between RSS accounts', () => {
    const feedItem = message({ account_id: 'feed1', folder_id: 'inbox' })
    expect(resolveKanbanMove(unified, { accountId: 'feed2', folderId: 'inbox' }, feedItem, mailAccounts)).toEqual({
      kind: 'move',
      origin: { accountId: 'feed1', folderId: 'inbox' },
    })
  })
})

describe('restrictColumnDragToHorizontal', () => {
  const transform = { x: 40, y: 25, scaleX: 1, scaleY: 1 }
  const dragging = (type: string) => ({ data: { current: { type } } })

  it('pins a column to its row and leaves a card free', () => {
    expect(restrictColumnDragToHorizontal({ transform, active: dragging('column') })).toEqual({ ...transform, y: 0 })
    expect(restrictColumnDragToHorizontal({ transform, active: dragging('thread') })).toEqual(transform)
  })
})

describe('columnDropTargetClass', () => {
  it('marks a refused column, hovered or not', () => {
    expect(columnDropTargetClass(true, true)).toContain('red')
    expect(columnDropTargetClass(false, true)).toContain('opacity-60')
    expect(columnDropTargetClass(true)).toContain('accent')
    expect(columnDropTargetClass(false)).toBe('')
  })
})

describe('kanban move strings', () => {
  it('name locale keys that every catalog carries', () => {
    const keys = [...Object.values(KANBAN_DROP_REASONS), ...Object.values(KANBAN_MOVE_MESSAGES)]
    for (const key of keys) {
      expect(key.startsWith('kanban.')).toBe(true)
      // t() falls back to the key itself when nothing is catalogued. The value
      // covers the one message that interpolates an error.
      expect(t(key, { error: 'x' })).not.toBe(key)
    }
  })
})

describe('foreignFolderLabel', () => {
  const accs = [account('a1'), account('a2')]
  const foldersByAccount: Record<string, Folder[]> = {
    a1: [
      { id: 'INBOX', account_id: 'a1', name: 'INBOX', role: 'inbox', unread: 0, delimiter: '', notify: false },
      { id: 'Archive', account_id: 'a1', name: 'Archive', role: 'archive', unread: 0, delimiter: '', notify: false },
      {
        id: '[Gmail]/Sent Mail',
        account_id: 'a1',
        name: '[Gmail]/Sent Mail',
        delimiter: '/',
        role: 'sent',
        unread: 0,
        notify: false,
      },
    ],
    a2: [
      { id: 'INBOX', account_id: 'a2', name: 'INBOX', role: 'inbox', unread: 0, delimiter: '', notify: false },
      { id: 'Sent', account_id: 'a2', name: 'Sent', role: 'sent', unread: 0, delimiter: '', notify: false },
    ],
  }

  it('returns undefined when the thread is in the viewed folder', () => {
    const msg = message({ account_id: 'a1', folder_id: 'INBOX' })
    expect(foreignFolderLabel(msg, 'a1', 'inbox', [], foldersByAccount, accs, t)).toBeUndefined()
  })

  it('returns the display name when the thread is in a different folder', () => {
    const archived = message({ account_id: 'a1', folder_id: 'Archive' })
    expect(foreignFolderLabel(archived, 'a1', 'INBOX', [], foldersByAccount, accs, t)).toBe('Archive')

    const sent = message({ account_id: 'a1', folder_id: '[Gmail]/Sent Mail' })
    expect(foreignFolderLabel(sent, 'a1', 'INBOX', [], foldersByAccount, accs, t)).toBe('Sent Mail')
  })

  it('compares against each account role folder in unified views', () => {
    const sentA1 = message({ account_id: 'a1', folder_id: '[Gmail]/Sent Mail' })
    const sentA2 = message({ account_id: 'a2', folder_id: 'Sent' })
    const archivedA1 = message({ account_id: 'a1', folder_id: 'Archive' })

    expect(foreignFolderLabel(sentA1, 'unified', 'sent', [], foldersByAccount, accs, t)).toBeUndefined()
    expect(foreignFolderLabel(sentA2, 'unified', 'sent', [], foldersByAccount, accs, t)).toBeUndefined()
    expect(foreignFolderLabel(archivedA1, 'unified', 'sent', [], foldersByAccount, accs, t)).toBe('Archive')
    expect(foreignFolderLabel(sentA1, 'unified', 'inbox', [], foldersByAccount, accs, t)).toBe('Sent Mail')
  })

  it('omits the chip for unified starred views', () => {
    const archived = message({ account_id: 'a1', folder_id: 'Archive' })
    expect(foreignFolderLabel(archived, 'unified', 'starred', [], foldersByAccount, accs, t)).toBeUndefined()
  })
})

describe('resolveKanbanMove with foreign-folder search results', () => {
  const mailAccounts = [account('a1')]

  it('uses the card real folder as origin instead of the column folder', () => {
    const inboxCol = { accountId: 'a1', folderId: 'INBOX' }
    const archiveCol = { accountId: 'a1', folderId: 'Archive' }
    const workCol = { accountId: 'a1', folderId: 'Work' }
    const archivedHit = message({ account_id: 'a1', folder_id: 'Archive' })

    // Dropping a search hit from Archive onto the Archive column is a no-op.
    expect(resolveKanbanMove(inboxCol, archiveCol, archivedHit, mailAccounts)).toEqual({ kind: 'noop' })
    // Dropping it onto Work moves it from Archive, not INBOX.
    expect(resolveKanbanMove(inboxCol, workCol, archivedHit, mailAccounts)).toEqual({
      kind: 'move',
      origin: { accountId: 'a1', folderId: 'Archive' },
    })
  })
})

describe('kanban searchFolderScope default and threadList param', () => {
  it('defaults to folder scope and forwards scope to mail.threadList', async () => {
    const calls: Array<{ command: string; payload: Record<string, unknown> }> = []
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: Record<string, unknown>) => {
            calls.push({ command, payload })
            return { threads: [] }
          },
        },
      },
    }
    const col = { accountId: 'a1', folderId: 'INBOX' }
    expect(kanban$.searchFolderScope.get()).toBe('folder')
    await loadKanbanColumn(col, false, 'budget')
    expect(calls.find((c) => c.command === 'mail.threadList')?.payload).toMatchObject({
      account_id: 'a1',
      folder_id: 'INBOX',
      query: 'budget',
      scope: 'folder',
    })

    calls.length = 0
    kanban$.searchFolderScope.set('all')
    await loadKanbanColumn(col, false, 'budget')
    expect(calls.find((c) => c.command === 'mail.threadList')?.payload).toMatchObject({
      account_id: 'a1',
      folder_id: 'INBOX',
      query: 'budget',
      scope: 'all',
    })
  })
})
