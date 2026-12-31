import { testAccount } from '../../test/account'
import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import { accounts$ } from '../../states/accounts'
import { mail$ } from '../../states/mail'
import { settings$ } from '../../states/settings'
import { ui$ } from '../../states/ui'
import type { Message } from '../../types'
import { MessageBubble } from './MessageBubble'
import { MessageRow } from './MessageRow'

const sent: Message = {
  id: 'sent',
  account_id: 'acc-1',
  folder_id: 'Sent',
  thread_id: 'thread-1',
  from_name: 'Me',
  from_addr: 'me@example.com',
  to: 'Jacob <jacob@example.com>',
  subject: 'Subject',
  preview: 'Body',
  body: 'Body',
  date: 0,
  outgoing: true,
  unread: false,
  starred: false,
  has_attachments: false,
}

function openDetails(message: Message) {
  const view = render(<MessageBubble message={message} galleryOffset={0} />)
  fireEvent.click(view.getByTitle('Show details'))
  return view.getByText('From:').parentElement?.parentElement
}

describe('MessageBubble details', () => {
  beforeEach(() => {
    accounts$.set([
      testAccount({
        id: 'acc-1',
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
  })

  afterEach(() => {
    cleanup()
    accounts$.set([])
    mail$.threads.set([])
    ui$.selectedThread.set('')
  })

  it('keeps an outgoing details popup at its own width when the bubble is plain text', () => {
    // A plain-text bubble shrinks to its content, so clamping to it would
    // squeeze the addresses down to a couple of characters per line.
    expect(openDetails(sent)?.classList.contains('max-w-full')).toBe(false)
  })

  it.each([
    ['bubble', <MessageBubble message={sent} galleryOffset={0} />],
    ['row', <MessageRow message={sent} galleryOffset={0} expanded onToggleExpanded={() => {}} />],
  ])("keeps a %s's details open while its address menu is used", (_, shown) => {
    const view = render(shown)
    fireEvent.click(view.getByTitle('Show details'))
    fireEvent.contextMenu(view.getByTitle('Copy email address Jacob <jacob@example.com>'))
    const item = view.getByText('Copy name and email')
    expect(document.activeElement?.textContent).toBe('Copy email address')
    fireEvent.pointerDown(item)
    expect(view.queryByText('Copy name and email')).toBeTruthy()
    fireEvent.click(item)
    expect(view.queryByText('Copy name and email')).toBeNull()
    expect(view.getByText('From:')).toBeTruthy()

    // By the keyboard, and dismissed by a click beside it.
    const pill = view.getByTitle('Copy email address Jacob <jacob@example.com>')
    expect(document.activeElement).toBe(pill)
    fireEvent.keyDown(pill, { key: 'ArrowDown' })
    expect(document.activeElement?.textContent).toBe('Copy email address')
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' })
    expect(document.activeElement?.textContent).toBe('Copy name and email')
    fireEvent.keyDown(document.activeElement!, { key: 'Tab' })
    expect(view.queryByText('Copy name and email')).toBeNull()
    expect(document.activeElement).toBe(pill)

    fireEvent.keyDown(pill, { key: 'ArrowDown' })
    const backdrop = document.querySelector('.address-menu-backdrop')!
    fireEvent.pointerDown(backdrop)
    fireEvent.click(backdrop)
    expect(view.queryByText('Copy name and email')).toBeNull()
    expect(view.getByText('From:')).toBeTruthy()
  })

  it('constrains an outgoing details popup to an html bubble, which is a fixed share of the pane', () => {
    mail$.threads.set([sent])
    ui$.selectedThread.set('thread-1')

    expect(openDetails({ ...sent, body_html: '<p>Body</p>' })?.classList.contains('max-w-full')).toBe(true)
  })
})

describe('forwarded mark', () => {
  afterEach(cleanup)

  it.each([
    ['bubble', (message: Message) => <MessageBubble message={message} galleryOffset={0} />],
    [
      'expanded row',
      (message: Message) => <MessageRow message={message} galleryOffset={0} expanded onToggleExpanded={() => {}} />,
    ],
    [
      'collapsed row',
      (message: Message) => (
        <MessageRow message={message} galleryOffset={0} expanded={false} onToggleExpanded={() => {}} />
      ),
    ],
  ])('shows on a forwarded message only, in a %s', (_layout, show) => {
    const view = render(show(sent))
    expect(view.queryByRole('img', { name: 'Forwarded' })).toBeNull()
    view.rerender(show({ ...sent, forwarded: true }))
    expect(view.getByRole('img', { name: 'Forwarded' })).toBeTruthy()
  })
})

describe('MessageBubble long messages', () => {
  afterEach(() => {
    cleanup()
    settings$.chatFullMessages.set(false)
    settings$.chatScrollLongMessages.set(false)
  })

  // happy-dom has no layout: give every element the height of a long mail.
  function bodyBox() {
    const original = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'offsetHeight')
    Object.defineProperty(HTMLElement.prototype, 'offsetHeight', {
      configurable: true,
      get: () => 5000,
    })
    try {
      const view = render(<MessageBubble message={sent} galleryOffset={0} />)
      return view.getByText('Body').closest('[style]') as HTMLElement | null
    } finally {
      if (original) Object.defineProperty(HTMLElement.prototype, 'offsetHeight', original)
    }
  }

  it("folds a long body to the bubble's cap by default", () => {
    expect(bodyBox()?.style.maxHeight).toBe('360px')
  })

  it('shows the body in full when full message content is on', () => {
    settings$.chatFullMessages.set(true)
    expect(bodyBox()?.style.maxHeight ?? '').toBe('')
  })

  it('scrolls a long body inside the capped box, without folding it, when chosen', () => {
    settings$.chatScrollLongMessages.set(true)
    const box = bodyBox()
    expect(box?.style.maxHeight).toBe('360px')
    expect(box?.classList.contains('overflow-y-auto')).toBe(true)
    expect(document.body.textContent).not.toContain('more lines')
  })

  it('fades the bottom of a scrolling body while there is more below, and not at its end', () => {
    settings$.chatScrollLongMessages.set(true)
    const proto = HTMLElement.prototype
    const saved = (['scrollHeight', 'clientHeight'] as const).map(
      (key) => [key, Object.getOwnPropertyDescriptor(proto, key)] as const,
    )
    Object.defineProperty(proto, 'scrollHeight', { configurable: true, get: () => 5000 })
    Object.defineProperty(proto, 'clientHeight', { configurable: true, get: () => 360 })
    try {
      const box = bodyBox()!
      expect(box.style.maskImage).toContain('linear-gradient')

      box.scrollTop = 5000 - 360
      fireEvent.scroll(box)
      expect(box.style.maskImage).toBe('')
    } finally {
      for (const [key, descriptor] of saved) {
        if (descriptor) Object.defineProperty(proto, key, descriptor)
        else delete (proto as unknown as Record<string, unknown>)[key]
      }
    }
  })

  it('shows the body in full over scrolling inside', () => {
    settings$.chatScrollLongMessages.set(true)
    settings$.chatFullMessages.set(true)
    expect(bodyBox()?.style.maxHeight ?? '').toBe('')
  })

  describe('double-click on the header', () => {
    const proto = HTMLElement.prototype
    const keys = ['offsetHeight', 'scrollHeight', 'clientHeight'] as const
    let saved: (readonly [string, PropertyDescriptor | undefined])[] = []
    // Every element as tall as a long mail, a scrolling box capped below it.
    beforeEach(() => {
      saved = keys.map((key) => [key, Object.getOwnPropertyDescriptor(proto, key)] as const)
      Object.defineProperty(proto, 'offsetHeight', { configurable: true, get: () => 5000 })
      Object.defineProperty(proto, 'scrollHeight', { configurable: true, get: () => 5000 })
      Object.defineProperty(proto, 'clientHeight', { configurable: true, get: () => 360 })
    })
    afterEach(() => {
      for (const [key, descriptor] of saved) {
        if (descriptor) Object.defineProperty(proto, key, descriptor)
        else delete (proto as unknown as Record<string, unknown>)[key]
      }
    })

    function renderBubble(id: string) {
      const view = render(<MessageBubble message={{ ...sent, id }} galleryOffset={0} />)
      const header = view.getByText('to Jacob').closest('.justify-between') as HTMLElement
      const box = () => view.getByText('Body').closest('.relative') as HTMLElement
      return { view, header, box }
    }

    it('opens a folded body, and folds it again', () => {
      const { view, header, box } = renderBubble('dbl-fold')
      expect(box().style.maxHeight).toBe('360px')
      fireEvent.doubleClick(header)
      expect(box().style.maxHeight).toBe('')
      expect(view.getByText('Show less')).toBeTruthy()
      fireEvent.doubleClick(header)
      expect(box().style.maxHeight).toBe('360px')
      expect(view.queryByText('Show less')).toBeNull()
    })

    it('shows a scrolling body whole, and caps it again', () => {
      settings$.chatScrollLongMessages.set(true)
      const { header, box } = renderBubble('dbl-scroll')
      expect(box().style.maxHeight).toBe('360px')
      fireEvent.doubleClick(header)
      expect(box().style.maxHeight).toBe('')
      expect(box().classList.contains('overflow-y-auto')).toBe(false)
      fireEvent.doubleClick(header)
      expect(box().style.maxHeight).toBe('360px')
      expect(box().classList.contains('overflow-y-auto')).toBe(true)
    })

    it('caps a body to scroll inside even when it was opened while folding, and the other way around', () => {
      const { view, header, box } = renderBubble('dbl-switch')
      fireEvent.click(view.getByText(/more lines/))
      expect(box().style.maxHeight).toBe('')
      act(() => settings$.chatScrollLongMessages.set(true))
      expect(box().style.maxHeight).toBe('360px')
      fireEvent.doubleClick(header)
      expect(box().style.maxHeight).toBe('')
      act(() => settings$.chatScrollLongMessages.set(false))
      fireEvent.click(view.getByText('Show less'))
      act(() => settings$.chatScrollLongMessages.set(true))
      expect(box().style.maxHeight).toBe('')
      act(() => settings$.chatScrollLongMessages.set(false))
      expect(box().style.maxHeight).toBe('360px')
    })

    it('folds a full body behind its "more lines" button, which shows it whole again', () => {
      settings$.chatFullMessages.set(true)
      const { view, header, box } = renderBubble('dbl-full')
      expect(box().style.maxHeight).toBe('')
      fireEvent.doubleClick(header)
      expect(box().style.maxHeight).toBe('360px')
      fireEvent.click(view.getByText(/more lines/))
      expect(box().style.maxHeight).toBe('')
      expect(view.queryByText('Show less')).toBeNull()
      fireEvent.doubleClick(header)
      expect(box().style.maxHeight).toBe('360px')
      fireEvent.doubleClick(header)
      expect(box().style.maxHeight).toBe('')
    })

    // happy-dom lays nothing out: the header's box ends at the top, y = 0.
    it("counts the bubble's padding beside and above the header as the header", () => {
      const { header, box } = renderBubble('dbl-padding')
      const bubble = header.parentElement!
      fireEvent.doubleClick(bubble, { clientY: -1 })
      expect(box().style.maxHeight).toBe('')
      fireEvent.doubleClick(bubble, { clientY: 10 })
      expect(box().style.maxHeight).toBe('')
    })

    it('leaves the body alone on a double-click on a header control', () => {
      const { view, box } = renderBubble('dbl-control')
      fireEvent.doubleClick(view.getByTitle('Show details'))
      expect(box().style.maxHeight).toBe('360px')
    })

    it('keeps a full body whole in the traditional layout after folding it in chat', () => {
      settings$.chatFullMessages.set(true)
      const { header } = renderBubble('dbl-row')
      fireEvent.doubleClick(header)
      cleanup()
      const row = render(
        <MessageRow message={{ ...sent, id: 'dbl-row' }} galleryOffset={0} expanded onToggleExpanded={() => {}} />,
      )
      expect(row.queryByText(/more lines/)).toBeNull()
    })
  })
})
