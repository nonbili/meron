// Signing out of the web version (web_sign_in.go). The server ends the
// session; the browser's other Meron tabs are told, so they go to the sign-in
// page too, rather than sit there unable to reach the server.

let channel: BroadcastChannel | null = null

export function installWebSignOut() {
  channel = new BroadcastChannel('meron-sign-out')
  channel.onmessage = () => window.location.assign('/sign-in')
}

/** Tells the other tabs, as this one sends the sign-out form. */
export function announceSignOut() {
  channel?.postMessage(null)
}
