import { setServedToWebBrowser } from './servedToWebBrowser'

// The multi-user web server (server/ in the repository) marks the page it
// serves; the desktop app and its single-user web version don't.
export const servedByGateway = () => document.querySelector('meta[name="meron-gateway"]') !== null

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

export async function gatewayInvoke(command: string, payload: unknown): Promise<unknown> {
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
