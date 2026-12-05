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

// A stand-in view: the ids currently readable, or null when nobody is looking.
function setup(seconds: number, key = 'thread') {
  let readable: string[] | null = []
  const mark = mock()
  const view = renderHook(({ key, seconds }) => useAutoRead(key, seconds, () => readable, mark), {
    initialProps: { key, seconds },
  })
  const set = (ids: string[] | null) => {
    readable = ids
  }
  const show = (ids: string[] | null) => {
    set(ids)
    view.result.current()
  }
  return { view, mark, show, set }
}

it('marks at once by default and never for Never', () => {
  const { view, mark, show } = setup(0)
  show(['a'])
  expect(mark).toHaveBeenCalledWith(['a'])

  view.rerender({ key: 'thread', seconds: -1 })
  show(['b'])
  act(() => jest.advanceTimersByTime(6000))
  expect(mark).toHaveBeenCalledTimes(1)
})

it('counts the delay from when each message becomes readable, not from opening', () => {
  const { mark, show } = setup(5)
  act(() => jest.advanceTimersByTime(10_000))
  show(['a'])
  expect(mark).not.toHaveBeenCalled()

  act(() => jest.advanceTimersByTime(3000))
  show(['a', 'b'])
  act(() => jest.advanceTimersByTime(2000))
  expect(mark).toHaveBeenCalledTimes(1)
  expect(mark).toHaveBeenLastCalledWith(['a'])

  act(() => jest.advanceTimersByTime(3000))
  expect(mark).toHaveBeenCalledTimes(2)
  expect(mark).toHaveBeenLastCalledWith(['b'])
})

it('starts over when a message stops being readable before its time is up', () => {
  const { mark, show } = setup(5)
  show(['a'])
  act(() => jest.advanceTimersByTime(4000))
  show([])
  act(() => jest.advanceTimersByTime(1000))
  show(['a'])
  act(() => jest.advanceTimersByTime(4999))
  expect(mark).not.toHaveBeenCalled()
  act(() => jest.advanceTimersByTime(1))
  expect(mark).toHaveBeenCalledWith(['a'])
})

it('cancels when the window loses focus', () => {
  const { mark, show } = setup(2)
  show(['a'])
  act(() => jest.advanceTimersByTime(1000))
  show(null)
  act(() => jest.advanceTimersByTime(1000))
  show(['a'])
  act(() => jest.advanceTimersByTime(1999))
  expect(mark).not.toHaveBeenCalled()
  act(() => jest.advanceTimersByTime(1))
  expect(mark).toHaveBeenCalledWith(['a'])
})

it('marks messages that became readable together in one batch', () => {
  const { mark, show } = setup(2)
  show(['a', 'b', 'c'])
  act(() => jest.advanceTimersByTime(2000))
  expect(mark).toHaveBeenCalledTimes(1)
  expect(mark).toHaveBeenCalledWith(['a', 'b', 'c'])
})

it('measures the view again when the time is up', () => {
  const { mark, show, set } = setup(2)
  show(['a', 'b'])
  set(['b'])
  act(() => jest.advanceTimersByTime(2000))
  expect(mark).toHaveBeenCalledTimes(1)
  expect(mark).toHaveBeenCalledWith(['b'])
})

it('cancels pending marks when switching, closing, or unmounting the conversation', () => {
  const { view, mark, show } = setup(1, 'first')
  show(['a'])
  act(() => jest.advanceTimersByTime(900))
  view.rerender({ key: 'second', seconds: 1 })
  act(() => jest.advanceTimersByTime(100))
  expect(mark).not.toHaveBeenCalled()

  show(['a'])
  view.rerender({ key: '', seconds: 1 })
  act(() => jest.advanceTimersByTime(1000))
  expect(mark).not.toHaveBeenCalled()

  view.rerender({ key: 'second', seconds: 1 })
  show(['a'])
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
