import { StrictMode, useEffect, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import i18n from './lib/i18n'
import App from './App'
import { ThreadWindow } from './ThreadWindow'
import { ChatWindow } from './ChatWindow'
import { chatWindow, threadWindowSession } from './lib/windowSession'
import { ComposeWindow } from './ComposeWindow'
import { standaloneCompose } from './lib/composeWindow'
import { EmlReader } from './EmlReader'
import { SourceWindow } from './SourceWindow'
import { ErrorBoundary } from './components/ErrorBoundary'
import { HoverTips } from './components/tooltip/HoverTips'
import { windowChromeReady } from './lib/windowChrome'
import { invoke } from './lib/bridge'
import { usesNativeScrollbars } from './lib/nativeScrollbars'
import './index.css'
import { startupLanguage } from './states/settings'
import { installDesktopRuntime } from './lib/wails'
import { isServedToWebBrowser } from './lib/servedToWebBrowser'
import { installGatewayRuntime, servedByGateway } from './lib/gateway'

const gateway = servedByGateway()
if (gateway) installGatewayRuntime()
else installDesktopRuntime()
void isServedToWebBrowser().then(async (web) => {
  if (!web) return
  if (gateway) {
    // The gateway's sign-in, transfers and notifications are its own; signing
    // out works as in the single-user web version.
    ;(await import('./lib/webSignOut')).installWebSignOut()
    const { openThreadTabById } = await import('./states/messageTabs')
    ;(await import('./lib/gatewayNotifications')).installGatewayNotifications(
      (threadId) => void openThreadTabById(threadId),
    )
    return
  }
  ;(await import('./lib/webTransfer')).installWebTransfer()
  ;(await import('./lib/webSignIn')).installWebSignIn()
  ;(await import('./lib/webSignOut')).installWebSignOut()
  const { openThreadTabById } = await import('./states/messageTabs')
  ;(await import('./lib/webNotifications')).installWebNotifications((threadId) => void openThreadTabById(threadId))
})

document.documentElement.classList.toggle('native-scrollbars', usesNativeScrollbars(navigator.userAgent))

function StartupWindow({ children }: { children: ReactNode }) {
  useEffect(() => {
    let revealed = false
    let frame = 0
    const reveal = () => {
      if (revealed) return
      revealed = true
      void invoke('window.ready').catch(console.error)
    }
    // The second frame runs after React's first commit has been painted. Some
    // hidden webviews suspend animation frames, so a timer also lets those
    // platforms show the already committed UI.
    frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(reveal)
    })
    const timer = setTimeout(reveal, 200)
    return () => {
      cancelAnimationFrame(frame)
      clearTimeout(timer)
    }
  }, [])
  return children
}

// Rendering before the title bar is known would draw the system-title-bar
// layout first and then move everything when Meron's own title bar arrives.
const emlSession = new URLSearchParams(window.location.search).get('eml')
const sourceSession = new URLSearchParams(window.location.search).get('source')
// The texts come first too, or the window would open in English and then change.
void Promise.all([
  i18n.changeLanguage(startupLanguage),
  emlSession || sourceSession || standaloneCompose || threadWindowSession ? undefined : windowChromeReady(),
]).then(() => {
  createRoot(document.getElementById('root')!).render(
    <StrictMode>
      <ErrorBoundary>
        <HoverTips />
        {chatWindow ? (
          <ChatWindow session={threadWindowSession} />
        ) : threadWindowSession ? (
          <ThreadWindow session={threadWindowSession} />
        ) : standaloneCompose ? (
          <ComposeWindow />
        ) : emlSession ? (
          <EmlReader session={emlSession} />
        ) : sourceSession ? (
          <SourceWindow session={sourceSession} />
        ) : (
          <StartupWindow>
            <App />
          </StartupWindow>
        )}
      </ErrorBoundary>
    </StrictMode>,
  )
})
