import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { closeConversationToCard } from '../components/kanban/closeConversationToCard'
import type { Message } from '../types'
import { closeMessageTab, keepCurrentTab, openThreadTab, showPickedThread } from './compose'
import { compose$ } from './composeState'
import { kanban$, kanbanColumnOnScreen, setKanbanPaneCard } from './kanban'
import { mail$ } from './mailState'
import { restoreThreadView, snapshotThreadView } from './threadView'
import { ui$ } from './ui'

// Keeping the conversation the preview tab shows, beyond what spec/tabs.json
// says about the strip: what goes along with it, and what it leaves behind.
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

const settle = () => new Promise((resolve) => setTimeout(resolve, 0))
let previousGo: unknown

describe('keeping the preview tab', () => {
  beforeEach(() => {
    previousGo = (window as any).go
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
    kanban$.activeBoardId.set('')
  })

  it('moves the conversation in Current to the tab opened for it, never twice', () => {
    showPickedThread('a')
    openThreadTab(thread('a'))
    expect(compose$.tabs.get().map((tab) => tab.id)).toEqual(['thread-a'])
    expect(compose$.activeTab.get()).toBe('thread-a')
    expect(compose$.conversationThread.get()).toBe('')
  })

  it('takes the reading position along', async () => {
    showPickedThread('a')
    const view = { ...snapshotThreadView('a', []), scroll: { messageId: 'm-a', offset: 120, atBottom: false } }
    restoreThreadView('a', view)
    await keepCurrentTab()
    expect(snapshotThreadView('thread-a:a', []).scroll).toEqual(view.scroll)
  })

  it('keeps the board column a card was opened from', async () => {
    kanban$.activeBoardId.set('board')
    kanban$.paneThreadId.set('a')
    kanban$.paneColumnKey.set('board:inbox')
    await keepCurrentTab()
    expect(compose$.activeTab.get()).toBe('thread-a')
    expect(kanban$.paneThreadId.get()).toBe('')
    expect(compose$.tabs.get()[0].columnKey).toBe('board:inbox')
    expect(kanbanColumnOnScreen()).toBe('board:inbox')
  })

  it('reads a conversation it has not loaded before keeping it', async () => {
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string) => (command === 'mail.threadRead' ? { messages: [thread('far')] } : {}),
        },
      },
    }
    compose$.conversationThread.set('far')
    await keepCurrentTab()
    expect(compose$.tabs.get().map((tab) => tab.threadId)).toEqual(['far'])
    expect(compose$.conversationThread.get()).toBe('')
  })

  it('goes back to the list in a narrow window when the last kept tab closes', async () => {
    showPickedThread('a')
    await keepCurrentTab()
    expect(ui$.mobilePane.get()).toBe('conversation')
    await closeMessageTab('thread-a')
    expect(ui$.mobilePane.get()).toBe('threads')
  })

  it('closes a card kept in its own tab on Esc', async () => {
    kanban$.activeBoardId.set('board')
    kanban$.paneThreadId.set('a')
    await keepCurrentTab()
    closeConversationToCard()
    await settle()
    expect(compose$.tabs.get()).toEqual([])
    expect(compose$.activeTab.get()).toBe('')
  })

  it('closes the kept card on screen on Esc, not the card in Current behind it', async () => {
    kanban$.activeBoardId.set('board')
    kanban$.paneThreadId.set('a')
    await keepCurrentTab()
    kanban$.paneThreadId.set('b')
    compose$.activeTab.set('thread-a')
    closeConversationToCard()
    await settle()
    expect(compose$.tabs.get()).toEqual([])
    expect(kanban$.paneThreadId.get()).toBe('b')
  })

  it('leaves a conversation picked while the kept one was read', async () => {
    let finish: (value: unknown) => void = () => {}
    ;(window as any).go = {
      main: {
        App: {
          Invoke: (command: string) =>
            command === 'mail.threadRead' ? new Promise((resolve) => (finish = resolve)) : Promise.resolve({}),
        },
      },
    }
    compose$.conversationThread.set('remote')
    const keeping = keepCurrentTab()
    showPickedThread('b')
    finish({ messages: [thread('remote')] })
    await keeping
    expect(compose$.tabs.get()).toEqual([])
    expect(compose$.activeTab.get()).toBe('')
    expect(compose$.conversationThread.get()).toBe('b')
  })

  it('keeps each card column on its own tab, apart from the one in Current', () => {
    kanban$.activeBoardId.set('board')
    showPickedThread('a')
    setKanbanPaneCard(true, 'a', 'board:a')
    void keepCurrentTab()
    showPickedThread('b')
    setKanbanPaneCard(true, 'b', 'board:b')
    expect(showPickedThread('a')).toBe(false)
    setKanbanPaneCard(false, 'a', 'board:a2')
    expect(kanban$.paneThreadId.get()).toBe('b')
    expect(kanban$.paneColumnKey.get()).toBe('board:b')
    expect(kanbanColumnOnScreen()).toBe('board:a2')
    compose$.activeTab.set('')
    expect(kanbanColumnOnScreen()).toBe('board:b')
  })
})
