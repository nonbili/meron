import { afterEach, beforeEach, describe, expect, it, spyOn } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { ConversationTabs } from './ConversationTabs'
import { openThreadTab, openComposeTab } from '../../states/compose'
import { accounts$ } from '../../states/accounts'
import { compose$ } from '../../states/composeState'
import { kanban$ } from '../../states/kanban'
import { mail$ } from '../../states/mailState'
import { settings$ } from '../../states/settings'
import { ui$ } from '../../states/ui'
import type { Account, Message } from '../../types'

const message = (over: Partial<Message> = {}): Message =>
  ({
    id: 'm1',
    account_id: 'acct',
    folder_id: 'INBOX',
    thread_id: 't-tab',
    from_name: 'A',
    from_addr: 'a@example.com',
    to: '',
    subject: 'Task mail',
    preview: '',
    body: '',
    date: 1,
    unread: false,
    starred: false,
    has_attachments: false,
    ...over,
  }) as Message

// Current carries its conversation's subject, so it is found by its place.
const currentTab = (view: { container: HTMLElement }) => view.container.querySelector<HTMLElement>('[data-tab-id=""]')

describe('ConversationTabs', () => {
  beforeEach(() => {
    compose$.tabs.set([])
    compose$.activeTab.set('')
    compose$.conversationThread.set('')
    ui$.selectedThread.set('')
    ui$.toast.set('')
    kanban$.activeBoardId.set('')
    kanban$.paneThreadId.set('')
    mail$.threads.set([])
  })
  afterEach(cleanup)

  it('offers the Current tab while a conversation sits behind the tabs', () => {
    ui$.selectedThread.set('t-current')
    openThreadTab(message())
    const view = render(<ConversationTabs />)
    expect(currentTab(view)).not.toBeNull()
  })

  it('activates Current when its padding is clicked', () => {
    ui$.selectedThread.set('t-current')
    openThreadTab(message())
    const view = render(<ConversationTabs />)

    fireEvent.click(currentTab(view)!)

    expect(compose$.activeTab.get()).toBe('')
    expect(ui$.selectedThread.get()).toBe('t-current')
  })

  it('closes Current without activating it when its close button is clicked', () => {
    ui$.selectedThread.set('t-current')
    openThreadTab(message())
    const tabId = compose$.activeTab.get()
    const view = render(<ConversationTabs />)

    fireEvent.click(currentTab(view)!.querySelector('[aria-label="Close tab"]')!)

    expect(compose$.activeTab.get()).toBe(tabId)
    expect(compose$.conversationThread.get()).toBe('')
  })

  it('closes a tab on a middle click', async () => {
    ui$.selectedThread.set('t-current')
    openThreadTab(message())
    const view = render(<ConversationTabs />)

    fireEvent(view.getByTitle('Task mail'), new MouseEvent('auxclick', { bubbles: true, button: 1 }))

    await waitFor(() => expect(compose$.tabs.get()).toHaveLength(0))
  })

  it('keeps the message of a compose tab in Drafts on a middle click', async () => {
    accounts$.set([{ id: 'acct', email: 'me@example.com', provider: 'custom' } as Account])
    const calls: { command: string; payload: any }[] = []
    const previousBridge = (window as any).go
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: any) => {
            calls.push({ command, payload })
            return command === 'mail.allocateIdentity' ? { message_id: 'draft-1@example.com' } : {}
          },
        },
      },
    }
    try {
      openComposeTab({ subject: 'Unsent' })
      const view = render(<ConversationTabs />)

      fireEvent(view.getByTitle('Unsent'), new MouseEvent('auxclick', { bubbles: true, button: 1 }))

      expect(compose$.tabs.get()).toHaveLength(0)
      await waitFor(() => expect(ui$.toast.get()).toBe('Saved to Drafts'))
      const saves = calls.filter((call) => call.command === 'mail.saveDraft')
      expect(saves.map((call) => call.payload.subject)).toEqual(['Unsent'])
    } finally {
      ;(window as any).go = previousBridge
      accounts$.set([])
    }
  })

  it('closes Current on a middle click', () => {
    ui$.selectedThread.set('t-current')
    openThreadTab(message())
    const view = render(<ConversationTabs />)

    fireEvent(currentTab(view)!, new MouseEvent('auxclick', { bubbles: true, button: 1 }))

    expect(compose$.conversationThread.get()).toBe('')
  })

  it('keeps a tab open on a right click', () => {
    openThreadTab(message())
    const view = render(<ConversationTabs />)

    fireEvent(view.getByTitle('Task mail'), new MouseEvent('auxclick', { bubbles: true, button: 2 }))

    expect(compose$.tabs.get()).toHaveLength(1)
  })

  it('shows the conversation behind the tabs by its subject, in italics', () => {
    mail$.threads.set([message({ thread_id: 't-current', subject: 'Picked mail' })])
    ui$.selectedThread.set('t-current')
    openThreadTab(message())
    const view = render(<ConversationTabs />)

    const label = currentTab(view)!.querySelector('button > span:last-of-type')!
    expect(label.textContent).toBe('Picked mail')
    expect(label.className).toContain('italic')
  })

  it('keeps Current as a tab of its own on a double click', () => {
    mail$.threads.set([message({ thread_id: 't-current', subject: 'Picked mail' })])
    ui$.selectedThread.set('t-current')
    const view = render(<ConversationTabs />)

    fireEvent.doubleClick(currentTab(view)!)

    expect(compose$.tabs.get().map((tab) => tab.threadId)).toEqual(['t-current'])
    expect(compose$.activeTab.get()).toBe('thread-t-current')
    expect(compose$.conversationThread.get()).toBe('')
  })

  it('hides the Current tab when no conversation is open behind the tabs', () => {
    // A task's mail opened with an empty pane: there is nothing to go back to,
    // and in kanban view the Current tab would close the pane outright.
    openThreadTab(message())
    const view = render(<ConversationTabs />)
    expect(currentTab(view)).toBeNull()
    expect(view.queryByTitle('Task mail')).not.toBeNull()
  })

  it('follows the kanban pane rather than the remembered thread on a board', () => {
    kanban$.activeBoardId.set('board-1')
    ui$.selectedThread.set('t-current')
    openThreadTab(message())
    const view = render(<ConversationTabs />)
    expect(currentTab(view)).toBeNull()

    act(() => kanban$.paneThreadId.set('t-card'))
    expect(currentTab(view)).not.toBeNull()
  })

  it('closes the Current conversation along with the tabs from its menu', () => {
    ui$.selectedThread.set('t-current')
    openThreadTab(message())
    openThreadTab(message({ thread_id: 't-other', subject: 'Other mail' }))
    const view = render(<ConversationTabs />)

    fireEvent.contextMenu(currentTab(view)!)
    // Current sits first: nothing lies to its left.
    expect((view.getByText('Close tabs to the left').closest('button') as HTMLButtonElement).disabled).toBe(true)
    fireEvent.click(view.getByText('Close all tabs'))

    expect(compose$.tabs.get()).toHaveLength(0)
    expect(compose$.conversationThread.get()).toBe('')
    expect(ui$.selectedThread.get()).toBe('')
  })

  it("closes only the tabs from Current's close-others entry", () => {
    ui$.selectedThread.set('t-current')
    openThreadTab(message())
    const view = render(<ConversationTabs />)

    fireEvent.contextMenu(currentTab(view)!)
    fireEvent.click(view.getByText('Close other tabs'))

    expect(compose$.tabs.get()).toHaveLength(0)
    expect(compose$.activeTab.get()).toBe('')
    expect(ui$.selectedThread.get()).toBe('t-current')
  })

  it('moves the conversation chosen from its context menu without changing the active tab', async () => {
    openThreadTab(message({ thread_id: 't-a', subject: 'First' }))
    openThreadTab(message({ thread_id: 't-b', subject: 'Second' }))
    const calls: { command: string; payload: any }[] = []
    const previousBridge = (window as any).go
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: any) => {
            calls.push({ command, payload })
            return command === 'threadWindow.open' ? 'destination' : true
          },
        },
      },
    }
    try {
      const view = render(<ConversationTabs />)
      fireEvent.contextMenu(view.getByTitle('First'))
      fireEvent.click(view.getByText('Move tab to new window'))
      await waitFor(() => expect(compose$.tabs.peek().map((tab) => tab.threadId)).toEqual(['t-b']))
      expect(compose$.activeTab.peek()).toBe('thread-t-b')
      expect(calls.find((call) => call.command === 'threadWindow.open')?.payload.thread_id).toBe('t-a')
    } finally {
      ;(window as any).go = previousBridge
    }
  })

  it('offers moving Current and composer tabs from their menus', () => {
    accounts$.set([{ id: 'acct', email: 'me@example.com', provider: 'custom' } as Account])
    ui$.selectedThread.set('t-current')
    openComposeTab({ text: 'Unsaved editor' })
    const view = render(<ConversationTabs />)
    fireEvent.contextMenu(currentTab(view)!)
    expect(view.getByText('Move tab to new window')).toBeTruthy()
    fireEvent.keyDown(window, { key: 'Escape' })
    fireEvent.contextMenu(view.getByTitle('New message'))
    expect(view.getByText('Move tab to new window')).toBeTruthy()
  })

  it('reorders tabs by dragging, leaving the active tab and Current alone', async () => {
    ui$.selectedThread.set('t-current')
    openThreadTab(message({ thread_id: 't-a', subject: 'First' }))
    openThreadTab(message({ thread_id: 't-b', subject: 'Second' }))
    const rect = spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
      const tab = this.closest('[data-tab-id]')
      const left = tab ? [...tab.parentElement!.children].indexOf(tab) * 100 : 0
      return new DOMRect(left, 0, 100, 36)
    })
    const view = render(<ConversationTabs />)
    const first = view.getByTitle('First')

    fireEvent.mouseDown(first, { clientX: 150, clientY: 10, button: 0 })
    fireEvent.mouseMove(document, { clientX: 170, clientY: 10 })
    fireEvent.mouseMove(document, { clientX: 260, clientY: 10 })
    await waitFor(() => expect(first.className).toContain('z-20'))
    fireEvent.mouseUp(document)
    rect.mockRestore()
    // dnd-kit retains its document click listener for 50ms after dragging.
    await new Promise((resolve) => setTimeout(resolve, 60))

    expect(compose$.tabs.get().map((tab) => tab.threadId)).toEqual(['t-b', 't-a'])
    expect(compose$.activeTab.get()).toBe('thread-t-b')
    const strip = [...document.querySelectorAll('[data-tab-id]')].map((tab) => tab.getAttribute('data-tab-id'))
    expect(strip).toEqual(['', 'thread-t-b', 'thread-t-a'])
  })

  it('does not start a drag from the close button', async () => {
    openThreadTab(message({ thread_id: 't-a', subject: 'First' }))
    openThreadTab(message({ thread_id: 't-b', subject: 'Second' }))
    const view = render(<ConversationTabs />)
    const first = view.getByTitle('First')

    fireEvent.mouseDown(first.querySelector('button')!, { clientX: 10, clientY: 10, button: 0 })
    fireEvent.mouseMove(document, { clientX: 200, clientY: 10 })
    fireEvent.mouseUp(document)

    expect(first.className).not.toContain('z-20')
    expect(compose$.tabs.get().map((tab) => tab.threadId)).toEqual(['t-a', 't-b'])
  })

  describe('with conversation tabs off', () => {
    beforeEach(() => settings$.conversationTabs.set(false))
    afterEach(() => settings$.conversationTabs.set(true))

    it('shows no strip for Current alone', () => {
      compose$.conversationThread.set('t-current')
      const view = render(<ConversationTabs />)
      expect(view.container.firstChild).toBeNull()
    })

    it('shows Current beside a compose tab', () => {
      compose$.conversationThread.set('t-current')
      openComposeTab()
      const view = render(<ConversationTabs />)
      expect(currentTab(view)).not.toBeNull()
    })
  })
})
