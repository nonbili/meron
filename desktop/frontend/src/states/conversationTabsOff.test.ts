import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import type { Message } from '../types'
import { keepCurrentTab, keepThread, openThreadTab, openThreadTabById, showPickedThread } from './compose'
import { compose$ } from './composeState'
import { kanban$, setKanbanPaneCard } from './kanban'
import { getActiveThread } from './mail'
import { mail$ } from './mailState'
import { settings$ } from './settings'
import { ui$ } from './ui'

// With conversation tabs off in Settings (issue #333), whatever would open a
// conversation in a tab of its own shows it in Current: one at a time.
const thread = (id: string) =>
  ({
    id: `m-${id}`,
    account_id: 'acct',
    folder_id: 'INBOX',
    thread_id: id,
    from_name: 'A',
    from_addr: 'a@example.com',
    to: '',
    subject: `Subject ${id}`,
    preview: '',
    body: '',
    date: 1,
    unread: false,
    starred: false,
    has_attachments: false,
  }) as Message

let previousGo: unknown

describe('with conversation tabs off', () => {
  beforeEach(() => {
    previousGo = (window as any).go
    settings$.conversationTabs.set(false)
    compose$.tabs.set([])
    compose$.activeTab.set('')
    compose$.conversationThread.set('')
    ui$.selectedThread.set('')
    ui$.mobilePane.set('threads')
    kanban$.activeBoardId.set('')
    kanban$.paneThreadId.set('')
    kanban$.paneColumnKey.set('')
    mail$.threads.set(['a', 'b'].map(thread))
  })
  afterEach(() => {
    ;(window as any).go = previousGo
    settings$.conversationTabs.set(true)
    kanban$.activeBoardId.set('')
  })

  it('shows a conversation opened in a new tab in Current instead', () => {
    showPickedThread('a')
    expect(openThreadTab(thread('b'))).toBe(true)
    expect(compose$.tabs.get()).toEqual([])
    expect(compose$.activeTab.get()).toBe('')
    expect(compose$.conversationThread.get()).toBe('b')
    expect(ui$.selectedThread.get()).toBe('b')
  })

  it('shows a notification in Current', async () => {
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string) => (command === 'mail.threadRead' ? { messages: [thread('far')] } : {}),
        },
      },
    }
    showPickedThread('a')
    await openThreadTabById('far')
    expect(compose$.tabs.get()).toEqual([])
    expect(compose$.conversationThread.get()).toBe('far')
    expect(ui$.selectedThread.get()).toBe('far')
    // Off the list, it is still the thread a reply goes to.
    expect(getActiveThread()?.thread_id).toBe('far')
  })

  it('keeps nothing', async () => {
    showPickedThread('a')
    keepThread(thread('a'))
    await keepCurrentTab()
    expect(compose$.tabs.get()).toEqual([])
    expect(compose$.conversationThread.get()).toBe('a')
  })

  it('still shows a conversation kept before in its own tab, never twice', () => {
    settings$.conversationTabs.set(true)
    openThreadTab(thread('a'))
    settings$.conversationTabs.set(false)
    showPickedThread('b')
    openThreadTab(thread('a'))
    expect(compose$.tabs.get().map((tab) => tab.id)).toEqual(['thread-a'])
    expect(compose$.activeTab.get()).toBe('thread-a')
  })

  it('makes a card opened in a new tab the board pane card, with its column', () => {
    kanban$.activeBoardId.set('board')
    kanban$.paneThreadId.set('a')
    kanban$.paneColumnKey.set('board:inbox')
    setKanbanPaneCard(openThreadTab(thread('b')), 'b', 'board:later')
    expect(compose$.tabs.get()).toEqual([])
    expect(kanban$.paneThreadId.get()).toBe('b')
    expect(kanban$.paneColumnKey.get()).toBe('board:later')
  })

  it('shows a notification on a board as the pane card', () => {
    kanban$.activeBoardId.set('board')
    kanban$.paneThreadId.set('a')
    kanban$.paneColumnKey.set('board:inbox')
    openThreadTab(thread('b'))
    expect(kanban$.paneThreadId.get()).toBe('b')
    expect(kanban$.paneColumnKey.get()).toBe('')
  })

  it('remembers a board card shown again while another tab is on screen', () => {
    kanban$.activeBoardId.set('board')
    kanban$.paneThreadId.set('a')
    ui$.selectedThread.set('a')
    compose$.tabs.set([
      { id: 'c1', kind: 'compose', messageId: '', threadId: '', subject: '', from: '', body: '', viewMode: 'plain' },
    ])
    compose$.activeTab.set('c1')
    compose$.conversationThread.set('')
    kanban$.paneThreadId.set('')
    openThreadTab(thread('a'))
    expect(kanban$.paneThreadId.get()).toBe('a')
    expect(compose$.conversationThread.get()).toBe('a')
  })
})
