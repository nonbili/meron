import { observable } from '@legendapp/state'
import { invoke } from '../lib/bridge'

/** The other Meron app that has the store open, null when it didn't say. */
export type StoreInUse = { app: string | null }

// Set while the core waits for another Meron app (Meron for GNOME, say) to
// close, because that app has the store open; StoreInUseDialog says so.
export const storeInUse$ = observable<StoreInUse | null>(null)

function parse(detail: unknown): StoreInUse {
  const app = (detail as { app?: unknown } | null | undefined)?.app
  return { app: typeof app === 'string' && app.trim() ? app.trim() : null }
}

// The core starts before this window subscribes, so `core.inUse` may already
// have gone by: the status call covers that. `ready` means the other app
// closed and the store is ours; `core.fatal` that the core couldn't start.
export function watchStoreInUse() {
  const eventsOn = (window as any).runtime?.EventsOn
  if (!eventsOn) return
  let done = false
  const offInUse = eventsOn('core.inUse', (detail: unknown) => {
    if (!done) storeInUse$.set(parse(detail))
  })
  const offReady = eventsOn('ready', () => storeInUse$.set(null))
  const offFatal = eventsOn('core.fatal', () => storeInUse$.set(null))
  void invoke<{ inUse?: unknown }>('core.status')
    .then((status) => {
      if (!done && status.inUse) storeInUse$.set(parse(status.inUse))
    })
    .catch(() => {})
  return () => {
    done = true
    if (typeof offInUse === 'function') offInUse()
    if (typeof offReady === 'function') offReady()
    if (typeof offFatal === 'function') offFatal()
  }
}
