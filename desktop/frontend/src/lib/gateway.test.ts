import { afterEach, beforeEach, expect, it, spyOn } from 'bun:test'
import { GatewayError, installGatewayRuntime, servedByGateway } from './gateway'

type Sent = { url: string; init: RequestInit }
const sent: Sent[] = []
let reply: { status: number; body: unknown }
const realFetch = globalThis.fetch

class FakeEventSource {
  static last: FakeEventSource
  onmessage: ((message: { data: string }) => void) | null = null
  constructor(readonly url: string) {
    FakeEventSource.last = this
  }
}

beforeEach(() => {
  sent.length = 0
  reply = { status: 200, body: { result: { ok: true } } }
  globalThis.fetch = (async (url: string, init: RequestInit) => {
    sent.push({ url, init })
    return new Response(JSON.stringify(reply.body), { status: reply.status })
  }) as typeof fetch
  ;(globalThis as any).EventSource = FakeEventSource
})

afterEach(() => {
  globalThis.fetch = realFetch
  document.head.innerHTML = ''
})

it('knows the page by the meta tag the gateway adds', () => {
  expect(servedByGateway()).toBe(false)
  document.head.innerHTML = '<meta name="meron-gateway" content="1">'
  expect(servedByGateway()).toBe(true)
})

it('posts commands with the header that marks them as the page’s own', async () => {
  installGatewayRuntime()
  const result = await (window as any).go.main.App.Invoke('account.list', { a: 1 })
  expect(result).toEqual({ ok: true })
  expect(sent[0].url).toBe('/api/call')
  expect((sent[0].init.headers as Record<string, string>)['X-Meron-Request']).toBe('1')
  expect(JSON.parse(sent[0].init.body as string)).toEqual({ method: 'account.list', params: { a: 1 } })
})

it('turns a refusal into an error carrying the gateway’s message', async () => {
  installGatewayRuntime()
  reply = { status: 403, body: { error: 'not available' } }
  const error = await (window as any).go.main.App.Invoke('account.remove', {}).catch((e: unknown) => e)
  expect(error).toBeInstanceOf(GatewayError)
  expect((error as GatewayError).message).toBe('not available')
  expect((error as GatewayError).status).toBe(403)
})

it('hands each event to the listeners of its name until they unsubscribe', () => {
  installGatewayRuntime()
  const got: unknown[] = []
  const off = (window as any).runtime.EventsOn('mail.synced', (detail: unknown) => got.push(detail))
  ;(window as any).runtime.EventsOn('other', () => got.push('wrong'))
  const source = FakeEventSource.last
  expect(source.url).toBe('/api/events')
  source.onmessage!({ data: JSON.stringify({ event: 'mail.synced', detail: { account: 'mail' } }) })
  off()
  source.onmessage!({ data: JSON.stringify({ event: 'mail.synced', detail: { account: 'again' } }) })
  expect(got).toEqual([{ account: 'mail' }])
})

it('keeps what one user left in the browser from the next', async () => {
  const { claimStorageForGatewayUser } = await import('./gatewayUser')
  localStorage.clear()
  document.head.innerHTML = '<meta name="meron-gateway" content="u1">'
  claimStorageForGatewayUser()
  localStorage.setItem('meron.tabs', 'u1 mail')
  claimStorageForGatewayUser()
  expect(localStorage.getItem('meron.tabs')).toBe('u1 mail')
  document.head.innerHTML = '<meta name="meron-gateway" content="u2">'
  claimStorageForGatewayUser()
  expect(localStorage.getItem('meron.tabs')).toBeNull()
  expect(localStorage.getItem('meron.gatewayUser')).toBe('u2')
})

it('downloads an attachment from the gateway instead of asking it to save one', async () => {
  installGatewayRuntime()
  const clicked: { href: string; download: string }[] = []
  const realClick = HTMLAnchorElement.prototype.click
  HTMLAnchorElement.prototype.click = function (this: HTMLAnchorElement) {
    clicked.push({ href: this.getAttribute('href') ?? '', download: this.download })
  }
  try {
    const invoke = (window as any).go.main.App.Invoke
    expect(await invoke('mail.saveAttachment', { key: 'acc/1.pdf', filename: 'plan & notes.pdf' })).toEqual({
      saved: false,
    })
    expect(await invoke('mail.openAttachment', { key: 'acc/1.pdf', filename: 'plan.pdf' })).toEqual({ opened: false })
  } finally {
    HTMLAnchorElement.prototype.click = realClick
  }
  expect(sent).toHaveLength(0)
  expect(clicked).toEqual([{ href: '/media/acc/1.pdf?download=plan%20%26%20notes.pdf', download: 'plan & notes.pdf' }])
})

it('answers what only the desktop app could, without asking the gateway', async () => {
  installGatewayRuntime()
  const invoke = (window as any).go.main.App.Invoke
  expect(await invoke('window.ready', {})).toEqual({ ok: true })
  expect(await invoke('threadWindow.sessions', {})).toEqual([])
  expect(await invoke('composer.getDraft', {})).toBeNull()
  expect(sent).toHaveLength(0)
})

it('downloads and uploads a feed account’s OPML through the browser', async () => {
  installGatewayRuntime()
  const invoke = (window as any).go.main.App.Invoke
  const downloads: string[] = []
  const chosen = new File(['<opml version="2.0"/>'], 'feeds.opml')
  const anchor = spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (this: HTMLAnchorElement) {
    downloads.push(this.download)
  })
  const input = spyOn(HTMLInputElement.prototype, 'click').mockImplementation(function (this: HTMLInputElement) {
    Object.defineProperty(this, 'files', { value: [chosen] })
    this.dispatchEvent(new Event('change'))
  })
  try {
    reply = { status: 200, body: { result: { opml: '<opml/>' } } }
    expect(await invoke('rss.exportOpml', { account: 'rss-1' })).toEqual({ saved: false })
    expect(downloads).toEqual(['meron-feeds.opml'])
    reply = { status: 200, body: { result: { imported: 2 } } }
    expect(await invoke('rss.importOpml', { account: 'rss-1' })).toEqual({ imported: 2 })
    expect(JSON.parse(sent[1].init.body as string)).toEqual({
      method: 'rss.importOpml',
      params: { account: 'rss-1', opml: '<opml version="2.0"/>' },
    })
  } finally {
    anchor.mockRestore()
    input.mockRestore()
  }
})
