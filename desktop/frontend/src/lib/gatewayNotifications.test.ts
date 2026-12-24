import { afterEach, expect, it } from 'bun:test'
import { consumePendingClick, gatewayPushWanted } from './gatewayNotifications'

afterEach(() => {
  document.head.querySelector('meta[name="meron-gateway"]')?.remove()
  localStorage.clear()
  history.replaceState(null, '', '/')
})

function signedInAs(user: string) {
  document.head.querySelector('meta[name="meron-gateway"]')?.remove()
  const meta = document.createElement('meta')
  meta.name = 'meron-gateway'
  meta.content = user
  document.head.appendChild(meta)
}

it('opens the thread of a notification clicked while no page was open, once', () => {
  signedInAs('user-a')
  const thread = 'mail#INBOX#t.YWJj'
  history.replaceState(null, '', `/#${new URLSearchParams({ 'meron-thread': thread, 'meron-user': 'user-a' })}`)
  expect(consumePendingClick()).toEqual([{ threadId: thread }])
  expect(window.location.hash).toBe('')
  expect(consumePendingClick()).toEqual([])
})

it("doesn't open another user's thread", () => {
  signedInAs('user-b')
  history.replaceState(
    null,
    '',
    `/#${new URLSearchParams({ 'meron-thread': 'mail#INBOX#t.YWJj', 'meron-user': 'user-a' })}`,
  )
  expect(consumePendingClick()).toEqual([])
  expect(window.location.hash).toBe('')
})

it('leaves other addresses alone', () => {
  history.replaceState(null, '', '/#settings')
  expect(consumePendingClick()).toEqual([])
  expect(window.location.hash).toBe('#settings')
})

it("keeps each user's push setting apart", () => {
  signedInAs('user-a')
  localStorage.setItem('meron-gateway-push:user-a', '1')
  expect(gatewayPushWanted()).toBe(true)
  signedInAs('user-b')
  expect(gatewayPushWanted()).toBe(false)
})

// A gateway page with pushes turned on, whose /api/info and /api/call
// answer as given; returns what reached the worker, whether the browser's
// subscription was dropped, and the page's mail.newMessages listener.
async function startWithPushOn(
  answer: (path: string) => Response,
  { cacheWorks = true, onScreen = [] as { data: unknown; close: () => void }[] } = {},
) {
  signedInAs('user-a')
  localStorage.setItem('meron-gateway-push:user-a', '1')
  const posted: unknown[] = []
  let dropped = false
  const subscription = {
    endpoint: 'https://push.example.com/1',
    // The key of 'BAAA', the gateway's below.
    options: { applicationServerKey: new Uint8Array([4, 0, 0]).buffer },
    getKey: () => new Uint8Array(16).buffer,
    unsubscribe: async () => (dropped = true),
  }
  const registration = {
    active: { postMessage: (message: unknown) => posted.push(message) },
    pushManager: { getSubscription: async () => subscription, subscribe: async () => subscription },
    getNotifications: async () => onScreen,
  }
  const real = {
    Notification: (globalThis as any).Notification,
    serviceWorker: Object.getOwnPropertyDescriptor(navigator, 'serviceWorker'),
    PushManager: (window as any).PushManager,
    fetch: globalThis.fetch,
    runtime: (window as any).runtime,
    secure: window.isSecureContext,
    caches: (globalThis as any).caches,
  }
  const cached = new Map<string, Response>()
  ;(globalThis as any).caches = {
    open: async () => ({
      put: async (key: string, value: Response) => {
        if (!cacheWorks) throw new Error('quota')
        cached.set(key, value)
      },
      match: async (key: string) => cached.get(key),
    }),
  }
  const listeners = new Map<string, (detail: unknown) => void>()
  ;(globalThis as any).Notification = { permission: 'granted' }
  ;(window as any).PushManager = class {}
  Object.defineProperty(window, 'isSecureContext', { value: true, configurable: true })
  Object.defineProperty(navigator, 'serviceWorker', {
    configurable: true,
    value: { register: async () => registration, ready: Promise.resolve(registration), addEventListener() {} },
  })
  ;(window as any).runtime = {
    EventsOn: (name: string, l: (detail: unknown) => void) => void listeners.set(name, l),
  }
  globalThis.fetch = (async (input: RequestInfo | URL) =>
    answer(new URL(String(input), 'http://x').pathname)) as typeof fetch
  restore = () => {
    ;(globalThis as any).Notification = real.Notification
    if (real.serviceWorker) Object.defineProperty(navigator, 'serviceWorker', real.serviceWorker)
    else delete (navigator as any).serviceWorker
    ;(window as any).PushManager = real.PushManager
    globalThis.fetch = real.fetch
    ;(window as any).runtime = real.runtime
    Object.defineProperty(window, 'isSecureContext', { value: real.secure, configurable: true })
    ;(globalThis as any).caches = real.caches
  }
  // A copy of its own: the module keeps its worker and the gateway's key.
  const fresh = (await import(`./gatewayNotifications.ts?copy=${++copies}`)) as typeof import('./gatewayNotifications')
  // As the page does on starting (i18n.setNativeLabels).
  await fresh.storeNotificationLabels({
    language: 'en',
    newMessage: '',
    newMessageCount: '',
    noSubject: '',
    unknownSender: '',
    calendar: '',
    tasks: '',
  })
  fresh.installGatewayNotifications(() => {})
  await new Promise((resolve) => setTimeout(resolve, 20))
  listeners.get('mail.newMessages')?.({ account: 'mail', count: 1 })
  await new Promise((resolve) => setTimeout(resolve, 0))
  return { posted, dropped, fresh, listeners }
}

let restore: (() => void) | null = null
let copies = 0
afterEach(() => {
  restore?.()
  restore = null
})

const heard = [{ type: 'meron.newMessages', user: 'user-a', detail: { account: 'mail', count: 1 } }]

it('hands the mail an open page hears to the worker while pushes are on but not registered', async () => {
  // The gateway offers pushes, then can't register this browser just now.
  const { posted, dropped } = await startWithPushOn((path) =>
    path === '/api/info'
      ? new Response(JSON.stringify({ push: { vapid_key: 'BAAA' } }))
      : new Response(JSON.stringify({ error: 'something went wrong' }), { status: 500 }),
  )
  expect(posted).toEqual(heard)
  // Not refused for good: still wanted, to register at the next start.
  expect(gatewayPushWanted()).toBe(true)
  expect(dropped).toBe(false)
})

it('hands the reminders an open page hears to the worker', async () => {
  const { posted, listeners } = await startWithPushOn(() => new Response('bad gateway', { status: 502 }))
  const detail = { key: 'task:1:2', kind: 'tasks', title: 'Tide tables' }
  listeners.get('reminder.due')?.(detail)
  await new Promise((resolve) => setTimeout(resolve, 0))
  expect(posted.at(-1)).toEqual({
    type: 'meron.reminder',
    user: 'user-a',
    detail,
  })
})

it('keeps pushes on when the gateway could not be asked whether it has them', async () => {
  const { posted, dropped } = await startWithPushOn(() => new Response('bad gateway', { status: 502 }))
  expect(posted).toEqual(heard)
  expect(gatewayPushWanted()).toBe(true)
  expect(dropped).toBe(false)
})

it('turns pushes off when the gateway no longer offers them', async () => {
  const { posted, dropped } = await startWithPushOn((path) =>
    path === '/api/info' ? new Response(JSON.stringify({})) : new Response(JSON.stringify({ result: { ok: true } })),
  )
  expect(posted).toEqual(heard)
  expect(gatewayPushWanted()).toBe(false)
  expect(dropped).toBe(true)
})

it('hands mail over with pushes registered too: the worker shows it once, by thread', async () => {
  const { posted } = await startWithPushOn((path) =>
    path === '/api/info'
      ? new Response(JSON.stringify({ push: { vapid_key: 'BAAA' } }))
      : new Response(JSON.stringify({ result: { ok: true } })),
  )
  expect(posted).toEqual(heard)
})

it("keeps handing mail over when the worker can't be given what it shows pushes with", async () => {
  const { posted } = await startWithPushOn(
    (path) =>
      path === '/api/info'
        ? new Response(JSON.stringify({ push: { vapid_key: 'BAAA' } }))
        : new Response(JSON.stringify({ result: { ok: true } })),
    { cacheWorks: false },
  )
  expect(posted).toEqual(heard)
})

it("won't turn pushes on when the worker can't be given what it shows them with", async () => {
  const { fresh } = await startWithPushOn(
    (path) =>
      path === '/api/info'
        ? new Response(JSON.stringify({ push: { vapid_key: 'BAAA' } }))
        : new Response(JSON.stringify({ result: { ok: true } })),
    { cacheWorks: false },
  )
  localStorage.removeItem('meron-gateway-push:user-a')
  await expect(fresh.setGatewayPush(true)).rejects.toThrow()
  expect(gatewayPushWanted()).toBe(false)
})

it("closes another user's notifications as a page starts", async () => {
  const closed: string[] = []
  const shown = (user: string) => ({ data: { threadId: 't', user }, close: () => closed.push(user) })
  await startWithPushOn(() => new Response('bad gateway', { status: 502 }), {
    onScreen: [shown('user-a'), shown('user-b')],
  })
  expect(closed).toEqual(['user-b'])
})
