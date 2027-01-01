import { observable } from '@legendapp/state'
import logo from '../assets/logo.png'
import { GatewayError, gatewayInvoke } from './gateway'

// New-mail notifications and reminders on the page meron-server serves. Its
// service worker (public/meron-sw.js) shows them all, Chrome on Android having no
// Notification constructor:
// - while a page is open, the page hands it each mail.newMessages and
//   reminder.due its event stream brings;
// - with "notify when no tab is open" on, the gateway pushes them to this
//   browser too (push.register, as an app's device), whether a page is open
//   or not. The same mail both ways is one notification, its thread's (the
//   worker's tag): the second replaces the first without alerting again.
//   So a page hands over what it hears whatever became of the pushes.
// A push subscription is the browser's, not the user's: one this user didn't
// turn on, a previous user's say (gatewayUser.ts clears their storage, the
// setting with it), is dropped as the page starts, which has the gateway
// drop its registration at its next push; and registering takes it over
// from whoever had it there.

const SERVICE_WORKER = '/meron-sw.js'
const LABELS_CACHE = 'meron-sw'
const LABELS = '/meron-sw/labels'
const PENDING_CLICK = 'meron-thread='

type Labels = {
  language: string
  newMessage: string
  newMessageCount: string
  noSubject: string
  unknownSender: string
  calendar: string
  tasks: string
}

const gatewayUser = () => document.querySelector('meta[name="meron-gateway"]')?.getAttribute('content') ?? ''

// Per user: another signing in on this browser starts with it off.
const pushKey = () => `meron-gateway-push:${gatewayUser()}`

/** Whether this browser can show notifications from the gateway's page. */
export const gatewayNotificationsSupported = () =>
  typeof Notification !== 'undefined' && window.isSecureContext && 'serviceWorker' in navigator

let registration: Promise<ServiceWorkerRegistration | null> | null = null

function serviceWorker(): Promise<ServiceWorkerRegistration | null> {
  if (!gatewayNotificationsSupported()) return Promise.resolve(null)
  registration ??= navigator.serviceWorker
    .register(SERVICE_WORKER, { scope: '/' })
    .then(() => navigator.serviceWorker.ready)
    .catch((error) => {
      console.error('service worker', error)
      return null
    })
  return registration
}

/** The labels the service worker words notifications with, in the page's
 *  language: the gateway's answer to i18n.setNativeLabels. */
export async function storeNotificationLabels(labels: Labels) {
  if (typeof caches === 'undefined') return
  try {
    const cache = await caches.open(LABELS_CACHE)
    const body = JSON.stringify({
      language: labels.language,
      newMessage: labels.newMessage,
      newMessageCount: labels.newMessageCount,
      noSubject: labels.noSubject,
      unknownSender: labels.unknownSender,
      calendar: labels.calendar,
      tasks: labels.tasks,
      icon: new URL(logo, window.location.href).href,
      // Whose pushes the worker shows: theirs alone.
      user: gatewayUser(),
    })
    await cache.put(LABELS, new Response(body, { headers: { 'Content-Type': 'application/json' } }))
    labelsStored = true
  } catch {
    // No cache storage (a private window, say): the worker words them in English.
  }
}

/** The thread of a notification clicked while no page was open, which the
 *  page it opened carries in its address: the gateway's answer to
 *  notification.consumePendingClicks. */
export function consumePendingClick(): { threadId: string }[] {
  const hash = window.location.hash.slice(1)
  if (!hash.startsWith(PENDING_CLICK)) return []
  const params = new URLSearchParams(hash)
  history.replaceState(null, '', window.location.pathname + window.location.search)
  const threadId = params.get('meron-thread') ?? ''
  // Another user's, who signed out here since: not this one's to open.
  if (!threadId || params.get('meron-user') !== gatewayUser()) return []
  return [{ threadId }]
}

// Whether this page gave the worker this user's labels, without which it
// shows no push.
let labelsStored = false

/** Whether the user turned on pushes to this browser. */
export function gatewayPushWanted() {
  try {
    return localStorage.getItem(pushKey()) === '1'
  } catch {
    return false
  }
}

function setPushWanted(on: boolean) {
  try {
    if (on) localStorage.setItem(pushKey(), '1')
    else localStorage.removeItem(pushKey())
  } catch {
    // Storage turned off: on for this page only.
  }
  for (const listener of pushListeners) listener(on)
}

type ServerInfo = { push?: { vapid_key?: string } }

let vapidKey: Promise<string | null> | null = null

/** The gateway's push key, '' where it offers no push, or null when it
 *  couldn't be asked (asked again next time). */
function serverPushKey(): Promise<string | null> {
  vapidKey ??= fetch('/api/info')
    .then(async (response) => {
      if (!response.ok) return null
      const info = (await response.json()) as ServerInfo
      return info.push?.vapid_key ?? ''
    })
    .catch(() => null)
    .then((key) => {
      if (key === null) vapidKey = null
      return key
    })
  return vapidKey
}

const browserHasPush = () => gatewayNotificationsSupported() && 'PushManager' in window

/** The last answer of gatewayPushSupported; false until it is first in. */
export const gatewayPushOffered$ = observable(false)

/** Whether pushes to this browser can be turned on: the browser has them and
 *  the gateway offers them. */
export async function gatewayPushSupported() {
  const supported = browserHasPush() && !!(await serverPushKey())
  gatewayPushOffered$.set(supported)
  return supported
}

// The pages hearing of the setting turned on or off in another tab.
const pushListeners = new Set<(on: boolean) => void>()

/** Calls listener as pushes are turned on or off, in this tab or another;
 *  returns the way to stop. */
export function onGatewayPushChange(listener: (on: boolean) => void) {
  pushListeners.add(listener)
  return () => {
    pushListeners.delete(listener)
  }
}

function base64url(bytes: ArrayBuffer | null) {
  if (!bytes) return ''
  let binary = ''
  for (const byte of new Uint8Array(bytes)) binary += String.fromCharCode(byte)
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

function fromBase64url(value: string) {
  const padded = value.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat((4 - (value.length % 4)) % 4)
  return Uint8Array.from(atob(padded), (c) => c.charCodeAt(0))
}

const sameKey = (a: ArrayBuffer | null | undefined, b: Uint8Array) =>
  !!a && a.byteLength === b.length && new Uint8Array(a).every((byte, i) => byte === b[i])

/** Subscribes this browser to the gateway's pushes and registers it there:
 *  again on each start, as the gateway drops a registration whose password
 *  changed, and a browser may have renewed its subscription. */
async function registerPush() {
  const key = await serverPushKey()
  const worker = await serviceWorker()
  if (!key || !worker) throw new Error('push is not available')
  const applicationServerKey = fromBase64url(key)
  let subscription = await worker.pushManager.getSubscription()
  if (subscription && !sameKey(subscription.options.applicationServerKey, applicationServerKey)) {
    // Made for another gateway's key, the master key's since replaced say.
    await subscription.unsubscribe().catch(() => {})
    subscription = null
  }
  subscription ??= await worker.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey })
  await gatewayInvoke('push.register', {
    endpoint: subscription.endpoint,
    p256dh: base64url(subscription.getKey('p256dh')),
    auth: base64url(subscription.getKey('auth')),
    reminders: true,
  })
}

async function hasSubscription() {
  const worker = await serviceWorker()
  return !!(await worker?.pushManager?.getSubscription().catch(() => null))
}

/** Drops this browser's push subscription: the push service then refuses
 *  the gateway's pushes to it, which has the gateway drop the registration. */
async function dropSubscription() {
  const worker = await serviceWorker()
  // Notifications without pushes (Safari on iPhone outside the Home Screen).
  if (!worker?.pushManager) return
  const subscription = await worker.pushManager.getSubscription().catch(() => null)
  await subscription?.unsubscribe().catch(() => {})
}

/** Pushes off where the gateway no longer takes them: it offers none now,
 *  or refuses this user (background work turned off for them). It is told
 *  too, where it can be: it may still keep this browser's registration. */
async function pushGone(error?: unknown) {
  if (error !== undefined && !(error instanceof GatewayError && error.status === 403)) return false
  setPushWanted(false)
  await gatewayInvoke('push.unregister', {}).catch(() => {})
  await dropSubscription()
  return true
}

/** Signing out: no notification of this user's is left on screen, and none
 *  the push service still holds for this browser is shown (the subscription
 *  goes, and the worker shows pushes only while it knows a user signed in).
 *  The setting stays, for their next sign-in here. */
export async function forgetGatewayNotifications() {
  labelsStored = false
  if (typeof caches !== 'undefined') await caches.delete(LABELS_CACHE).catch(() => false)
  const worker = await serviceWorker()
  if (!worker) return
  await dropSubscription()
  for (const notification of (await worker.getNotifications?.().catch(() => [])) ?? []) notification.close()
}

/** Turns pushes to this browser on or off. Turning them on asks for the
 *  browser's permission, so it must follow a click. */
export function setGatewayPush(on: boolean) {
  return serialized(() => switchPush(on))
}

// Registering and unregistering one at a time: turned off while the start's
// registration is under way, it must not be registered again after.
let pushQueue: Promise<unknown> = Promise.resolve()
function serialized<T>(work: () => Promise<T>): Promise<T> {
  const run = pushQueue.then(work, work)
  pushQueue = run.catch(() => {})
  return run
}

async function switchPush(on: boolean) {
  if (!on) {
    // Off once the gateway says so: until then it still keeps what it
    // needs for pushes, and this browser signed in.
    await gatewayInvoke('push.unregister', {})
    setPushWanted(false)
    await dropSubscription()
    return
  }
  if (Notification.permission !== 'granted' && (await Notification.requestPermission()) !== 'granted') {
    throw new Error('notifications are blocked')
  }
  // The worker shows no push without them (storage turned off, or full).
  if (!labelsStored) throw new Error("the service worker's labels couldn't be stored")
  await registerPush()
  setPushWanted(true)
}

type EventsOn = (name: string, listener: (detail: unknown) => void) => (() => void) | void

/** Sets up the gateway page's notifications: its service worker, the clicks
 *  it hands back, the mail an open page hears, and pushes, if wanted. */
export function installGatewayNotifications(openThread: (threadId: string) => void) {
  if (!gatewayNotificationsSupported()) return
  void serviceWorker()
  navigator.serviceWorker.addEventListener('message', (event) => {
    const data = event.data as {
      type?: string
      threadId?: string
      user?: string
    } | null
    if (data?.type !== 'meron.openThread' || !data.threadId) return
    if (data.user !== gatewayUser()) {
      // Not this page's user's: one of theirs left open after they signed
      // out here, or theirs clicked here. Neither is opened; a page of a
      // user since signed out starts again as the one signed in.
      if (data.user) window.location.reload()
      return
    }
    openThread(data.threadId)
  })
  const eventsOn = (window as unknown as { runtime?: { EventsOn?: EventsOn } }).runtime?.EventsOn
  for (const [name, type] of [
    ['mail.newMessages', 'meron.newMessages'],
    ['reminder.due', 'meron.reminder'],
  ]) {
    eventsOn?.(name, (detail) => {
      if (Notification.permission !== 'granted') return
      // Named as this page's user's: one left open by a user since signed out
      // must not show theirs to the next.
      void serviceWorker().then((worker) => worker?.active?.postMessage({ type, user: gatewayUser(), detail }))
    })
  }
  // Turned on or off in another tab, which registered or unregistered this
  // browser for every tab.
  window.addEventListener('storage', (event) => {
    if (event.key !== pushKey() && event.key !== null) return
    const on = gatewayPushWanted()
    for (const listener of pushListeners) listener(on)
  })
  void closeOthersNotifications()
  void serialized(startPush)
}

/** Closes the notifications of another user of this browser, who didn't sign
 *  out here before this one signed in. */
async function closeOthersNotifications() {
  const worker = await serviceWorker()
  for (const notification of (await worker?.getNotifications?.().catch(() => [])) ?? []) {
    if ((notification.data as { user?: string } | null)?.user !== gatewayUser()) notification.close()
  }
}

async function startPush() {
  if (!gatewayPushWanted()) {
    // Not this user's: a previous user's, or turned off where the gateway
    // couldn't be told, or its setting lost with the browser's storage. The
    // gateway is told too, for this session: it may still be registered.
    if (await hasSubscription()) {
      await gatewayInvoke('push.unregister', {}).catch(() => {})
      await dropSubscription()
    }
    return
  }
  const key = await serverPushKey()
  if (key === null) return // Not known now: the page hands over what it hears.
  if (!key || !browserHasPush()) {
    await pushGone()
    return
  }
  if (Notification.permission !== 'granted') {
    // Blocked since: the gateway has nothing to push to.
    await switchPush(false).catch(() => {})
    return
  }
  try {
    await registerPush()
  } catch (error) {
    console.error('push.register', error)
    await pushGone(error)
    return
  }
  // Turned off in another tab meanwhile, which unregistered before this
  // registered.
  if (!gatewayPushWanted()) await switchPush(false).catch(() => {})
}
