// On the multi-user gateway a worker watches no folder (no IMAP IDLE): new
// mail reaches the page only when it asks. The user's tabs share when one of
// them last asked (each sync's news reaches them all through the event
// stream), so one asks every minute while any is shown, and a tab shown again
// after a while away asks at once. A hidden tab asks nothing, starting no
// worker on the server.

export const GATEWAY_POLL_MS = 60_000
const CHECK_MS = 15_000
const RETURN_MS = 30_000
const LAST_SYNC_KEY = 'meron.gatewayLastSync'

type PollDocument = Pick<Document, 'visibilityState' | 'addEventListener' | 'removeEventListener'>
type PollStorage = Pick<Storage, 'getItem' | 'setItem'>

export function startGatewayPolling(
  sync: () => void,
  doc: PollDocument = document,
  storage: PollStorage | null = safeLocalStorage(),
  now: () => number = Date.now,
) {
  // The app syncs as it starts (useAppEffects): the first poll is a minute on.
  let ownLast = now()
  const lastSync = () => Math.max(ownLast, Number(storage?.getItem(LAST_SYNC_KEY)) || 0)
  const syncIfDue = (due: number) => {
    if (doc.visibilityState !== 'visible' || now() - lastSync() < due) return
    ownLast = now()
    try {
      storage?.setItem(LAST_SYNC_KEY, String(ownLast))
    } catch {
      // Storage full or off: this tab keeps its own time.
    }
    sync()
  }
  const timer = setInterval(() => syncIfDue(GATEWAY_POLL_MS), CHECK_MS)
  const onVisibility = () => syncIfDue(RETURN_MS)
  doc.addEventListener('visibilitychange', onVisibility)
  return () => {
    clearInterval(timer)
    doc.removeEventListener('visibilitychange', onVisibility)
  }
}

function safeLocalStorage(): Storage | null {
  try {
    return localStorage
  } catch {
    return null
  }
}
