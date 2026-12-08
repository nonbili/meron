import { Events } from '@wailsio/runtime'
import { webSignIn$, type WebSignIn } from '../states/webSignIn'
import { forThisTab } from './webTransfer'

// The web version's sign-in with Google or Microsoft (oauth_web.go). The
// provider sends the browser back to the server's loopback address, which the
// browser looks for on its own machine, so the tab that started the sign-in
// asks for that address to be pasted.

export function installWebSignIn() {
  Events.On('web.oauth', (event) => {
    const signIn = event.data as WebSignIn & { client?: string }
    if (forThisTab(signIn)) webSignIn$.set({ url: signIn.url, state: signIn.state, provider: signIn.provider })
  })
  Events.On('web.oauthEnded', (event) => {
    const { state } = event.data as { state: string }
    if (webSignIn$.peek()?.state === state) webSignIn$.set(null)
  })
}
