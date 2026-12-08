import { Events, clientId } from '@wailsio/runtime'
import logo from '../assets/logo.png'
import { invoke } from './bridge'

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

// A reminder's click only brings Meron to the front (reminders.go).
const REMINDER_ACCOUNT = '__meron_reminder__'

const shown = new Map<string, Notification>()

/** Whether this browser can show notifications at all; they need a secure
 *  page (https, or localhost). */
export const browserNotificationsSupported = () => typeof Notification !== 'undefined' && window.isSecureContext

/** Signs this tab up for notifications, once the browser allows them. */
export function subscribeWebNotifications() {
  if (browserNotificationsSupported() && Notification.permission === 'granted') {
    void invoke('notification.webSubscribe').catch(() => {})
  }
}

export function installWebNotifications(openThread: (threadId: string) => void) {
  Events.On('web.notify', (event) => showWebNotification(event.data as WebNotification, openThread))
  Events.On('web.notifyClose', (event) => closeWebNotification((event.data as { tag: string }).tag))
  subscribeWebNotifications()
}

/** Shows a notification meant for this tab; a click opens its conversation. */
export function showWebNotification(n: WebNotification, openThread: (threadId: string) => void) {
  if (n.client !== clientId || !browserNotificationsSupported() || Notification.permission !== 'granted') return
  const notification = new Notification(n.title, { body: n.body, tag: n.tag, icon: logo })
  shown.set(n.tag, notification)
  notification.onclick = () => {
    window.focus()
    notification.close()
    if (n.account !== REMINDER_ACCOUNT && n.threadId) openThread(n.threadId)
  }
  notification.onclose = () => shown.delete(n.tag)
}

/** Closes a notification once its mail has been read, if this tab shows it. */
export function closeWebNotification(tag: string) {
  shown.get(tag)?.close()
}
