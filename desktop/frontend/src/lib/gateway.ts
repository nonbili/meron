import { chooseBrowserFiles } from './browserFilePicker'
import { onServerProfile } from './profileStorage'
import { mailboxSignIn } from './gatewayMailboxSignIn'
import { setServedToWebBrowser } from './servedToWebBrowser'

// The multi-user web server (server/ in the repository) marks the page it
// serves; the desktop app and its single-user web version don't.
export const servedByGateway = () => document.querySelector('meta[name="meron-gateway"]') !== null

/**
 * Whether the mail is a Meron server's: in a browser on the gateway, or in
 * the desktop app with a server profile open. Mail then syncs on the
 * server's word and a minute's poll.
 */
export const onMeronServer = () => servedByGateway() || onServerProfile()

type Listener = (detail: unknown) => void

/** The gateway's answer to a command it refused or couldn't run. */
export class GatewayError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message)
  }
}

// What the desktop app does with files on its own machine, done the
// browser's way: an attachment is downloaded from the gateway's /media/
// route rather than saved through a dialog, and is never handed to another
// app to open, so opening one downloads it too.
const browserAnswers: Record<string, (payload: any) => unknown> = {
  'mail.saveAttachment': ({ key, filename }: { key?: string; filename?: string }) => {
    if (!key) throw new GatewayError('missing attachment key', 400)
    const name = filename || key.split('/').pop() || 'attachment'
    downloadFromGateway(`/media/${key}?download=${encodeURIComponent(name)}`, name)
    // The browser shows the download itself: no "saved" toast for a file
    // it may still ask where to put.
    return { saved: false }
  },
  'mail.openAttachment': () => ({ opened: false }),
  // A feed account's OPML: the desktop app asks where to put or find the
  // file; here it is a download, or one the browser has the user pick.
  'rss.exportOpml': async (payload: { account?: string }) => {
    const { opml } = (await callGateway('rss.exportOpml', payload)) as { opml?: string }
    const url = URL.createObjectURL(new Blob([opml ?? ''], { type: 'text/x-opml' }))
    downloadFromGateway(url, 'meron-feeds.opml')
    // Once the browser has begun the download.
    setTimeout(() => URL.revokeObjectURL(url), 60_000)
    return { saved: false }
  },
  'rss.importOpml': async ({ account }: { account?: string }) => {
    const files = await chooseBrowserFiles({ accept: '.opml,.xml' })
    if (!files) return { imported: 0, cancelled: true }
    return callGateway('rss.importOpml', { account, opml: await files[0].text() })
  },
  // The desktop window, tray, Dock and app icon: a browser tab has none.
  'window.ready': () => ({ ok: true }),
  'window.resized': () => ({ rounded: false, maximised: false }),
  'window.setAppearance': () => ({ ok: true }),
  'window.chrome': () => ({ supported: false, integrated: false, wanted: false, platform: '' }),
  // The tray's labels have no use here; the notifications' are the service
  // worker's (gatewayNotifications.ts).
  'i18n.setNativeLabels': async (labels) => {
    const { storeNotificationLabels } = await import('./gatewayNotifications')
    await storeNotificationLabels(labels as Parameters<typeof storeNotificationLabels>[0])
    return { ok: true }
  },
  'tray.setUnread': () => ({ ok: true }),
  'tray.getStyle': () => ({ monochrome: false }),
  'appIcon.get': () => ({ custom: false, colour: '', supported: false, platform: 'web' }),
  // Unknown here: the page follows the browser's prefers-color-scheme, live.
  'system.appearance': () => ({ dark: null }),
  'system.clock': () => ({ hour24: null }),
  'system.dates': () => ({ locale: null, first_day: null }),
  // No local store to migrate, no links handed over by the system, no other
  // windows of the app. A notification clicked while no page was open
  // opened this one, which carries its thread.
  'core.status': () => ({ migrating: false }),
  'mailto.consumePending': () => [],
  'notification.consumePendingClicks': async () => (await import('./gatewayNotifications')).consumePendingClick(),
  'threadWindow.drafts': () => [],
  'threadWindow.sessions': () => [],
  'composer.getDraft': () => null,
  'composer.setMainDrafts': () => ({ ok: true }),
  // Features the gateway doesn't offer, answered as off: device sync and
  // OpenPGP.
  'sync.status': () => ({
    enabled: false,
    folder_path: null,
    transport_kind: null,
    webdav_url: null,
    webdav_username: null,
    error_kind: null,
    group_id: null,
  }),
  'pgp.keys.forRecipients': () => ({ enabled: false, own_key_unusable: false, missing: [] }),
}

function downloadFromGateway(url: string, name: string) {
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.style.display = 'none'
  document.body.appendChild(link)
  link.click()
  link.remove()
}

const signInAnswers = mailboxSignIn(callGateway)

export async function gatewayInvoke(command: string, payload: unknown): Promise<unknown> {
  const answer = browserAnswers[command] ?? signInAnswers[command]
  if (answer) return answer(payload ?? {})
  return callGateway(command, payload)
}

async function callGateway(command: string, payload: unknown): Promise<unknown> {
  const response = await fetch('/api/call', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json', 'X-Meron-Request': '1' },
    body: JSON.stringify({ method: command, params: payload ?? {} }),
  })
  if (response.status === 401) {
    // Signed out elsewhere, or expired: nothing of the mail stays behind,
    // in the notifications either (briefly waited for).
    try {
      localStorage.clear()
    } catch {
      // Storage turned off.
    }
    const forgetting = import('./gatewayNotifications').then((m) => m.forgetGatewayNotifications())
    await Promise.race([forgetting.catch(() => {}), new Promise((resolve) => setTimeout(resolve, 3_000))])
    window.location.assign('/sign-in')
  }
  let body: { result?: unknown; error?: string } = {}
  try {
    body = await response.json()
  } catch {
    // A proxy's error page: the status says enough.
  }
  if (!response.ok) {
    throw new GatewayError(body.error || `${command} failed (${response.status})`, response.status)
  }
  return body.result
}

/** The page's events. One that can show reminders (gatewayNotifications.ts)
 *  says so: the gateway keeps those due for one that does. */
function gatewayEventsUrl() {
  const shows =
    typeof Notification !== 'undefined' &&
    Notification.permission === 'granted' &&
    window.isSecureContext &&
    'serviceWorker' in navigator
  return shows ? '/api/events?reminders=1' : '/api/events'
}

/** One event stream for the page, opened by the first subscriber. */
function gatewayEvents() {
  const listeners = new Map<string, Set<Listener>>()
  let source: EventSource | null = null
  let url = ''
  const open = () => {
    url = gatewayEventsUrl()
    source = new EventSource(url, { withCredentials: true })
    source.onmessage = (message) => {
      let line: { event?: string; detail?: unknown }
      try {
        line = JSON.parse(message.data)
      } catch {
        return
      }
      if (!line.event) return
      for (const listener of listeners.get(line.event) ?? []) {
        try {
          listener(line.detail)
        } catch (error) {
          console.error(error)
        }
      }
    }
  }
  // Notifications allowed or blocked while the page is open: it says so anew.
  void navigator.permissions
    ?.query({ name: 'notifications' })
    .then((permission) =>
      permission.addEventListener('change', () => {
        if (!source || url === gatewayEventsUrl()) return
        source.close()
        open()
      }),
    )
    .catch(() => {})
  return (name: string, listener: Listener) => {
    if (!source) open()
    let set = listeners.get(name)
    if (!set) listeners.set(name, (set = new Set()))
    set.add(listener)
    return () => {
      set.delete(listener)
    }
  }
}

// The same globals lib/wails installs for the desktop app, over the gateway's
// HTTP API instead of Wails' bindings.
export function installGatewayRuntime() {
  setServedToWebBrowser(true)
  ;(window as any).go = {
    main: {
      App: { Invoke: gatewayInvoke },
    },
  }
  ;(window as any).runtime = {
    EventsOn: gatewayEvents(),
    BrowserOpenURL: (url: string) => window.open(url, '_blank', 'noreferrer'),
    ClipboardSetText: (text: string) => navigator.clipboard.writeText(text),
  }
}
