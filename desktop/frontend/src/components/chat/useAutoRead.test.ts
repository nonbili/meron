import { afterEach, beforeEach, expect, it, jest, mock, spyOn } from 'bun:test'
import { act, cleanup, renderHook } from '@testing-library/react'
import { mail$ } from '../../states/mail'
import { hydrateSettings } from '../../states/settings'
import type { Message } from '../../types'
import { useConversationScroll } from './useConversationScroll'
import { useAutoRead } from './useAutoRead'

beforeEach(() => jest.useFakeTimers())
afterEach(() => {
  cleanup()
  jest.useRealTimers()
})

it('opens immediately by default and disables automatic marking for Never', () => {
  const mark = mock()
  const view = renderHook(({ seconds }) => useAutoRead('thread', seconds, mark), {
    initialProps: { seconds: 0 },
  })
  view.result.current()
  expect(mark).toHaveBeenCalledTimes(1)

  view.rerender({ seconds: -1 })
  view.result.current()
  act(() => jest.advanceTimersByTime(6000))
  expect(mark).toHaveBeenCalledTimes(1)
})

it('waits the selected time, then checks the current view and respects later scroll events', () => {
  const initialMark = mock()
  const currentMark = mock()
  const view = renderHook(({ mark }) => useAutoRead('thread', 2, mark), {
    initialProps: { mark: initialMark },
  })
  act(() => jest.advanceTimersByTime(1999))
  view.result.current()
  expect(initialMark).not.toHaveBeenCalled()

  view.rerender({ mark: currentMark })
  act(() => jest.advanceTimersByTime(1))
  expect(initialMark).not.toHaveBeenCalled()
  expect(currentMark).toHaveBeenCalledTimes(1)
  view.result.current()
  expect(currentMark).toHaveBeenCalledTimes(2)
})

it('cancels pending marks when switching, closing, or unmounting the conversation', () => {
  const mark = mock()
  const view = renderHook(({ key }) => useAutoRead(key, 1, mark), {
    initialProps: { key: 'first' },
  })
  act(() => jest.advanceTimersByTime(900))
  view.rerender({ key: 'second' })
  act(() => jest.advanceTimersByTime(100))
  expect(mark).not.toHaveBeenCalled()

  view.rerender({ key: '' })
  act(() => jest.advanceTimersByTime(1000))
  expect(mark).not.toHaveBeenCalled()

  view.rerender({ key: 'second' })
  view.unmount()
  act(() => jest.advanceTimersByTime(1000))
  expect(mark).not.toHaveBeenCalled()
})

it('leaves a message manually marked unread while the conversation is waiting', async () => {
  const markRead = mock()
  const invoke = async (command: string, payload: unknown) => {
    if (command === 'mail.markRead') markRead(payload)
    return { ok: true }
  }
  const previousGo = Object.getOwnPropertyDescriptor(window, 'go')
  Object.defineProperty(window, 'go', { configurable: true, value: { main: { App: { Invoke: invoke } } } })
  const focus = spyOn(document, 'hasFocus').mockReturnValue(true)
  const container = document.createElement('div')
  container.getBoundingClientRect = () => new DOMRect(0, 0, 400, 400)
  const bubbles = ['manual', 'automatic'].map((id, index) => {
    const item = document.createElement('div')
    item.dataset.messageId = id
    item.getBoundingClientRect = () => new DOMRect(0, index * 100, 400, 100)
    container.append(item)
    return item
  })
  const messages = bubbles.map(
    ({ dataset }, index) =>
      ({ id: dataset.messageId!, thread_id: 'thread', folder_id: 'INBOX', unread: index === 1 }) as Message,
  )
  const previousMessages = mail$.messages.peek()
  try {
    hydrateSettings({ mark_as_read_after: 1 })
    mail$.messages.set(messages)
    bubbles[1].dataset.unread = 'true'
    const view = renderHook(
      ({ rows }) => {
        const scroll = useConversationScroll('thread', rows, '', rows.map((row) => Number(row.unread)).join(''))
        scroll.scrollRef.current = container
        return scroll
      },
      { initialProps: { rows: messages } },
    )
    bubbles[0].dataset.unread = 'true'
    const updated = [{ ...messages[0], unread: true }, messages[1]]
    mail$.messages.set(updated)
    view.rerender({ rows: updated })
    expect(markRead).not.toHaveBeenCalled()

    await act(async () => jest.advanceTimersByTime(1000))

    expect(markRead).toHaveBeenCalledWith({
      thread_id: 'thread',
      folder: 'INBOX',
      message_ids: ['automatic'],
    })
    expect(mail$.messages.peek().map(({ unread }) => unread)).toEqual([true, false])
  } finally {
    cleanup()
    hydrateSettings({ mark_as_read_after: 0 })
    mail$.messages.set(previousMessages)
    focus.mockRestore()
    if (previousGo) Object.defineProperty(window, 'go', previousGo)
    else Reflect.deleteProperty(window, 'go')
  }
})
