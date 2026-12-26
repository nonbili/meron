import { invoke } from '../lib/bridge'
import { threadWindowSession } from '../lib/windowSession'

/** Work this window has to finish before the app may quit: what is still to be
 * sent. The app asks for it with `app.quitting`, and goes once none is left
 * (`holdForUnsent` in quit_hold.go). Each has what finishes it at once. */
const holds = new Map<symbol, () => Promise<unknown>>()

let listening = false
function finishBeforeQuitting() {
  if (listening) return
  const eventsOn = (window as any).runtime?.EventsOn
  if (!eventsOn) return
  listening = true
  eventsOn('app.quitting', () => {
    for (const settle of new Set(holds.values())) void settle().catch(() => {})
  })
}

/** The report on its way, if any: the next waits for it, so that an older one
 * never arrives last. */
let reporting: Promise<unknown> | null = null
function report(failed = false) {
  const payload = { window: threadWindowSession, held: holds.size > 0, failed }
  const send = () => invoke('app.holdQuit', payload).catch(() => {})
  const sent: Promise<unknown> = (reporting ? reporting.then(send) : send()).finally(() => {
    if (reporting === sent) reporting = null
  })
  reporting = sent
}

/** Hold a quit until the returned function is called, with true when the work
 * failed: the app then stays open to say so. */
export function holdQuit(settle: () => Promise<unknown>): (failed?: boolean) => void {
  finishBeforeQuitting()
  const key = Symbol('quit hold')
  holds.set(key, settle)
  // Each: a quit that waited too long forgot the ones before.
  report()
  return (failed = false) => {
    if (holds.delete(key) && (holds.size === 0 || failed)) report(failed)
  }
}
