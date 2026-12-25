import { Events, clientId } from '@wailsio/runtime'
import logo from '../assets/logo.png'
import { invoke } from './bridge'
import { servedByGateway } from './gateway'

// The web version's notifications (notify_web.go): a tab allowed to show them
// signs up, and the server sends each one to a single open tab, which shows it
// as a browser notification. Every tab hears every event; each names its tab.

export type WebNotification = {
  client?: string
  tag: string
  title: string
  body: string
  account: string
  threadId: string
}

// A reminder's click opens the mail its task was made from, and else only
// brings Meron to the front (reminders.go).
const REMINDER_ACCOUNT = '__meron_reminder__'

const shown = new Map<string, Notification>()

// Some browsers (Chrome on Android) have Notification and grant it, yet refuse
// to construct one outside a service worker. Only a try tells, and a try that
// works shows a notification, so the first refusal is remembered instead.
const CONSTRUCTOR_REFUSED_KEY = 'meron-web-notifications-refused'

const constructorRefused = () => {
  try {
    return localStorage.getItem(CONSTRUCTOR_REFUSED_KEY) === '1'
  } catch {
    return false
  }
}

/** Whether this browser can show notifications at all; they need a secure
 *  page (https, or localhost). */
export const browserNotificationsSupported = () =>
  typeof Notification !== 'undefined' && window.isSecureContext && !constructorRefused()

// How often a tab renews its sign-up: the server forgets every tab when it
// restarts, and the page lives on through that, reconnecting.
const RENEW_MS = 60_000

/** Signs this tab up for notifications while the browser allows them, and off
 *  once it does not (blocked, or refused in another tab). With latest (the
 *  default), this tab becomes the one notified; without, it only renews. */
export function subscribeWebNotifications(latest = true) {
  // The gateway's page has notifications of its own (gatewayNotifications.ts).
  if (servedByGateway()) return
  if (browserNotificationsSupported() && Notification.permission === 'granted') {
    void invoke('notification.webSubscribe', { latest, client: clientId }).catch(() => {})
  } else {
    void invoke('notification.webUnsubscribe', { client: clientId }).catch(() => {})
  }
}

export function installWebNotifications(openThread: (threadId: string) => void) {
  Events.On('web.notify', (event) => showWebNotification(event.data as WebNotification, openThread))
  Events.On('web.notifyClose', (event) => closeWebNotification((event.data as { tag: string }).tag))
  subscribeWebNotifications()
  // The tab the user turns to is the one notified.
  window.addEventListener('focus', () => subscribeWebNotifications())
  window.addEventListener('online', () => subscribeWebNotifications(false))
  // Refused in another tab of this browser.
  window.addEventListener('storage', (event) => {
    if (event.key === CONSTRUCTOR_REFUSED_KEY) subscribeWebNotifications(false)
  })
  window.setInterval(() => subscribeWebNotifications(false), RENEW_MS)
  // Allowed or blocked later in the browser's site settings.
  void navigator.permissions
    ?.query({ name: 'notifications' })
    .then((status) => {
      status.onchange = () => subscribeWebNotifications()
    })
    .catch(() => {})
}

/** Shows a notification meant for this tab; a click opens its conversation. */
export function showWebNotification(n: WebNotification, openThread: (threadId: string) => void) {
  if (n.client !== clientId || !browserNotificationsSupported() || Notification.permission !== 'granted') return
  let notification: Notification
  try {
    notification = new Notification(n.title, { body: n.body, tag: n.tag, icon: logo })
  } catch {
    // Never again from this browser: leave notifications to a tab that can.
    try {
      localStorage.setItem(CONSTRUCTOR_REFUSED_KEY, '1')
    } catch {}
    void invoke('notification.webUnsubscribe', { client: clientId }).catch(() => {})
    return
  }
  shown.set(n.tag, notification)
  notification.onclick = () => {
    window.focus()
    notification.close()
    if (n.threadId && (n.account !== REMINDER_ACCOUNT || n.threadId.includes('#'))) openThread(n.threadId)
  }
  notification.onclose = () => shown.delete(n.tag)
}

/** Closes a notification once its mail has been read, if this tab shows it. */
export function closeWebNotification(tag: string) {
  shown.get(tag)?.close()
}
