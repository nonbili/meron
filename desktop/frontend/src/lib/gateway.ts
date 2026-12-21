import { onServerProfile } from './profileStorage'
import { setServedToWebBrowser } from './servedToWebBrowser'

// The multi-user web server (server/ in the repository) marks the page it
// serves; the desktop app and its single-user web version don't.
export const servedByGateway = () => document.querySelector('meta[name="meron-gateway"]') !== null

/**
 * Whether the mail is a Meron server's: in a browser on the gateway, or in
 * the desktop app with a server profile open. Mail then syncs on the
 * server's word and a minute's poll, and there is no send later.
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
  // The desktop window, tray, Dock and app icon: a browser tab has none.
  'window.ready': () => ({ ok: true }),
  'window.resized': () => ({ rounded: false, maximised: false }),
  'window.setAppearance': () => ({ ok: true }),
  'window.chrome': () => ({ supported: false, integrated: false, wanted: false, platform: '' }),
  'i18n.setNativeLabels': () => ({ ok: true }),
  'tray.setUnread': () => ({ ok: true }),
  'tray.getStyle': () => ({ monochrome: false }),
  'appIcon.get': () => ({ custom: false, colour: '', supported: false, platform: 'web' }),
  // Unknown here: the page follows the browser's prefers-color-scheme, live.
  'system.appearance': () => ({ dark: null }),
  // No local store to migrate, no links or notification clicks handed over
  // by the system, no other windows of the app.
  'core.status': () => ({ migrating: false }),
  'mailto.consumePending': () => [],
  'notification.consumePendingClicks': () => [],
  'threadWindow.drafts': () => [],
  'threadWindow.sessions': () => [],
  'composer.getDraft': () => null,
  'composer.setMainDrafts': () => ({ ok: true }),
  // Features the gateway doesn't offer, answered as off: device sync, send
  // later (which needs a scheduler), OpenPGP and AI-tool approvals.
  'sync.status': () => ({
    enabled: false,
    folder_path: null,
    transport_kind: null,
    webdav_url: null,
    webdav_username: null,
    error_kind: null,
    group_id: null,
  }),
  'scheduled.list': () => ({ items: [] }),
  'pgp.keys.forRecipients': () => ({ enabled: false, own_key_unusable: false, missing: [] }),
  'mcp.pending': () => [],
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

export async function gatewayInvoke(command: string, payload: unknown): Promise<unknown> {
  const answer = browserAnswers[command]
  if (answer) return answer(payload ?? {})
  const response = await fetch('/api/call', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json', 'X-Meron-Request': '1' },
    body: JSON.stringify({ method: command, params: payload ?? {} }),
  })
  if (response.status === 401) {
    // Signed out elsewhere, or expired: nothing of the mail stays behind.
    try {
      localStorage.clear()
    } catch {
      // Storage turned off.
    }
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

/** One event stream for the page, opened by the first subscriber. */
function gatewayEvents() {
  const listeners = new Map<string, Set<Listener>>()
  let source: EventSource | null = null
  const open = () => {
    source = new EventSource('/api/events', { withCredentials: true })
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
