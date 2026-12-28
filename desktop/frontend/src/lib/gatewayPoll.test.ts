import { afterEach, beforeEach, describe, expect, it, jest, test } from 'bun:test'
import {
  ACCOUNT_CHANGED_EVENT,
  GATEWAY_POLL_MS,
  MAIL_CHANGED_EVENT,
  PREFS_CHANGED_EVENT,
  STREAM_OPENED_EVENT,
  startGatewayPolling,
  watchGatewayAccounts,
  watchGatewayMail,
  watchGatewayPrefs,
} from './gatewayPoll'

function fakeDocument(state: 'visible' | 'hidden') {
  const listeners = new Set<() => void>()
  return {
    visibilityState: state as DocumentVisibilityState,
    addEventListener: (_: string, listener: () => void) => listeners.add(listener),
    removeEventListener: (_: string, listener: () => void) => listeners.delete(listener),
    show() {
      this.visibilityState = 'visible'
      listeners.forEach((listener) => listener())
    },
    listeners,
  }
}

function fakeStorage() {
  const items = new Map<string, string>()
  return {
    getItem: (key: string) => items.get(key) ?? null,
    setItem: (key: string, value: string) => void items.set(key, value),
  }
}

beforeEach(() => jest.useFakeTimers())
afterEach(() => jest.useRealTimers())

it('syncs once a minute while shown, and not again right after a sync on return', () => {
  let time = 0
  let syncs = 0
  const doc = fakeDocument('visible')
  const stop = startGatewayPolling(
    () => syncs++,
    doc as any,
    fakeStorage(),
    () => time,
  )
  // Synced as the app started: nothing until a minute on.
  time = 45_000
  jest.advanceTimersByTime(45_000)
  expect(syncs).toBe(0)
  time = GATEWAY_POLL_MS
  jest.advanceTimersByTime(15_000)
  expect(syncs).toBe(1)
  // Shown again 40 s later: synced on return; the next check waits a minute
  // from then, not from the last tick.
  doc.visibilityState = 'hidden'
  time = 100_000
  doc.show()
  expect(syncs).toBe(2)
  time = 150_000
  jest.advanceTimersByTime(45_000)
  expect(syncs).toBe(2)
  time = 100_000 + GATEWAY_POLL_MS
  jest.advanceTimersByTime(15_000)
  expect(syncs).toBe(3)
  stop()
  expect(doc.listeners.size).toBe(0)
})

it('lets one of the user’s tabs sync for all', () => {
  let time = 0
  let syncs = 0
  const storage = fakeStorage()
  const a = startGatewayPolling(
    () => syncs++,
    fakeDocument('visible') as any,
    storage,
    () => time,
  )
  const b = startGatewayPolling(
    () => syncs++,
    fakeDocument('visible') as any,
    storage,
    () => time,
  )
  time = GATEWAY_POLL_MS
  jest.advanceTimersByTime(GATEWAY_POLL_MS)
  expect(syncs).toBe(1)
  a()
  b()
})

it('asks nothing while hidden', () => {
  let syncs = 0
  const stop = startGatewayPolling(
    () => syncs++,
    fakeDocument('hidden') as any,
    fakeStorage(),
    () => 1_000_000,
  )
  jest.advanceTimersByTime(5 * GATEWAY_POLL_MS)
  expect(syncs).toBe(0)
  stop()
})

describe('watchGatewayMail', () => {
  const listeners = new Map<string, (detail: unknown) => void>()
  const eventsOn = (name: string, listener: (detail: unknown) => void) => {
    listeners.set(name, listener)
    return () => listeners.delete(name)
  }

  test('syncs the account the gateway names, once across tabs', async () => {
    const synced: string[] = []
    const held = new Set<string>()
    const locks = {
      request: async (name: string, _options: unknown, callback: (lock: unknown) => Promise<void>) => {
        if (held.has(name)) return callback(null)
        held.add(name)
        try {
          await callback({ name })
        } finally {
          held.delete(name)
        }
      },
    } as any
    jest.useFakeTimers()
    const tab = () => {
      const stop = watchGatewayMail(eventsOn, (id) => synced.push(id), locks, fakeDocument('visible') as any)
      return { stop, hear: listeners.get(MAIL_CHANGED_EVENT)! }
    }
    const [first, second] = [tab(), tab()]
    const fire = (detail: unknown) => {
      first.hear(detail)
      second.hear(detail)
    }
    // Two tabs hearing the same event: the second finds the lock held.
    fire({ account_id: 'mail' })
    fire({ account_id: '' })
    fire(null)
    await Promise.resolve()
    expect(synced).toEqual(['mail'])
    jest.advanceTimersByTime(1_000)
    await Promise.resolve()
    await Promise.resolve()
    fire({ account_id: 'mail' })
    await Promise.resolve()
    expect(synced).toEqual(['mail', 'mail'])
    first.stop()
    second.stop()
    expect(listeners.has(MAIL_CHANGED_EVENT)).toBe(false)
    jest.useRealTimers()
  })

  test('syncs each folder someone changed, and once more when it changed meanwhile', async () => {
    const synced: (string | undefined)[] = []
    const held = new Set<string>()
    const locks = {
      request: async (name: string, _options: unknown, callback: (lock: unknown) => Promise<void>) => {
        if (held.has(name)) return callback(null)
        held.add(name)
        await callback({ name })
        held.delete(name)
      },
    } as any
    const stop = watchGatewayMail(eventsOn, (_, folder) => synced.push(folder), locks, fakeDocument('visible') as any)
    const fire = listeners.get(MAIL_CHANGED_EVENT)!
    const settle = async () => {
      for (let i = 0; i < 10; i++) await Promise.resolve()
    }
    fire({ account_id: 'mail', folders: ['INBOX', 'Archive'] })
    // The inbox's own watch is another lock.
    fire({ account_id: 'mail' })
    await settle()
    expect(synced).toEqual(['INBOX', 'Archive', undefined])
    fire({ account_id: 'mail', folders: ['INBOX'] })
    fire({ account_id: 'mail', folders: ['INBOX'] })
    await settle()
    expect(synced).toHaveLength(3)
    jest.advanceTimersByTime(1_000)
    await settle()
    expect(synced).toEqual(['INBOX', 'Archive', undefined, 'INBOX'])
    jest.advanceTimersByTime(1_000)
    await settle()
    expect(synced).toHaveLength(4)
    expect(held.size).toBe(0)
    stop()
  })

  test('syncs without Web Locks', () => {
    const synced: string[] = []
    watchGatewayMail(eventsOn, (id) => synced.push(id), null, fakeDocument('visible') as any)
    listeners.get(MAIL_CHANGED_EVENT)!({ account_id: 'mail' })
    expect(synced).toEqual(['mail'])
  })

  test('a hidden tab syncs once shown again', () => {
    const synced: string[] = []
    const doc = fakeDocument('hidden')
    watchGatewayMail(eventsOn, (id) => synced.push(id), null, doc as any)
    listeners.get(MAIL_CHANGED_EVENT)!({ account_id: 'mail' })
    listeners.get(MAIL_CHANGED_EVENT)!({ account_id: 'mail' })
    expect(synced).toEqual([])
    doc.show()
    expect(synced).toEqual(['mail'])
  })
})

describe('watchGatewayAccounts', () => {
  const listeners = new Map<string, (detail: unknown) => void>()
  const eventsOn = (name: string, listener: (detail: unknown) => void) => {
    listeners.set(name, listener)
    return () => listeners.delete(name)
  }

  test('reads the accounts again for each change the gateway names', () => {
    const reloads: string[][] = []
    const stop = watchGatewayAccounts(eventsOn, (ids) => reloads.push(ids), fakeDocument('visible') as any)
    const fire = listeners.get(ACCOUNT_CHANGED_EVENT)!
    fire({ account_id: 'mail-1' })
    fire({ account_id: '' })
    fire(null)
    expect(reloads).toEqual([['mail-1']])
    stop()
    expect(listeners.has(ACCOUNT_CHANGED_EVENT)).toBe(false)
  })

  test('a hidden tab reads them once shown again, all changes at once', () => {
    const reloads: string[][] = []
    const doc = fakeDocument('hidden')
    watchGatewayAccounts(eventsOn, (ids) => reloads.push(ids), doc as any)
    const fire = listeners.get(ACCOUNT_CHANGED_EVENT)!
    fire({ account_id: 'mail-1' })
    fire({ account_id: 'mail-2' })
    fire({ account_id: 'mail-1' })
    expect(reloads).toEqual([])
    doc.show()
    expect(reloads).toEqual([['mail-1', 'mail-2']])
    doc.show()
    expect(reloads).toEqual([['mail-1', 'mail-2']])
  })

  test('reads them each time the event stream opens, as changes sent while it was down are lost', () => {
    const reloads: string[][] = []
    const doc = fakeDocument('visible')
    watchGatewayAccounts(eventsOn, (ids) => reloads.push(ids), doc as any)
    listeners.get(STREAM_OPENED_EVENT)!({})
    expect(reloads).toEqual([[]])
  })

  test('a hidden tab reads them once shown again after the stream opened', () => {
    const reloads: string[][] = []
    const doc = fakeDocument('hidden')
    watchGatewayAccounts(eventsOn, (ids) => reloads.push(ids), doc as any)
    listeners.get(STREAM_OPENED_EVENT)!({})
    expect(reloads).toEqual([])
    doc.show()
    expect(reloads).toEqual([[]])
  })
})

describe('watchGatewayPrefs', () => {
  const listeners = new Map<string, (detail: unknown) => void>()
  const eventsOn = (name: string, listener: (detail: unknown) => void) => {
    listeners.set(name, listener)
    return () => listeners.delete(name)
  }

  test("reads the settings another session wrote, not this one's", () => {
    const reloads: (string[] | null)[] = []
    const stop = watchGatewayPrefs(eventsOn, (keys) => reloads.push(keys), 'mine', fakeDocument('visible') as any)
    const fire = listeners.get(PREFS_CHANGED_EVENT)!
    fire({ keys: ['show_real_avatars'], session: 'theirs' })
    fire({ keys: ['theme'], session: 'mine' })
    fire({ keys: [] })
    fire(null)
    expect(reloads).toEqual([['show_real_avatars']])
    stop()
    expect(listeners.has(PREFS_CHANGED_EVENT)).toBe(false)
    expect(listeners.has(STREAM_OPENED_EVENT)).toBe(false)
  })

  test('reads them all each time the event stream opens', () => {
    const reloads: (string[] | null)[] = []
    watchGatewayPrefs(eventsOn, (keys) => reloads.push(keys), 'mine', fakeDocument('visible') as any)
    listeners.get(STREAM_OPENED_EVENT)!({})
    expect(reloads).toEqual([null])
  })

  test('a hidden tab reads them once shown again: the keys written, or all after the stream opened', () => {
    const reloads: (string[] | null)[] = []
    const doc = fakeDocument('hidden')
    watchGatewayPrefs(eventsOn, (keys) => reloads.push(keys), 'mine', doc as any)
    listeners.get(PREFS_CHANGED_EVENT)!({ keys: ['theme'], session: 'theirs' })
    listeners.get(PREFS_CHANGED_EVENT)!({ keys: ['theme', 'density'], session: 'theirs' })
    expect(reloads).toEqual([])
    doc.show()
    expect(reloads).toEqual([['theme', 'density']])
    doc.show()
    expect(reloads).toEqual([['theme', 'density']])

    const again = fakeDocument('hidden')
    watchGatewayPrefs(eventsOn, (keys) => reloads.push(keys), 'mine', again as any)
    listeners.get(PREFS_CHANGED_EVENT)!({ keys: ['theme'], session: 'theirs' })
    listeners.get(STREAM_OPENED_EVENT)!({})
    again.show()
    expect(reloads).toEqual([['theme', 'density'], null])
  })
})
