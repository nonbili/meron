import { afterEach, describe, expect, it } from 'bun:test'
import { cleanup, fireEvent, render } from '@testing-library/react'
// Initialize this side of the mail/compose cycle before the body pulls both
// modules in through its native/link helpers (see ConversationMessageList.test).
import '../../states/compose'
import type { Message } from '../../types'
import { MessageBubbleBody } from './MessageBubbleBody'
import { bodyContentKey } from './messageHelpers'
import { setQuoteUnfolded } from './quoteFold'
import { setSentCopyRenderKey } from '../../states/threadData'
import { messageMatchCount } from './threadSearchMatches'

function message(body: string): Message {
  return {
    id: 'message-1',
    account_id: 'account-1',
    folder_id: 'inbox',
    thread_id: 'thread-1',
    from_name: 'Sender',
    from_addr: 'sender@example.com',
    to: 'me@example.com',
    subject: 'Subject',
    preview: body,
    body,
    date: 0,
    unread: false,
    starred: false,
    has_attachments: false,
  }
}

function marks(body: string, query: string, activeSearchOffset = -1) {
  const { container } = render(
    <MessageBubbleBody
      message={message(body)}
      useHtmlBody={false}
      normalizedSearchQuery={query}
      activeSearchOffset={activeSearchOffset}
    />,
  )
  return container.querySelectorAll('mark')
}

afterEach(cleanup)

describe('MessageBubbleBody search highlighting', () => {
  // The counter promises a number of stops; each one has to be a mark the user
  // can actually be taken to, whatever the two sides think case folding means.
  it('marks exactly as many matches as the search bar counted', () => {
    for (const [body, query] of [
      ['kitchen sink, kitchen door', 'kitchen'],
      ['Kitchen kitchen KITCHEN', 'kitchen'],
      // "İ".toLowerCase() starts with "i", but /i/i does not match "İ".
      ['İstanbul', 'i'],
      // "ΟΣ" lowercases to a final sigma, which /σ/i matches and "σ" does not.
      ['ΟΣ', 'ος'],
      ['a **bold kitchen** and `code kitchen`', 'kitchen'],
    ] as const) {
      expect(marks(body, query).length).toBe(messageMatchCount(message(body), query, false))
      cleanup()
    }
  })

  it('gives the stronger highlight to the occurrence the search is parked on', () => {
    const found = marks('kitchen sink, kitchen door', 'kitchen', 1)
    expect(found.length).toBe(2)
    expect(found[0].getAttribute('data-search-active')).toBeNull()
    expect(found[1].getAttribute('data-search-active')).toBe('true')
  })
})

describe('MessageBubbleBody long body fold', () => {
  // happy-dom has no layout: give every element the height of a long mail.
  function renderWithContentHeight(height: number, activeSearchOffset = -1, body = 'A long mail') {
    const original = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'offsetHeight')
    Object.defineProperty(HTMLElement.prototype, 'offsetHeight', {
      configurable: true,
      get: () => height,
    })
    try {
      return render(
        <MessageBubbleBody
          message={{
            ...message(body),
            body_quote_start: body.indexOf('On Monday'),
            id: `long-${height}-${activeSearchOffset}-${body.length}`,
          }}
          useHtmlBody={false}
          normalizedSearchQuery=""
          activeSearchOffset={activeSearchOffset}
        />,
      )
    } finally {
      if (original) Object.defineProperty(HTMLElement.prototype, 'offsetHeight', original)
    }
  }

  it('folds a long body behind a button that unfolds it, and folds it again', () => {
    const { getByRole, queryByRole } = renderWithContentHeight(5000)
    const unfold = getByRole('button', { expanded: false })
    expect(unfold.textContent).toContain('more lines')

    fireEvent.click(unfold)
    expect(queryByRole('button', { expanded: false })).toBeNull()

    fireEvent.click(getByRole('button', { expanded: true }))
    expect(getByRole('button', { expanded: false })).toBeTruthy()
  })

  it('shows a short body whole', () => {
    const { queryByRole } = renderWithContentHeight(100)
    expect(queryByRole('button')).toBeNull()
  })

  it('unfolds with the quote the reader opens, so the quote shows at once', () => {
    const { getByRole, queryByRole } = renderWithContentHeight(
      5000,
      -1,
      'Sounds good.\n\nOn Monday, Jane wrote:\n> A long mail',
    )
    expect(getByRole('button', { name: /more lines/ })).toBeTruthy()

    fireEvent.click(getByRole('button', { name: 'Show quoted text' }))
    expect(queryByRole('button', { name: /more lines/ })).toBeNull()
    expect(getByRole('button', { name: 'Show less' })).toBeTruthy()

    // "Show less" undoes it: the quote closes with the body.
    fireEvent.click(getByRole('button', { name: 'Show less' }))
    expect(getByRole('button', { name: /more lines/ })).toBeTruthy()
    expect(getByRole('button', { name: 'Show quoted text' })).toBeTruthy()
  })

  it('leaves a quote open on "Show less" when it was open before the body unfolded', () => {
    // Opened earlier, as in the message's own tab.
    const body = 'Fine.\n\nOn Monday, Jane wrote:\n> Open already'
    setQuoteUnfolded(bodyContentKey(body), true)
    const { getByRole } = renderWithContentHeight(5000, -1, body)
    expect(getByRole('button', { name: 'Hide quoted text' })).toBeTruthy()

    fireEvent.click(getByRole('button', { name: /more lines/ }))
    fireEvent.click(getByRole('button', { name: 'Show less' }))
    expect(getByRole('button', { name: 'Hide quoted text' })).toBeTruthy()
  })

  it('leaves the chat bubble folded when the quote is opened in a full-height view', () => {
    const body = 'Fine.\n\nOn Tuesday, Jane wrote:\n> Opened in the traditional layout'
    const msg = { ...message(body), body_quote_start: body.indexOf('On Tuesday'), id: 'full-height-quote' }
    const full = render(
      <MessageBubbleBody
        message={msg}
        useHtmlBody={false}
        normalizedSearchQuery=""
        activeSearchOffset={-1}
        fullHeight
      />,
    )
    fireEvent.click(full.getByRole('button', { name: 'Show quoted text' }))
    full.unmount()

    const { getByRole } = tall(() =>
      render(<MessageBubbleBody message={msg} useHtmlBody={false} normalizedSearchQuery="" activeSearchOffset={-1} />),
    )
    expect(getByRole('button', { name: /more lines/ })).toBeTruthy()
    fireEvent.click(getByRole('button', { name: /more lines/ }))
    fireEvent.click(getByRole('button', { name: 'Show less' }))
    expect(getByRole('button', { name: 'Hide quoted text' })).toBeTruthy()
  })

  it('leaves the chat bubble folded when the search parks in a full-height view', () => {
    const msg = { ...message('A long mail'), id: 'full-height-search' }
    const full = render(
      <MessageBubbleBody
        message={msg}
        useHtmlBody={false}
        normalizedSearchQuery="mail"
        activeSearchOffset={0}
        fullHeight
      />,
    )
    full.unmount()

    const { getByRole } = tall(() =>
      render(<MessageBubbleBody message={msg} useHtmlBody={false} normalizedSearchQuery="" activeSearchOffset={-1} />),
    )
    expect(getByRole('button', { name: /more lines/ })).toBeTruthy()
  })

  it('unfolds while the search is parked on one of its matches', () => {
    const { queryByRole } = renderWithContentHeight(5000, 0)
    expect(queryByRole('button', { expanded: false })).toBeNull()
  })

  // A long mail as `id`, under the search parked on `offset` (-1: none),
  // every element as tall as a long mail.
  function longBody(id: string, offset: number) {
    return (
      <MessageBubbleBody
        message={{ ...message('A long mail'), id }}
        useHtmlBody={false}
        normalizedSearchQuery="mail"
        activeSearchOffset={offset}
      />
    )
  }
  function tall<T>(body: () => T): T {
    const original = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'offsetHeight')
    Object.defineProperty(HTMLElement.prototype, 'offsetHeight', { configurable: true, get: () => 5000 })
    try {
      return body()
    } finally {
      if (original) Object.defineProperty(HTMLElement.prototype, 'offsetHeight', original)
    }
  }

  it('stays unfolded when the search that opened it closes', () => {
    const { getByRole, queryByRole, rerender } = tall(() => render(longBody('search-closes', 0)))
    tall(() => rerender(longBody('search-closes', -1)))
    expect(queryByRole('button', { name: /more lines/ })).toBeNull()
    expect(getByRole('button', { name: 'Show less' })).toBeTruthy()
  })

  it('folds on "Show less" even while the search is parked in it, until the search moves on', () => {
    const { getByRole, queryByRole, rerender } = tall(() => render(longBody('search-folds', 0)))
    fireEvent.click(getByRole('button', { name: 'Show less' }))
    expect(getByRole('button', { name: /more lines/ })).toBeTruthy()

    tall(() => rerender(longBody('search-folds', 1)))
    expect(queryByRole('button', { name: /more lines/ })).toBeNull()
  })

  it('stays unfolded when the server copy of a sent reply takes its place', () => {
    const { getByRole, queryByRole, rerender } = tall(() => render(longBody('local-reply', -1)))
    fireEvent.click(getByRole('button', { name: /more lines/ }))
    setSentCopyRenderKey('thread-1', 'server-copy', 'local-reply')
    tall(() => rerender(longBody('server-copy', -1)))
    expect(queryByRole('button', { name: /more lines/ })).toBeNull()
    expect(getByRole('button', { name: 'Show less' })).toBeTruthy()
  })

  it('unfolds when something below the fold takes keyboard focus', () => {
    const { container, getByRole, queryByRole } = tall(() => render(longBody('focus-below', -1)))
    const link = document.createElement('a')
    link.href = 'https://example.com'
    link.getBoundingClientRect = () => ({ bottom: 2000 }) as DOMRect
    container.querySelector('.whitespace-pre-wrap')!.appendChild(link)
    fireEvent.focus(link)
    expect(queryByRole('button', { name: /more lines/ })).toBeNull()
    expect(getByRole('button', { name: 'Show less' })).toBeTruthy()
  })

  it('stays folded when something above the fold takes keyboard focus', () => {
    const { container, getByRole } = tall(() => render(longBody('focus-above', -1)))
    const link = document.createElement('a')
    link.href = 'https://example.com'
    link.getBoundingClientRect = () => ({ bottom: 20 }) as DOMRect
    container.querySelector('.whitespace-pre-wrap')!.appendChild(link)
    fireEvent.focus(link)
    expect(getByRole('button', { name: /more lines/ })).toBeTruthy()
  })

  it('stays folded when focus moves into a mail frame, whose bottom is the mail end', () => {
    const { container, getByRole } = tall(() => render(longBody('focus-frame', -1)))
    const frame = document.createElement('iframe')
    frame.getBoundingClientRect = () => ({ bottom: 5000 }) as DOMRect
    container.querySelector('.whitespace-pre-wrap')!.appendChild(frame)
    fireEvent.focus(frame)
    expect(getByRole('button', { name: /more lines/ })).toBeTruthy()
  })
})
