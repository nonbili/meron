import { Call, Clipboard, Events } from '@wailsio/runtime'
import { setServedToWebBrowser } from './servedToWebBrowser'

const invoke = (command: string, payload: unknown) => Call.ByName('meron.desktopService.Invoke', command, payload)

// Keep the app's event payload contract independent of Wails' event envelope.
// Installed before React so existing subscriptions can share one adapter.
export function installDesktopRuntime() {
  let servedToWebBrowser = false
  setServedToWebBrowser(
    Promise.resolve(invoke('system.serverMode', {}))
      .then((value) => (servedToWebBrowser = value === true))
      .catch(() => false),
  )
  ;(window as any).go = {
    main: {
      App: { Invoke: invoke },
    },
  }
  ;(window as any).runtime = {
    EventsOn: (name: string, callback: (data: unknown) => void) => Events.On(name, (event) => callback(event.data)),
    BrowserOpenURL: (url: string) =>
      servedToWebBrowser
        ? window.open(url, '_blank', 'noreferrer')
        : // Not Wails' Browser.OpenURL, which refuses URLs holding `;`, `$` or `|`.
          invoke('system.openURL', { url }).catch((error) => console.error('Could not open link', error)),
    ClipboardSetText: Clipboard.SetText,
  }
}
