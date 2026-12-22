import { webSignIn$ } from '../states/webSignIn'

// Adding a Gmail or Outlook.com mailbox from the gateway's own page. The
// gateway runs the sign-in and keeps the tokens (server/oauth.go). The
// provider sends the browser to a 127.0.0.1 address nothing listens on, so
// WebSignInDialog asks for that address, as in the single-user web version.
// The account dialog begins and polls as it does everywhere, and hears of the
// mailbox added, as on the desktop app's server profiles
// (desktop/server_oauth.go).

type Call = (command: string, payload: unknown) => Promise<unknown>

/** What came of the last sign-in begun: one at a time, as on the gateway. */
type Outcome = { state: string; added?: unknown; error?: string }

export function mailboxSignIn(call: Call): Record<string, (payload: any) => unknown> {
  let last: Outcome | null = null

  const begin =
    (provider: 'gmail' | 'outlook') =>
    async ({ reconnect_id }: { reconnect_id?: string }) => {
      const begun = (await call(`oauth.${provider}Begin`, reconnect_id ? { id: reconnect_id } : {})) as {
        url: string
        state: string
      }
      last = { state: begun.state }
      webSignIn$.set({ url: begun.url, state: begun.state, provider })
      return { url: begun.url, state: begun.state, needs_external_browser: true }
    }

  const poll = ({ state }: { state?: string }) => {
    if (!last || last.state !== state) return { exchanged: false, error: "A newer sign-in took this one's place." }
    if (last.error) return { exchanged: false, error: last.error }
    return last.added ? { exchanged: true, added: last.added } : { exchanged: false }
  }

  return {
    'oauth.gmailBegin': begin('gmail'),
    'oauth.outlookBegin': begin('outlook'),
    'oauth.gmailPollProfile': poll,
    'oauth.outlookPollProfile': poll,
    // From the paste dialog, which shows why an address was refused and
    // stays open for another.
    'oauth.completeRedirect': async (payload) => {
      const signIn = last
      const added = await call('oauth.completeRedirect', payload)
      if (signIn) signIn.added = added
      return added
    },
    // From the paste dialog's Cancel, or the account dialog closing.
    'oauth.cancelRedirect': ({ state }: { state: string }) => {
      if (last?.state === state && !last.added) last.error = 'Sign-in was canceled'
      if (webSignIn$.peek()?.state === state) webSignIn$.set(null)
      return call('oauth.cancelRedirect', { state })
    },
  }
}
