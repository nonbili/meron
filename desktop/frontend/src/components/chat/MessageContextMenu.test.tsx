import { afterEach, expect, it } from 'bun:test'
import { cleanup, fireEvent, render } from '@testing-library/react'
import '../../states/compose'
import { runToastUndo } from '../../states/ui'
import type { Message } from '../../types'
import { MessageContextMenu } from './MessageContextMenu'

afterEach(cleanup)

const message = { id: 'm1', account_id: 'ada@example.com', folder_id: 'INBOX', body: 'Read the post' } as Message

it('offers the link as well as the text selected by right-clicking it', () => {
  const copied: string[] = []
  const runtime = (window as any).runtime
  ;(window as any).runtime = {
    ClipboardSetText: async (text: string) => {
      copied.push(text)
      return true
    },
  }
  try {
    const state = { x: 0, y: 0, message, linkUrl: 'https://example.com/x', selection: 'the post' }
    const view = render(<MessageContextMenu state={state} isRSS={false} onClose={() => {}} />)
    expect(view.getByText('Open link')).toBeTruthy()
    fireEvent.click(view.getByText('Copy link address'))
    fireEvent.click(view.getByText('Copy'))
    expect(copied).toEqual(['https://example.com/x', 'the post'])
  } finally {
    ;(window as any).runtime = runtime
  }
})

it('offers reactions only on a message that takes them', () => {
  const show = (extra: object, reactOnly = false) =>
    render(
      <MessageContextMenu
        state={{ x: 0, y: 0, message: { ...message, ...extra }, reactOnly }}
        isRSS={false}
        onClose={() => {}}
      />,
    )
  expect(show({}).queryByRole('group', { name: 'React' })).toBeNull()
  cleanup()
  const menu = show({ can_react: true })
  expect(menu.getByRole('button', { name: 'React 👍' })).toBeTruthy()
  expect(menu.getByText('Copy message text')).toBeTruthy()
  cleanup()
  // From the message's react button: the emoji alone.
  const picker = show({ can_react: true }, true)
  expect(picker.getByRole('button', { name: 'React 👍' })).toBeTruthy()
  expect(picker.queryByText('Copy message text')).toBeNull()
})

it('finds any emoji behind the usual ones, and offers it first the next time', async () => {
  const sent: unknown[] = []
  const go = (window as any).go
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: unknown) => {
          if (command === 'mail.react') sent.push(payload)
          return {}
        },
      },
    },
  }
  try {
    const show = (id: string) => {
      const view = render(
        <MessageContextMenu
          state={{ x: 0, y: 0, message: { ...message, id, can_react: true }, reactOnly: true }}
          isRSS={false}
          onClose={() => {}}
        />,
      )
      fireEvent.click(view.getByRole('button', { name: 'More emoji' }))
      return view
    }
    const picker = show('m2')
    await picker.findByRole('region', { name: 'Flags' })
    expect(picker.queryByRole('region', { name: 'Recently used' })).toBeNull()
    const search = picker.getByRole('textbox', { name: 'Search emoji' })
    fireEvent.change(search, { target: { value: 'zzzz' } })
    expect(picker.getByText('No emoji found')).toBeTruthy()
    const list = picker.getByText('No emoji found').parentElement!
    list.scrollTop = 200
    fireEvent.change(search, { target: { value: 'rowing' } })
    expect(list.scrollTop).toBe(0)
    // This Enter only ends an input method's composition.
    fireEvent.keyDown(search, { key: 'Enter', keyCode: 229 })
    expect(sent).toEqual([])
    fireEvent.keyDown(search, { key: 'Enter' })
    expect(sent).toEqual([{ message: 'm2', emoji: '🚣', prepare: true }])
    runToastUndo()
    cleanup()

    const again = show('m3')
    const recent = await again.findByRole('region', { name: 'Recently used' })
    expect(recent.textContent).toContain('🚣')
    // Its tab is lit first, and can be gone back to from another.
    const lit = () => again.container.ownerDocument.querySelector('[aria-current="true"]')?.getAttribute('aria-label')
    await again.findByRole('button', { name: 'Flags' })
    expect(lit()).toBe('Recently used')
    fireEvent.click(again.getByRole('button', { name: 'Flags' }))
    expect(lit()).toBe('Flags')
    fireEvent.click(again.getByRole('button', { name: 'Recently used' }))
    expect(lit()).toBe('Recently used')
    // Clearing a search starts over from the first.
    fireEvent.click(again.getByRole('button', { name: 'Flags' }))
    const searchAgain = again.getByPlaceholderText('Search emoji')
    fireEvent.change(searchAgain, { target: { value: 'rowing' } })
    fireEvent.change(searchAgain, { target: { value: '' } })
    expect(lit()).toBe('Recently used')
  } finally {
    ;(window as any).go = go
  }
})
