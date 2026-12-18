import { afterEach, beforeEach, expect, it, jest } from 'bun:test'
import { GATEWAY_POLL_MS, startGatewayPolling } from './gatewayPoll'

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
