// Built on its own (vite.config.js) and written by HtmlFrame as the first thing
// in a mail's frame, before the mail and the policy that keeps its scripts out.
import { startAgent, type MailFrameAgent } from './agent'
import type { FrameMessage, HostMessage } from './protocol'

// The comment ahead of this script names the document: messages of one that was
// replaced in the same frame must not pass for the next one's.
const frame = document.firstChild?.nodeValue ?? ''
let agent: MailFrameAgent | undefined

// Only the app frames a mail (frame-ancestors, X-Frame-Options), and its origin
// can be a custom scheme's: no target to name.
const send = (message: FrameMessage) => window.parent.postMessage({ frame, message }, '*')

window.addEventListener('message', (event) => {
  if (event.source !== window.parent || event.data?.frame !== frame) return
  agent?.receive(event.data.message as HostMessage)
})

const start = () => (agent ??= startAgent(document, send))
if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start, { once: true })
else start()
