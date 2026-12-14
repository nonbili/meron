import { testAccount } from '../../test/account'
import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import { isMac, setShortcutOverrides } from '../../lib/shortcuts'
import { calendar$ } from '../../states/calendar'
import { mail$ } from '../../states/mailState'
import { ui$ } from '../../states/ui'
import { kanban$, kanbanBoardColumnKey, kanbanColumnKey } from '../../states/kanban'
import { settings$ } from '../../states/settings'
import { compose$ } from '../../states/composeState'
import { accounts$ } from '../../states/accounts'
import { AppHotkeys } from './AppHotkeys'
import { bulkArchiveSelected, bulkDeleteSelected } from '../../states/mailMoves'
import { useEscapeKey } from '../../lib/useEscapeKey'

const original = (window as any).go
let calls: string[] = []

beforeEach(() => {
  calls = []
  ;(window as any).go = { main: { App: { Invoke: async (command: string) => void calls.push(command) } } }
  ui$.selectedAccount.set('acct')
  ui$.selectedFolder.set('inbox')
  ui$.selectedThread.set('acct#INBOX#7')
  mail$.threads.set([{ id: 'acct#INBOX#7', account_id: 'acct', folder_id: 'inbox' } as any])
  // Tabs another test file left open would come forward as Esc closes a card
  // conversation, and keep the keyboard off its card.
  compose$.tabs.set([])
  compose$.activeTab.set('')
})

afterEach(() => {
  cleanup()
  ui$.calendarOpen.set(false)
  ui$.calendarPanelOpen.set(false)
  calendar$.editor.set(null)
  ui$.selectedThread.set('')
  mail$.threads.set([])
  ;(window as any).go = original
})

describe('AppHotkeys', () => {
  it('opens EML files from the window and HTML frames, including a rebound shortcut', async () => {
    render(<AppHotkeys />)
    await act(async () => {
      fireEvent.keyDown(document.body, { key: 'o', ctrlKey: !isMac, metaKey: isMac, repeat: true })
      expect(calls.filter((command) => command === 'eml.open')).toHaveLength(0)
      fireEvent.keyDown(document.body, { key: 'o', ctrlKey: !isMac, metaKey: isMac })
    })
    expect(calls.filter((command) => command === 'eml.open')).toHaveLength(1)
    try {
      setShortcutOverrides({ 'eml.open': { mod: true, shift: true, key: 'o' } })
      fireEvent.keyDown(document.body, { key: 'o', ctrlKey: !isMac, metaKey: isMac })
      expect(calls.filter((command) => command === 'eml.open')).toHaveLength(1)
      const event = new CustomEvent('meron.frameKeyDown', {
        cancelable: true,
        detail: { key: 'o', mod: true, shift: true },
      })
      window.dispatchEvent(event)
      expect(event.defaultPrevented).toBe(true)
      expect(calls.filter((command) => command === 'eml.open')).toHaveLength(2)
    } finally {
      setShortcutOverrides({})
    }
  })

  it('keeps mail shortcuts off the mail the calendar hides', async () => {
    ui$.calendarOpen.set(true)
    render(<AppHotkeys />)
    fireEvent.keyDown(document.body, { key: 'e' })
    fireEvent.keyDown(document.body, { key: '#', shiftKey: true })
    fireEvent.keyDown(document.body, { key: 'Delete' })
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(calls.filter((command) => command.startsWith('mail.'))).toEqual([])
    expect(ui$.selectedThread.peek()).toBe('acct#INBOX#7')
  })

  // A batch may empty the selection with threads still to go; Delete must not
  // fall back to the thread that came into view behind it.
  it('keeps Delete off the open thread while a bulk delete runs', async () => {
    let finish: (value: unknown) => void = () => {}
    ;(window as any).go.main.App.Invoke = (command: string) => {
      calls.push(command)
      return command === 'mail.delete' ? new Promise((resolve) => (finish = resolve)) : Promise.resolve({})
    }
    const item = {
      key: 'acct#INBOX#8',
      groupKey: '',
      threadId: 'acct#INBOX#8',
      accountId: 'acct',
      folderId: 'inbox',
      surface: 'thread-list' as const,
      kind: 'mail' as const,
      unread: false,
      starred: false,
      draft: false,
      trash: false,
    }
    const batch = bulkDeleteSelected([item])
    const view = render(
      <>
        <AppHotkeys />
        <div data-thread-list>
          <button>row</button>
        </div>
      </>,
    )
    const row = view.getByText('row')
    row.focus()
    fireEvent.keyDown(row, { key: 'Delete' })
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(calls.filter((command) => command === 'mail.delete')).toHaveLength(1)
    finish({ deleted: 1 })
    await batch
  })

  it('keeps archive off the open thread while a bulk archive runs', async () => {
    let finish: (value: unknown) => void = () => {}
    ;(window as any).go.main.App.Invoke = (command: string) => {
      calls.push(command)
      return command === 'mail.archive' ? new Promise((resolve) => (finish = resolve)) : Promise.resolve({})
    }
    const batch = bulkArchiveSelected([
      {
        key: 'acct#INBOX#8',
        groupKey: '',
        threadId: 'acct#INBOX#8',
        accountId: 'acct',
        folderId: 'inbox',
        surface: 'thread-list',
        kind: 'mail',
        unread: false,
        starred: false,
        draft: false,
        trash: false,
      },
    ])
    render(<AppHotkeys />)
    fireEvent.keyDown(document.body, { key: 'e' })
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(calls.filter((command) => command === 'mail.archive')).toHaveLength(1)
    finish({ moved: 1, thread_id: 'acct#Archive#8' })
    await batch
  })

  it('keeps mail shortcuts off the mail under the event editor from the panel', async () => {
    ui$.calendarPanelOpen.set(true)
    calendar$.editor.set({ mode: 'new', day: Date.now() })
    render(<AppHotkeys />)
    fireEvent.keyDown(document.body, { key: 'e' })
    fireEvent.keyDown(document.body, { key: 'Delete' })
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(calls.filter((command) => command.startsWith('mail.'))).toEqual([])
  })

  it('keeps rail shortcuts from leaving an open event editor', async () => {
    ui$.calendarOpen.set(true)
    calendar$.editor.set({ mode: 'new', day: Date.now() })
    render(<AppHotkeys />)
    fireEvent.keyDown(document.body, { key: '1', ctrlKey: !isMac, metaKey: isMac })
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(ui$.calendarOpen.peek()).toBe(true)
    expect(calendar$.editor.peek()).not.toBeNull()
  })

  it('opens a reply to everyone in the full editor with A', () => {
    const thread = {
      id: 'acct#INBOX#7',
      thread_id: 'acct#INBOX#7',
      account_id: 'acct',
      folder_id: 'inbox',
      from_name: 'Them',
      from_addr: 'them@example.com',
      subject: 'Plans',
      reply: {
        to: 'Them <them@example.com>',
        cc: '',
        all_to: 'Them <them@example.com>',
        all_cc: 'Alice <alice@example.com>',
        all_adds_recipients: true,
      },
    } as any
    mail$.threads.set([thread])
    mail$.messages.set([thread])
    const previousAccounts = accounts$.peek()
    accounts$.set([
      testAccount({
        id: 'acct',
        email: 'me@example.com',
        display_name: 'Me',
        provider: 'custom',
        auth_type: 'password',
        imap_host: 'imap.example.com',
        imap_port: 993,
        smtp_host: 'smtp.example.com',
        smtp_port: 465,
        tls: true,
      }),
    ])
    try {
      render(<AppHotkeys />)
      fireEvent.keyDown(document.body, { key: 'a' })
      expect(compose$.tabs.peek()[0]?.compose?.cc).toBe('Alice <alice@example.com>')
    } finally {
      accounts$.set(previousAccounts)
      mail$.messages.set([])
      compose$.tabs.set([])
      compose$.activeTab.set('')
    }
  })

  it('leaves A alone without an open conversation', () => {
    ui$.selectedThread.set('')
    render(<AppHotkeys />)
    fireEvent.keyDown(document.body, { key: 'a' })
    expect(compose$.tabs.peek()).toEqual([])
  })

  it('still archives the selected thread with the calendar closed', async () => {
    render(<AppHotkeys />)
    fireEvent.keyDown(document.body, { key: 'e' })
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(calls).toContain('mail.archive')
  })

  // ⌫ on a Mac keyboard sends Backspace, so it deletes like Delete does — but
  // only with focus in the thread list, never from a text field or elsewhere.
  it('deletes the selected thread with Backspace or Delete from the thread list', async () => {
    ;(window as any).go.main.App.Invoke = async (command: string) => {
      calls.push(command)
      return {}
    }
    const view = render(
      <>
        <AppHotkeys />
        <input aria-label="elsewhere" />
        <div data-thread-list>
          <input aria-label="search" />
          <button>row</button>
        </div>
      </>,
    )
    const deletes = () => calls.filter((command) => command === 'mail.delete').length

    const search = view.getByLabelText('search')
    search.focus()
    fireEvent.keyDown(search, { key: 'Backspace' })
    const elsewhere = view.getByLabelText('elsewhere')
    elsewhere.focus()
    fireEvent.keyDown(elsewhere, { key: 'Backspace' })
    elsewhere.blur()
    fireEvent.keyDown(document.body, { key: 'Backspace' })
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(deletes()).toBe(0)

    const row = view.getByText('row')
    for (const key of ['Backspace', 'Delete']) {
      // The first delete takes the thread out of the list; put it back.
      ui$.selectedThread.set('acct#INBOX#7')
      mail$.threads.set([{ id: 'acct#INBOX#7', account_id: 'acct', folder_id: 'inbox' } as any])
      row.focus()
      const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })
      row.dispatchEvent(event)
      expect(event.defaultPrevented).toBe(true)
      await new Promise((resolve) => setTimeout(resolve, 20))
    }
    expect(deletes()).toBe(2)
  })

  // WebKit (the macOS webview) doesn't focus a <button> on click, so a clicked
  // row leaves focus on <body>; the click alone must open the delete scope.
  it('deletes with Backspace after clicking a row that WebKit left unfocused', async () => {
    ;(window as any).go.main.App.Invoke = async (command: string) => {
      calls.push(command)
      return {}
    }
    const view = render(
      <>
        <AppHotkeys />
        <div data-thread-list>
          <button>row</button>
        </div>
        <div aria-label="message">message</div>
      </>,
    )
    const deletes = () => calls.filter((command) => command === 'mail.delete').length

    // A click outside the list closes the scope again.
    fireEvent.pointerDown(view.getByText('row'))
    fireEvent.pointerDown(view.getByLabelText('message'))
    fireEvent.keyDown(document.body, { key: 'Backspace' })
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(deletes()).toBe(0)

    fireEvent.pointerDown(view.getByText('row'))
    expect(document.activeElement).toBe(document.body)
    fireEvent.keyDown(document.body, { key: 'Backspace' })
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(deletes()).toBe(1)
  })

  it('leaves Backspace in the thread list alone while a modal is open', async () => {
    ui$.settingsOpen.set(true)
    try {
      const view = render(
        <>
          <AppHotkeys />
          <div data-thread-list>
            <button>row</button>
          </div>
        </>,
      )
      const row = view.getByText('row')
      row.focus()
      fireEvent.keyDown(row, { key: 'Backspace' })
      await new Promise((resolve) => setTimeout(resolve, 20))
      expect(calls.filter((command) => command === 'mail.delete')).toEqual([])
    } finally {
      ui$.settingsOpen.set(false)
    }
  })

  it('steps threads with Alt+arrows from the message, but not from a text field', () => {
    mail$.threads.set([
      { id: 'acct#INBOX#7', thread_id: 'acct#INBOX#7', account_id: 'acct', folder_id: 'inbox' } as any,
      { id: 'acct#INBOX#8', thread_id: 'acct#INBOX#8', account_id: 'acct', folder_id: 'inbox' } as any,
    ])
    const view = render(
      <>
        <AppHotkeys />
        <textarea aria-label="reply" />
        <div data-message-scroller tabIndex={-1}>
          <p>body</p>
        </div>
      </>,
    )
    fireEvent.keyDown(view.getByLabelText('reply'), { key: 'ArrowDown', altKey: true })
    expect(ui$.selectedThread.peek()).toBe('acct#INBOX#7')

    fireEvent.keyDown(view.getByText('body'), { key: 'ArrowDown', altKey: true })
    expect(ui$.selectedThread.peek()).toBe('acct#INBOX#8')
  })

  it('hands focus back to the selected thread row on Esc in the message', () => {
    const view = render(
      <>
        <AppHotkeys />
        <section data-thread-list>
          <button data-thread-row>other</button>
          <button data-thread-row data-active>
            selected
          </button>
        </section>
        <div data-message-scroller tabIndex={-1}>
          <p>body</p>
        </div>
      </>,
    )
    // happy-dom lays nothing out; any rect counts the row as on screen.
    view.getByText('selected').getClientRects = () => [{}] as unknown as DOMRectList
    const notCanceled = fireEvent.keyDown(view.getByText('body'), { key: 'Escape' })
    expect(notCanceled).toBe(false)
    expect(document.activeElement).toBe(view.getByText('selected'))
  })

  it('keeps the arrow keys on the message after its focused card unmounts', () => {
    mail$.threads.set([
      { id: 'acct#INBOX#7', thread_id: 'acct#INBOX#7', account_id: 'acct', folder_id: 'inbox' } as any,
      { id: 'acct#INBOX#8', thread_id: 'acct#INBOX#8', account_id: 'acct', folder_id: 'inbox' } as any,
    ])
    const view = render(
      <>
        <AppHotkeys />
        <div data-message-scroller data-testid="scroller" tabIndex={-1}>
          <button>card</button>
        </div>
      </>,
    )
    const scroller = view.getByTestId('scroller')
    // happy-dom lays nothing out; any rect counts the scroller as on screen.
    scroller.getClientRects = () => [{}] as unknown as DOMRectList
    const scrolls: unknown[] = []
    scroller.scrollBy = ((options: unknown) => void scrolls.push(options)) as typeof scroller.scrollBy

    // Expanding a message swaps its card, dropping focus to <body>.
    const card = view.getByText('card')
    card.focus()
    card.remove()
    expect(document.activeElement).toBe(document.body)
    expect(fireEvent.keyDown(document.body, { key: 'ArrowDown' })).toBe(false)
    expect(scrolls).toHaveLength(1)
    expect(ui$.selectedThread.peek()).toBe('acct#INBOX#7')

    // A click outside the message hands the arrows back to the list.
    fireEvent.pointerDown(document.body)
    fireEvent.keyDown(document.body, { key: 'ArrowDown' })
    expect(ui$.selectedThread.peek()).toBe('acct#INBOX#8')
  })

  it('leaves the arrow keys to the message while focus is in it', () => {
    mail$.threads.set([
      { id: 'acct#INBOX#7', thread_id: 'acct#INBOX#7', account_id: 'acct', folder_id: 'inbox' } as any,
      { id: 'acct#INBOX#8', thread_id: 'acct#INBOX#8', account_id: 'acct', folder_id: 'inbox' } as any,
    ])
    const view = render(
      <>
        <AppHotkeys />
        <div data-message-scroller tabIndex={-1}>
          <p>body</p>
        </div>
      </>,
    )
    const notCanceled = fireEvent.keyDown(view.getByText('body'), { key: 'ArrowDown' })
    expect(notCanceled).toBe(true)
    expect(ui$.selectedThread.peek()).toBe('acct#INBOX#7')

    fireEvent.keyDown(document.body, { key: 'ArrowDown' })
    expect(ui$.selectedThread.peek()).toBe('acct#INBOX#8')
  })

  it("hands focus to the closed conversation's card when Esc closes the kanban pane", () => {
    kanban$.activeBoardId.set('board-1')
    kanban$.paneThreadId.set('acct#INBOX#7')
    kanban$.paneColumnKey.set('board-1:col-b')
    try {
      const view = render(
        <>
          <AppHotkeys />
          <section data-thread-list data-kanban-column="board-1:col-a">
            <button data-thread-row data-active>
              same thread, other column
            </button>
          </section>
          <section data-thread-list data-kanban-column="board-1:col-b">
            <button data-thread-row>other</button>
            <button data-thread-row data-active>
              opened card
            </button>
          </section>
          <div data-message-scroller tabIndex={-1}>
            <p>body</p>
          </div>
        </>,
      )
      fireEvent.keyDown(view.getByText('body'), { key: 'Escape' })
      expect(kanban$.paneThreadId.peek()).toBe('')
      expect(document.activeElement).toBe(view.getByText('opened card'))
      expect(kanban$.keyboardCard.peek()).toEqual({ threadId: 'acct#INBOX#7', columnKey: 'board-1:col-b' })
    } finally {
      kanban$.activeBoardId.set('')
      kanban$.paneThreadId.set('')
      kanban$.paneColumnKey.set('')
      kanban$.keyboardCard.set(null)
    }
  })

  it('leaves focus alone when Esc closes the conversation behind a reader tab', () => {
    kanban$.activeBoardId.set('board-1')
    kanban$.paneThreadId.set('acct#INBOX#7')
    kanban$.paneColumnKey.set('board-1:col-b')
    compose$.tabs.set([{ id: 'tab-1', kind: 'reader', threadId: 'acct#INBOX#9' } as any])
    compose$.activeTab.set('tab-1')
    try {
      const view = render(
        <>
          <AppHotkeys />
          <section data-thread-list data-kanban-column="board-1:col-b">
            <button data-thread-row data-active>
              opened card
            </button>
          </section>
          <div data-message-scroller tabIndex={-1}>
            <p>tab body</p>
          </div>
        </>,
      )
      const scroller = view.getByText('tab body').parentElement!
      scroller.focus()
      fireEvent.keyDown(scroller, { key: 'Escape' })
      expect(kanban$.paneThreadId.peek()).toBe('')
      expect(document.activeElement).toBe(scroller)
      expect(kanban$.keyboardCard.peek()).toBeNull()
    } finally {
      compose$.tabs.set([])
      compose$.activeTab.set('')
      kanban$.activeBoardId.set('')
      kanban$.paneThreadId.set('')
      kanban$.paneColumnKey.set('')
      kanban$.keyboardCard.set(null)
    }
  })

  it('leaves a kept card tab be when Esc is pressed in the full calendar', () => {
    kanban$.activeBoardId.set('board-1')
    kanban$.paneThreadId.set('')
    compose$.tabs.set([{ id: 'thread-acct#INBOX#9', kind: 'thread', threadId: 'acct#INBOX#9' } as any])
    compose$.activeTab.set('thread-acct#INBOX#9')
    ui$.calendarOpen.set(true)
    try {
      render(<AppHotkeys />)
      fireEvent.keyDown(document.body, { key: 'Escape' })
      expect(compose$.tabs.peek()).toHaveLength(1)
    } finally {
      ui$.calendarOpen.set(false)
      compose$.tabs.set([])
      compose$.activeTab.set('')
      kanban$.activeBoardId.set('')
    }
  })

  it('applies action shortcuts to the card selected from the keyboard', () => {
    kanban$.activeBoardId.set('board-1')
    kanban$.paneThreadId.set('')
    ui$.selectedThread.set('')
    kanban$.keyboardCard.set({ threadId: 'acct#INBOX#7', columnKey: 'board-1:col-b' })
    const invoked: Array<{ command: string; payload: any }> = []
    ;(window as any).go.main.App.Invoke = async (command: string, payload: unknown) => {
      invoked.push({ command, payload })
      return {}
    }
    try {
      render(<AppHotkeys />)
      fireEvent.keyDown(document.body, { key: 'e' })
      expect(invoked.find((call) => call.command === 'mail.archive')?.payload).toEqual({ thread_id: 'acct#INBOX#7' })
    } finally {
      kanban$.activeBoardId.set('')
      kanban$.keyboardCard.set(null)
    }
  })

  it("hands focus to the closed conversation's card when Esc comes from a message frame", () => {
    kanban$.activeBoardId.set('board-1')
    kanban$.paneThreadId.set('acct#INBOX#7')
    kanban$.paneColumnKey.set('board-1:col-b')
    try {
      const view = render(
        <>
          <AppHotkeys />
          <section data-thread-list data-kanban-column="board-1:col-b">
            <button data-thread-row data-active>
              opened card
            </button>
          </section>
        </>,
      )
      window.dispatchEvent(new CustomEvent('meron.frameKeyDown', { detail: { key: 'Escape' }, cancelable: true }))
      expect(kanban$.paneThreadId.peek()).toBe('')
      expect(document.activeElement).toBe(view.getByText('opened card'))
    } finally {
      kanban$.activeBoardId.set('')
      kanban$.paneThreadId.set('')
      kanban$.paneColumnKey.set('')
    }
  })

  // A preview opened from the conversation (the image gallery) closes on Esc
  // through the Escape stack. With focus left in the message frame, the key
  // reaches the app only as the frame's forwarded chord: it must close the
  // preview, not the conversation behind it.
  it('closes an open preview, not the conversation, when Esc comes from a message frame', () => {
    kanban$.activeBoardId.set('board-1')
    kanban$.paneThreadId.set('acct#INBOX#7')
    let closed = 0
    function Preview() {
      useEscapeKey(() => closed++)
      return null
    }
    try {
      render(
        <>
          <AppHotkeys />
          <Preview />
        </>,
      )
      const forwarded = new CustomEvent('meron.frameKeyDown', { detail: { key: 'Escape' }, cancelable: true })
      window.dispatchEvent(forwarded)
      expect(closed).toBe(1)
      expect(kanban$.paneThreadId.peek()).toBe('acct#INBOX#7')
      expect(forwarded.defaultPrevented).toBe(true)
    } finally {
      // The forwarded key marks the keyboard as in the message (module state);
      // a click elsewhere resets that, as the user's next click would.
      fireEvent.pointerDown(document.body)
      kanban$.activeBoardId.set('')
      kanban$.paneThreadId.set('')
    }
  })

  it('moves the selection from the focused card, without opening it, while no conversation is open', () => {
    const inbox = { accountId: 'acct', folderId: 'inbox' }
    const card = (n: number) => ({ id: `m${n}`, thread_id: `t${n}`, account_id: 'acct', folder_id: 'inbox' }) as any
    const previousBoards = settings$.kanbanBoards.peek()
    settings$.kanbanBoards.set([{ id: 'b1', name: 'Board', columns: [inbox] }] as any)
    kanban$.activeBoardId.set('b1')
    kanban$.threads.set({ [kanbanColumnKey(inbox)]: [card(1), card(2), card(3), card(4)] })
    kanban$.paneThreadId.set('')
    kanban$.paneColumnKey.set('')
    compose$.tabs.set([])
    compose$.activeTab.set('')
    ui$.selectedThread.set('')
    try {
      const view = render(
        <>
          <AppHotkeys />
          <section data-thread-list data-kanban-column={kanbanBoardColumnKey('b1', inbox)}>
            <div data-kanban-thread="t2">
              <button data-thread-row>card 2</button>
            </div>
          </section>
        </>,
      )
      view.getByText('card 2').focus()
      fireEvent.keyDown(view.getByText('card 2'), { key: 'ArrowDown' })
      expect(kanban$.keyboardCard.peek()?.threadId).toBe('t3')
      expect(kanban$.paneThreadId.peek()).toBe('')

      kanban$.keyboardCard.set(null)
      view.getByText('card 2').focus()
      fireEvent.keyDown(view.getByText('card 2'), { key: 'j' })
      expect(kanban$.keyboardCard.peek()?.threadId).toBe('t3')
      expect(kanban$.paneThreadId.peek()).toBe('')
    } finally {
      settings$.kanbanBoards.set(previousBoards)
      kanban$.keyboardCard.set(null)
      kanban$.activeBoardId.set('')
      kanban$.threads.set({})
      kanban$.paneThreadId.set('')
      kanban$.paneColumnKey.set('')
    }
  })
})
