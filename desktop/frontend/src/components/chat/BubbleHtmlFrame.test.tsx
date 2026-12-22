import { ConversationViewContext } from './conversationView'
import { thread$ } from '../../states/thread'
import { afterEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import '../../states/compose'
import { settings$ } from '../../states/settings'
import type { BubbleView } from '../../mailFrame/protocol'
import { loadMailFrame, parseFrame } from '../../mailFrame/testing'
import { BubbleHtmlFrame } from './BubbleHtmlFrame'

const originalObserver = globalThis.IntersectionObserver

afterEach(() => {
  cleanup()
  globalThis.IntersectionObserver = originalObserver
})

it.each([false, true])('wraps a preformatted email and preserves a feed pre (article=%s)', async (article) => {
  globalThis.IntersectionObserver = undefined as unknown as typeof IntersectionObserver
  const html =
    '<body><style>body { font-family: monospace; }</style><div><pre>ご注文ありがとうございます。</pre></div></body>'
  const { container } = render(<BubbleHtmlFrame html={html} article={article} />)
  const frame = container.querySelector('iframe')!
  const doc = parseFrame(frame)
  loadMailFrame(frame, { doc })

  await waitFor(() => expect(frame.style.visibility).toBe('visible'))
  expect(doc.querySelector('pre')!.style.whiteSpace).toBe(article ? '' : 'pre-wrap')
})

it('shows a cached remount as soon as its document is themed', async () => {
  let visibility: (near: boolean) => void = () => {}
  globalThis.IntersectionObserver = class {
    constructor(callback: IntersectionObserverCallback) {
      visibility = (near) =>
        callback([{ isIntersecting: near } as IntersectionObserverEntry], this as unknown as IntersectionObserver)
    }
    observe() {}
    disconnect() {}
  } as unknown as typeof IntersectionObserver

  const { container } = render(<BubbleHtmlFrame html="<p>A remounted newsletter</p>" />)
  act(() => visibility(true))
  const first = container.querySelector('iframe')!
  const ready = (frame: HTMLIFrameElement) => loadMailFrame(frame)
  ready(first)
  await waitFor(() => expect(first.style.visibility).toBe('visible'))
  act(() => visibility(false))
  expect(container.querySelector('iframe')).toBeNull()
  act(() => visibility(true))
  const second = container.querySelector('iframe')!
  expect(second).not.toBe(first)
  expect(second.style.visibility).toBe('hidden')
  ready(second)
  expect(second.style.visibility).toBe('hidden')
  await waitFor(() => expect(second.style.visibility).toBe('visible'))
})

it('shows readable text even when the asynchronous theme walk throws', async () => {
  globalThis.IntersectionObserver = undefined as unknown as typeof IntersectionObserver
  const { container } = render(<BubbleHtmlFrame html="<p>A message with a styling failure</p>" />)
  const frame = container.querySelector('iframe')!
  const doc = parseFrame(frame)
  const setProperty = doc.documentElement.style.setProperty.bind(doc.documentElement.style)
  let failed = false
  doc.documentElement.style.setProperty = (name, value, priority) => {
    if (!failed && name.endsWith('-text')) {
      failed = true
      throw new Error('Computed theme failed')
    }
    setProperty(name, value, priority)
  }
  loadMailFrame(frame, { doc })
  await waitFor(() => expect(frame.style.visibility).toBe('visible'))
  expect(failed).toBe(true)
  expect(doc.documentElement.style.getPropertyValue('color-scheme')).not.toBe('')
})

it('preserves blocked remote and intrinsic-size-free SVG boxes while releasing missing local images', async () => {
  globalThis.IntersectionObserver = undefined as unknown as typeof IntersectionObserver
  const { container } = render(
    <BubbleHtmlFrame html='<img id="remote" src="https://example.com/photo.png" width="600" height="400"><img id="svg" src="vector.svg" width="600" height="400"><img id="local" src="cid-not-found.jfif" width="600" height="400">' />,
  )
  const frame = container.querySelector('iframe')!
  const doc = parseFrame(frame)
  for (const image of doc.querySelectorAll('img')) {
    Object.defineProperty(image, 'complete', { value: true })
    Object.defineProperty(image, 'naturalWidth', { value: 0 })
  }
  loadMailFrame(frame, { doc })
  await waitFor(() => expect(frame.style.visibility).toBe('visible'))
  const remote = doc.getElementById('remote')!
  const svg = doc.getElementById('svg')!
  const local = doc.getElementById('local')!
  fireEvent.error(remote)
  expect(remote.getAttribute('width')).toBe('600')
  expect(svg.getAttribute('width')).toBe('600')
  expect(local.hasAttribute('width')).toBe(false)
  fireEvent.error(svg)
  expect(svg.hasAttribute('width')).toBe(false)
  fireEvent.load(svg)
  expect(svg.getAttribute('width')).toBe('600')
})

it('hands the frame its own files only, and asks again for one that was missing', async () => {
  globalThis.IntersectionObserver = undefined as unknown as typeof IntersectionObserver
  const realFetch = globalThis.fetch
  const createObjectURL = URL.createObjectURL
  const asked: string[] = []
  let there = false
  globalThis.fetch = (async (url: string) => {
    asked.push(url)
    return there ? new Response('picture') : new Response('', { status: 404 })
  }) as typeof fetch
  URL.createObjectURL = () => 'blob:null/picture'
  try {
    // The second is another mail's: writing its address doesn't make it this one's.
    const html =
      '<img src="/media/a/1/photo.png" width="600" height="400"><img src="/media/b/2/other.png" width="600" height="400">'
    const attachments = [{ filename: 'photo.png', mime: 'image/png', size: 7, key: 'a/1/photo.png' }]
    const { container, rerender } = render(<BubbleHtmlFrame html={html} attachments={attachments} mediaMissing={1} />)
    const frame = container.querySelector('iframe')!
    const { doc, received, say } = loadMailFrame(frame)
    const image = doc.querySelector('img')!
    expect(image.hasAttribute('src')).toBe(false)
    // Missing for now: its place is given back.
    await waitFor(() => expect(image.hasAttribute('width')).toBe(false))
    expect(asked).toEqual(['/media/a/1/photo.png'])

    // Another mail's file, and the rest of the app, are not the frame's to ask for.
    const answers = () => received.flatMap((message) => (message.type === 'media' ? [message] : []))
    const before = answers().length
    for (const url of ['/media/b/2/other.png', '/api/info', '/media/../api/info', 'https://example.com/x.png'])
      act(() => say({ type: 'media', url }))
    await waitFor(() => expect(answers().length).toBe(before + 4))
    expect(answers().every((answer) => answer.blob === null)).toBe(true)
    expect(asked).toHaveLength(1)

    await waitFor(() => expect(frame.style.visibility).toBe('visible'))
    there = true
    rerender(<BubbleHtmlFrame html={html} attachments={attachments} mediaMissing={0} />)
    expect(container.querySelector('iframe')).toBe(frame)
    await waitFor(() => expect(image.getAttribute('src')).toBe('blob:null/picture'))
    expect(asked).toHaveLength(2)
  } finally {
    globalThis.fetch = realFetch
    URL.createObjectURL = createObjectURL
  }
})

it('keeps existing hidden frames and defers mounting new ones until activation', () => {
  let visibility: (near: boolean) => void = () => {}
  globalThis.IntersectionObserver = class {
    constructor(callback: IntersectionObserverCallback) {
      visibility = (near) =>
        callback([{ isIntersecting: near } as IntersectionObserverEntry], this as unknown as IntersectionObserver)
    }
    observe() {}
    disconnect() {}
  } as unknown as typeof IntersectionObserver
  const frame = (active: boolean) => (
    <ConversationViewContext value={{ state: thread$, active, scope: 'test' }}>
      <BubbleHtmlFrame html="<p>Keep only viewport frames</p>" />
    </ConversationViewContext>
  )
  const view = render(frame(false))
  act(() => visibility(true))
  expect(view.container.querySelector('iframe') === null).toBe(true)
  view.rerender(frame(true))
  act(() => visibility(true))
  const loaded = view.container.querySelector('iframe')
  expect(loaded !== null).toBe(true)
  view.rerender(frame(false))
  act(() => visibility(false))
  expect(view.container.querySelector('iframe') === loaded).toBe(true)
  view.rerender(frame(true))
  act(() => visibility(false))
  expect(view.container.querySelector('iframe') === null).toBe(true)
})

it('starts a new document when fitting or my signature changes', async () => {
  globalThis.IntersectionObserver = undefined as unknown as typeof IntersectionObserver
  const html = '<p>Hi</p><p>Ada</p>'
  const { container, rerender } = render(<BubbleHtmlFrame html={html} />)
  const shown = async () => {
    const frame = container.querySelector('iframe')!
    const { received } = loadMailFrame(frame)
    await waitFor(() => expect(frame.style.visibility).toBe('visible'))
    return { frame, view: received.find((message) => message.type === 'start')!.view as BubbleView }
  }
  const first = await shown()
  rerender(<BubbleHtmlFrame html={html} ownSignature="Ada" />)
  const second = await shown()
  expect(second.frame).not.toBe(first.frame)
  expect(second.view.ownSignature).toBe('Ada')
  const autoFit = settings$.autoFitMessages.peek()
  try {
    act(() => settings$.autoFitMessages.set(!autoFit))
    const third = await shown()
    expect(third.frame).not.toBe(second.frame)
    expect(third.view.autoFit).toBe(!autoFit)
  } finally {
    act(() => settings$.autoFitMessages.set(autoFit))
  }
})

it("keeps my signature from a message that doesn't have it", () => {
  globalThis.IntersectionObserver = undefined as unknown as typeof IntersectionObserver
  for (const [html, given] of [
    ['<p>Hi</p><p>Ada, new number</p>', 'Ada, new number'],
    ['<p>Hi</p><p>Ada</p>', ''],
  ]) {
    const { container } = render(<BubbleHtmlFrame html={html} ownSignature="Ada, new number" />)
    const { received } = loadMailFrame(container.querySelector('iframe')!)
    expect((received.find((message) => message.type === 'start')!.view as BubbleView).ownSignature).toBe(given)
    cleanup()
  }
})
