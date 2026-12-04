import { Browser, Call, Clipboard, Events } from '@wailsio/runtime'

const invoke = (command: string, payload: unknown) => Call.ByName('meron.desktopService.Invoke', command, payload)

let servedToWebBrowserCheck: Promise<boolean> = Promise.resolve(false)

/** Whether the page is the web version, served to a web browser. */
export const isServedToWebBrowser = () => servedToWebBrowserCheck

// Keep the app's event payload contract independent of Wails' event envelope.
// Installed before React so existing subscriptions can share one adapter.
export function installDesktopRuntime() {
  let servedToWebBrowser = false
  servedToWebBrowserCheck = Promise.resolve(invoke('system.serverMode', {}))
    .then((value) => (servedToWebBrowser = value === true))
    .catch(() => false)
  ;(window as any).go = {
    main: {
      App: { Invoke: invoke },
    },
  }
  ;(window as any).runtime = {
    EventsOn: (name: string, callback: (data: unknown) => void) => Events.On(name, (event) => callback(event.data)),
    BrowserOpenURL: (url: string) =>
      servedToWebBrowser ? window.open(url, '_blank', 'noreferrer') : Browser.OpenURL(url),
    ClipboardSetText: Clipboard.SetText,
  }
}
