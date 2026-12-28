// On the multi-user gateway a worker watches no folder. The gateway idles on
// each account's INBOX itself while a page is open, and says so when mail
// arrives or goes (gateway.mailChanged): the page then syncs that account.
// Polling stays as the fallback, for a mail server without IDLE or a watch
// that can't connect. The user's tabs share when one of them last asked
// (each sync's news reaches them all through the event stream), so one asks
// every minute while any is shown, and a tab shown again after a while away
// asks at once. A hidden tab polls nothing, starting no worker on the server.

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

export const MAIL_CHANGED_EVENT = 'gateway.mailChanged'

type Locks = Pick<LockManager, 'request'>

/**
 * Syncs an account when the gateway says its INBOX changed. Every tab of the
 * user hears it; one shown syncs, the one that takes the lock first. A hidden
 * tab syncs once it is shown again, so mail arriving at a tab left in the
 * background neither starts a worker nor keeps the session alive. The polls
 * go on as they were: they cover the accounts no watch does.
 *
 * Someone else's change in a shared mailbox names its folders too: each is
 * synced on its own. Those come as fast as they work, so a change heard while
 * this tab holds the lock has it sync once more on letting go.
 */
export function watchGatewayMail(
  eventsOn: (name: string, listener: (detail: unknown) => void) => (() => void) | void,
  sync: (accountId: string, folder?: string) => void,
  locks: Locks | null = safeLocks(),
  doc: PollDocument = document,
) {
  const pending = new Map<string, () => void>()
  // By lock held here: whether its folder changed again since the sync began.
  const holding = new Map<string, boolean>()
  const syncOnce = (accountId: string, folder?: string) => {
    if (!locks) return sync(accountId, folder)
    const name = `meron.gatewayMailChanged.${accountId}${folder ? `#${folder}` : ''}`
    if (holding.has(name)) return void holding.set(name, true)
    void locks
      .request(name, { ifAvailable: true }, async (lock) => {
        if (!lock) return
        do {
          holding.set(name, false)
          sync(accountId, folder)
          // Held while the other tabs hear the same event, which reaches them
          // all at once, and let go well before the watch's next (it sends
          // at most one per account every 2s).
          await new Promise((resolve) => setTimeout(resolve, LOCK_HOLD_MS))
        } while (holding.get(name))
        holding.delete(name)
      })
      .catch(() => {
        holding.delete(name)
        sync(accountId, folder)
      })
  }
  const off = eventsOn(MAIL_CHANGED_EVENT, (detail) => {
    const { account_id: accountId, folders } = (detail ?? {}) as {
      account_id?: unknown
      folders?: unknown
    }
    if (typeof accountId !== 'string' || !accountId) return
    const named = Array.isArray(folders) ? folders.filter((folder): folder is string => !!folder) : []
    for (const folder of named.length ? named : [undefined]) {
      if (doc.visibilityState === 'visible') syncOnce(accountId, folder)
      else pending.set(`${accountId}#${folder ?? ''}`, () => syncOnce(accountId, folder))
    }
  })
  const onVisibility = () => {
    if (doc.visibilityState !== 'visible') return
    for (const syncIt of pending.values()) syncIt()
    pending.clear()
  }
  doc.addEventListener('visibilitychange', onVisibility)
  return () => {
    if (typeof off === 'function') off()
    doc.removeEventListener('visibilitychange', onVisibility)
  }
}

const LOCK_HOLD_MS = 1_000

export const ACCOUNT_CHANGED_EVENT = 'gateway.accountChanged'
export const STREAM_OPENED_EVENT = 'gateway.streamOpened'

/**
 * Reads the accounts again when the gateway says one was added, reconnected
 * or removed, from this page or any other of the user's, and each time the
 * event stream opens: a change sent while it was down is lost, so the read
 * then names none, and the reload tells what changed from the list it has.
 * Each tab keeps its own list, so each reads it; a hidden tab waits until it
 * is shown, the changes meanwhile read at once.
 */
export function watchGatewayAccounts(
  eventsOn: (name: string, listener: (detail: unknown) => void) => (() => void) | void,
  reload: (accountIds: string[]) => void,
  doc: PollDocument = document,
) {
  const pending = new Set<string>()
  let missed = false
  const reloadWhenShown = (accountIds: string[]) => {
    if (doc.visibilityState !== 'visible') {
      for (const id of accountIds) pending.add(id)
      missed = true
      return
    }
    reload(accountIds)
  }
  const offChanged = eventsOn(ACCOUNT_CHANGED_EVENT, (detail) => {
    const accountId = (detail as { account_id?: unknown } | null)?.account_id
    if (typeof accountId !== 'string' || !accountId) return
    reloadWhenShown([accountId])
  })
  const offOpened = eventsOn(STREAM_OPENED_EVENT, () => reloadWhenShown([]))
  const onVisibility = () => {
    if (doc.visibilityState !== 'visible' || !missed) return
    const accountIds = [...pending]
    pending.clear()
    missed = false
    reload(accountIds)
  }
  doc.addEventListener('visibilitychange', onVisibility)
  return () => {
    if (typeof offChanged === 'function') offChanged()
    if (typeof offOpened === 'function') offOpened()
    doc.removeEventListener('visibilitychange', onVisibility)
  }
}

export const PREFS_CHANGED_EVENT = 'gateway.prefsChanged'

/**
 * Reads settings again when the gateway says one was written, from another
 * page or device of the user's (this page's own writes, by its session, it
 * has already), and all of them each time the event stream opens: a write
 * sent while it was down is lost. A hidden tab waits until it is shown, the
 * keys meanwhile read at once; null is all of them.
 */
export function watchGatewayPrefs(
  eventsOn: (name: string, listener: (detail: unknown) => void) => (() => void) | void,
  reload: (keys: string[] | null) => void,
  ownSession: string,
  doc: PollDocument = document,
) {
  const pending = new Set<string>()
  let all = false
  const reloadWhenShown = (keys: string[] | null) => {
    if (doc.visibilityState === 'visible') return reload(keys)
    if (keys) for (const key of keys) pending.add(key)
    else all = true
  }
  const offChanged = eventsOn(PREFS_CHANGED_EVENT, (detail) => {
    const { keys, session } = (detail ?? {}) as { keys?: unknown; session?: unknown }
    if (session === ownSession || !Array.isArray(keys)) return
    const named = keys.filter((key): key is string => typeof key === 'string' && key !== '')
    if (named.length) reloadWhenShown(named)
  })
  const offOpened = eventsOn(STREAM_OPENED_EVENT, () => reloadWhenShown(null))
  const onVisibility = () => {
    if (doc.visibilityState !== 'visible' || (!all && pending.size === 0)) return
    const keys = all ? null : [...pending]
    all = false
    pending.clear()
    reload(keys)
  }
  doc.addEventListener('visibilitychange', onVisibility)
  return () => {
    if (typeof offChanged === 'function') offChanged()
    if (typeof offOpened === 'function') offOpened()
    doc.removeEventListener('visibilitychange', onVisibility)
  }
}

function safeLocks(): Locks | null {
  try {
    return typeof navigator !== 'undefined' && navigator.locks ? navigator.locks : null
  } catch {
    return null
  }
}

function safeLocalStorage(): Storage | null {
  try {
    return localStorage
  } catch {
    return null
  }
}
