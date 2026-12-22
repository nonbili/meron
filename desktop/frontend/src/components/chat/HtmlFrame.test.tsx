import { afterEach, expect, it } from 'bun:test'
import { act, cleanup, render } from '@testing-library/react'
import { StrictMode, useLayoutEffect, type ComponentProps } from 'react'
import type { ReaderView } from '../../mailFrame/protocol'
import { loadMailFrame } from '../../mailFrame/testing'
import { setIdleShortcuts, setShortcutOverrides, setWindowShortcuts } from '../../lib/shortcuts'
import { DEFAULT_READER_THEME } from './frameTheme'
import { HtmlFrame } from './HtmlFrame'
import { fetchFrameMedia, mailFrameDocument } from './mailFrameDocument'

afterEach(() => {
  cleanup()
  setWindowShortcuts([], [])
  setIdleShortcuts([])
  setShortcutOverrides({})
})

const view = (): ReaderView => ({
  kind: 'reader',
  article: false,
  font: { family: null, zoom: 1 },
  theme: DEFAULT_READER_THEME,
  viewportHeight: 800,
})

function mount(html: string, props: Partial<ComponentProps<typeof HtmlFrame>> = {}) {
  const { container, rerender } = render(<HtmlFrame html={html} title="Message" view={view} {...props} />)
  const frame = container.querySelector('iframe')!
  return { frame, rerender, container, ...loadMailFrame(frame) }
}

const OWN_FILES = ['a/1.png', 'msg/0.png', 'acct/inbox/1/1.png'].map((key) => ({
  filename: 'a',
  mime: 'image/png',
  size: 1,
  key,
}))

const opening = (run: (opened: string[]) => void) => {
  const opened: string[] = []
  const runtime = (window as any).runtime
  ;(window as any).runtime = { BrowserOpenURL: (url: string) => opened.push(url) }
  try {
    run(opened)
  } finally {
    ;(window as any).runtime = runtime
  }
}

it('gives a mail an origin of its own, and no way to run scripts', () => {
  const { frame } = mount('<p>Message</p>')
  expect(frame.getAttribute('sandbox')).toBe('allow-scripts')
  const srcDoc = frame.getAttribute('srcdoc')!
  // Our script, then the policy that is the last to let one in, then the mail.
  const order = ['<!--meron-frame-', '<script src="/mail-frame.js"></script>', "script-src 'none'", '<p>Message</p>']
  const places = order.map((part) => srcDoc.indexOf(part))
  expect(places).not.toContain(-1)
  expect(places).toEqual([...places].sort((a, b) => a - b))
  expect(srcDoc.match(/<script/g)).toHaveLength(1)
})

it("lets the mail's own files in as blobs, where the core's policy names the app's origin", () => {
  const csp = "default-src 'none'; img-src 'self' data: https:; media-src 'self' data: blob:; font-src 'self' data:;"
  const { srcDoc } = mailFrameDocument(
    `<meta http-equiv="Content-Security-Policy" content="${csp}"><p>img-src 'self' is text here</p>`,
  )
  expect(srcDoc).toContain("img-src blob: data: https:; media-src blob: data: blob:; font-src 'self' data:;")
  expect(srcDoc).toContain("<p>img-src 'self' is text here</p>")
})

it("hands out a mail's own files by key, whoever wrote the address", async () => {
  const realFetch = globalThis.fetch
  globalThis.fetch = (async () => new Response('file')) as unknown as typeof fetch
  try {
    const file = { filename: 'a', mime: 'image/png', size: 1 }
    const attachments = [
      { ...file, key: 'a/INBOX/1/0 x.png' },
      { ...file, key: null, staged_key: 'staged/1.png', url: '/media/staged/1.png' },
      // A feed's own address for a picture is no claim on the app's files.
      { ...file, key: null, url: '/media/b/INBOX/2/0.png' },
      { ...file, key: null },
    ]
    const get = async (url: string) => !!(await fetchFrameMedia(attachments, url, new AbortController().signal))
    expect(await get('/media/a/INBOX/1/0%20x.png')).toBe(true)
    expect(await get('/media/staged/1.png')).toBe(true)
    for (const url of ['/media/b/INBOX/2/0.png', '/media/', '/media/a/INBOX/1/', '/media/%', '/api/info'])
      expect([url, await get(url)]).toEqual([url, false])
  } finally {
    globalThis.fetch = realFetch
  }
})

it('starts the view once per listener, also when StrictMode replays setup', () => {
  const reports: string[] = []
  const { container } = render(
    <StrictMode>
      <HtmlFrame html="<p>Hi</p>" title="Message" view={view} onReport={(report) => reports.push(report.type)} />
    </StrictMode>,
  )
  const { received } = loadMailFrame(container.querySelector('iframe')!)
  expect(received.filter((message) => message.type === 'start')).toHaveLength(1)
  expect(reports).toContain('ready')
})

it('starts again a frame that was there before its listener', () => {
  // The next listener's frame is one that has spoken already, as when effects
  // are replayed after the document was parsed.
  const reports: string[] = []
  let running: ReturnType<typeof loadMailFrame> | undefined
  const Load = () => {
    // Runs between HtmlFrame's first setup and its replay.
    useLayoutEffect(() => {
      running ??= loadMailFrame(document.querySelector('iframe')!)
    }, [])
    return null
  }
  render(
    <StrictMode>
      <HtmlFrame html="<p>Hi</p>" title="Message" view={view} onReport={(report) => reports.push(report.type)} />
      <Load />
    </StrictMode>,
  )
  expect(running!.received.map((message) => message.type)).toContain('hello')
  expect(running!.received.filter((message) => message.type === 'start')).toHaveLength(2)
  expect(reports).toContain('ready')
})

it('listens to its own frame only, and to the document in it now', () => {
  const heights: number[] = []
  const props = { onReport: (report: any) => report.type === 'height' && heights.push(report.height) }
  const { frame, say, rerender } = mount('<p>One</p>', props)
  heights.length = 0
  act(() => say({ type: 'height', height: 50 }, window))
  expect(heights).toEqual([])
  act(() => say({ type: 'height', height: 60 }))
  expect(heights).toEqual([60])
  rerender(<HtmlFrame html="<p>Two</p>" title="Message" view={view} {...props} />)
  act(() => say({ type: 'height', height: 70 }))
  expect(heights).toEqual([60])
  expect(frame.isConnected).toBe(true)
})

it('does what only a reader does just after the reader acted', () => {
  const { frame, say } = mount('<p>Hi</p>')
  frame.tabIndex = 0
  frame.focus()
  const heard: string[] = []
  const listen = (event: Event) => heard.push((event as CustomEvent).detail.key)
  window.addEventListener('meron.frameKeyDown', listen)
  const activation = { isActive: false, hasBeenActive: true }
  Object.defineProperty(navigator, 'userActivation', { configurable: true, value: activation })
  try {
    opening((opened) => {
      const pretend = () =>
        act(() => {
          say({ type: 'open', url: 'https://example.com/' })
          say({ type: 'key', chord: { key: '#', shift: true }, repeat: false })
        })
      pretend()
      expect([opened, heard]).toEqual([[], []])
      // Browsers don't count Esc as the reader acting.
      act(() => say({ type: 'key', chord: { key: 'Escape' }, repeat: false }))
      expect(heard).toEqual(['Escape'])
      activation.isActive = true
      pretend()
      expect([opened, heard]).toEqual([['https://example.com/'], ['Escape', '#']])
    })
  } finally {
    delete (navigator as any).userActivation
    window.removeEventListener('meron.frameKeyDown', listen)
  }
})

it("opens the gallery and the picture menu on the mail's own files only", () => {
  const opened: { src: string }[][] = []
  const indexes: number[] = []
  const { frame, say } = mount('<p>Hi</p>', {
    forwardContextMenu: true,
    attachments: OWN_FILES,
    onOpenImage: (images, index) => {
      opened.push(images)
      indexes.push(index)
    },
  })
  const menus: unknown[] = []
  frame.addEventListener('contextmenu', (event) => menus.push((event as any).meronImageKey))
  const own = { src: '/media/a/1.png', filename: 'a' }
  act(() => {
    say({ type: 'images', images: [{ src: '/media/b/2.png', filename: 'b' }, own], index: 1 })
    say({ type: 'images', images: [{ src: '/media/b/2.png', filename: 'b' }], index: 0 })
    for (const image of [own.src, '/media/b/2.png']) say({ type: 'contextMenu', x: 1, y: 1, image })
    // Past what one gallery holds, still the picture clicked.
    say({ type: 'images', images: Array.from({ length: 1500 }, (_, i) => ({ ...own, filename: `${i}` })), index: 1200 })
  })
  expect(opened[0]).toEqual([own])
  expect(opened).toHaveLength(2)
  expect((opened[1][indexes[1]] as { filename?: string }).filename).toBe('1200')
  expect(menus).toEqual(['a/1.png', undefined])
})

it('takes nothing on trust from a frame', () => {
  const reports: unknown[] = []
  const opened: unknown[] = []
  const hovered: unknown[] = []
  const { say } = mount('<p>Hi</p>', {
    attachments: OWN_FILES,
    onReport: (report) => reports.push(report),
    onOpenImage: (images, index) => opened.push([images, index]),
    onLinkHover: (url) => hovered.push(url),
  })
  reports.length = 0
  opening((external) => {
    act(() => {
      for (const message of [
        null,
        'text',
        { type: 'height', height: Infinity },
        { type: 'height', height: '100' },
        { type: 'naturalWidth', width: -1 },
        { type: 'reveal', top: 0 },
        { type: 'media', url: 5 },
        { type: 'open', url: 'javascript:alert(1)' },
        { type: 'open', url: 'file:///etc/passwd' },
        { type: 'open', url: '/sign-out' },
        { type: 'key', chord: null },
        { type: 'press', x: 'a', y: 1 },
        { type: 'images', images: [{ src: 'https://example.com/a.png' }, { src: 'javascript:1' }, null], index: 0 },
        { type: 'unheard-of' },
      ])
        say(message)
      say({ type: 'linkHover', url: 'javascript:alert(1)' })
      say({ type: 'height', height: 1e12 })
      say({ type: 'images', images: [{ src: '/media/a/1.png', filename: 'a' }], index: 7 })
    })
    expect(external).toEqual([])
  })
  expect(reports).toEqual([{ type: 'height', height: 1_000_000 }])
  expect(hovered).toEqual([null])
  // A remote picture is not one a message with remote content blocked can show.
  expect(opened).toEqual([[[{ src: '/media/a/1.png', filename: 'a' }], 0]])
})

it("forwards cached and remote pictures to the app's image context menu", () => {
  const { frame, doc } = mount(
    '<p>Message</p><img id="cached" src="/media/msg/0.png"><img id="remote" src="https://example.com/a.png"><img id="data" src="data:image/gif;base64,AA">',
    { forwardContextMenu: 'except-images', allowRemoteImages: true, attachments: OWN_FILES },
  )
  const seen: unknown[] = []
  frame.addEventListener('contextmenu', (event) => seen.push([(event as any).meronImageKey, (event as any).meronImage]))
  const click = (id: string) => {
    const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true })
    doc.getElementById(id)!.dispatchEvent(event)
    return event.defaultPrevented
  }
  expect(click('cached')).toBe(true)
  expect(click('remote')).toBe(true)
  // Nothing the app can do with it: the browser's own menu.
  expect(click('data')).toBe(false)
  expect(seen).toEqual([
    ['msg/0.png', { key: 'msg/0.png', filename: '0.png' }],
    [null, { key: null, url: 'https://example.com/a.png', filename: 'a.png' }],
  ])
})

it('re-fires a press inside the message on the frame, so popups outside it close', () => {
  const { frame, doc } = mount('<p id="text">Message</p>')
  frame.getBoundingClientRect = () => ({ left: 100, top: 50, width: 300, height: 200 }) as DOMRect
  const seen: string[] = []
  const onDown = (event: Event) => {
    if (event.target !== frame) return
    const { clientX, clientY } = event as MouseEvent
    seen.push(`${event.type}@${clientX},${clientY}`)
  }
  window.addEventListener('pointerdown', onDown, true)
  window.addEventListener('mousedown', onDown, true)
  try {
    doc.getElementById('text')!.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true, clientX: 5, clientY: 7 }))
  } finally {
    window.removeEventListener('pointerdown', onDown, true)
    window.removeEventListener('mousedown', onDown, true)
  }
  expect(seen).toEqual(['pointerdown@105,57', 'mousedown@105,57'])
})

it('never lets a message link navigate its frame', () => {
  opening((opened) => {
    const images: unknown[] = []
    const { doc } = mount(
      `<a id="media" href="/media/acct/inbox/1/0.html">open</a>
       <a id="sibling" href="0.html">open</a>
       <map><area id="area" href="/media/acct/inbox/1/0.html"></map>
       <a href="https://example.com/y"><img id="image" src="/media/acct/inbox/1/1.png" alt="Chart"></a>
       <a href="https://example.com/z"><img id="blocked" src="https://example.com/z.png"></a>
       <a id="fragment" href="#top">top</a>
       <a id="external" href="https://example.com/x">site</a>`,
      { attachments: OWN_FILES, onOpenImage: (...args) => images.push(args) },
    )
    const click = (id: string, type = 'click', button = 0) => {
      const event = new MouseEvent(type, { bubbles: true, cancelable: true, button })
      doc.getElementById(id)!.dispatchEvent(event)
      return event.defaultPrevented
    }
    expect(click('media')).toBe(true)
    expect(click('media', 'auxclick', 1)).toBe(true)
    expect(click('sibling')).toBe(true)
    expect(click('area')).toBe(true)
    expect(click('image')).toBe(true)
    expect(images).toEqual([[[{ src: '/media/acct/inbox/1/1.png', filename: 'Chart' }], 0]])
    expect(click('fragment')).toBe(false)
    expect(click('external')).toBe(true)
    // A blocked picture has nothing to show: its link is followed.
    expect(click('blocked')).toBe(true)
    expect(opened).toEqual(['https://example.com/x', 'https://example.com/z'])
  })
})

it('sends the link along with the text macOS selects when it is right-clicked', () => {
  const html = '<p id="text">Read <a id="link" href="https://example.com/x">the post</a></p>'
  for (const selectionMenu of [true, false]) {
    const { frame, doc } = mount(html, { forwardContextMenu: true, selectionMenu })
    Object.defineProperty(doc, 'getSelection', { value: () => ({ toString: () => 'the post' }) })
    const seen: unknown[] = []
    frame.addEventListener('contextmenu', (event) => {
      const { meronLinkUrl, meronSelection } = event as any
      seen.push([meronLinkUrl, meronSelection])
    })
    const prevented = ['link', 'text'].map((id) => {
      const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true })
      doc.getElementById(id)!.dispatchEvent(event)
      return event.defaultPrevented
    })
    // With no menu of the app's for it, selected text keeps the browser's.
    expect(prevented).toEqual([selectionMenu, selectionMenu])
    expect(seen).toEqual(
      selectionMenu
        ? [
            ['https://example.com/x', 'the post'],
            [undefined, 'the post'],
          ]
        : [],
    )
    cleanup()
  }
})

it("keeps the app's keys from the browser, and leaves it the others", () => {
  const { frame, doc, say, received } = mount(
    '<p id="text">Hi</p><input id="field"><a id="link" href="https://example.com">x</a>',
  )
  const heard: string[] = []
  const listen = (event: Event) => heard.push((event as CustomEvent).detail.key)
  window.addEventListener('meron.frameKeyDown', listen)
  const press = (key: string, init: KeyboardEventInit = {}, id = 'text') => {
    const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init })
    doc.getElementById(id)!.dispatchEvent(event)
    return event.defaultPrevented
  }
  try {
    // Not pressed in the frame: the focus is elsewhere.
    act(() => say({ type: 'key', chord: { key: 'Delete' }, repeat: false }))
    expect(heard).toEqual([])
    frame.tabIndex = 0
    frame.focus()
    expect(press('f', { ctrlKey: true })).toBe(true)
    expect(press('ArrowDown')).toBe(true)
    expect(press('Escape')).toBe(true)
    expect(press('r')).toBe(true)
    // Copying and selecting all stay the browser's.
    expect(press('c', { ctrlKey: true })).toBe(false)
    expect(press('a', { ctrlKey: true })).toBe(false)
    expect(heard).toEqual(['f', 'ArrowDown', 'Escape', 'r', 'c', 'a'])
    heard.length = 0
    expect(press('z')).toBe(false)
    expect(press('r', {}, 'field')).toBe(false)
    expect(press(' ', {}, 'link')).toBe(false)
    expect(heard).toEqual([])
    // Closing a tab is the browser's key while there is none.
    expect(press('w', { ctrlKey: true })).toBe(true)
    act(() => setIdleShortcuts(['tab.close']))
    // Told so: the real frame has a copy of its own, unlike this one.
    expect(received.at(-1)).toEqual({ type: 'shortcuts', shortcuts: { overrides: {}, idle: ['tab.close'] } })
    expect(press('w', { ctrlKey: true })).toBe(false)
    // A window that pages nothing leaves scrolling to the browser.
    act(() => setWindowShortcuts([], ['tab.close']))
    expect([' ', 'ArrowDown', 'j', 'PageDown'].map((key) => press(key))).toEqual([false, false, false, false])
    expect(press('w', { ctrlKey: true })).toBe(true)
    // It closes on that key wherever closing a tab was moved to.
    act(() => setShortcutOverrides({ 'tab.close': { mod: true, key: 'g' } }))
    expect(press('w', { ctrlKey: true })).toBe(true)
    expect(press('g', { ctrlKey: true })).toBe(false)
    act(() => setShortcutOverrides({ 'tab.close': { mod: true, key: 'g' }, 'palette.open': { mod: true, key: 'w' } }))
    expect(press('w', { ctrlKey: true })).toBe(true)
  } finally {
    window.removeEventListener('meron.frameKeyDown', listen)
  }
})
