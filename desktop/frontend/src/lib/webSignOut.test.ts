import { afterAll, beforeEach, expect, it } from 'bun:test'
import { installWebSignOut, signOutEverywhere } from './webSignOut'

// Another Meron tab of the same browser.
const other = new BroadcastChannel('meron-sign-out')
const heard: string[] = []
let answer: (() => void) | null = null
other.onmessage = ({ data }) => {
  heard.push(data.type)
  if (data.type === 'save') answer?.()
}
installWebSignOut()

const realFetch = globalThis.fetch
let server: 'up' | 'down' | 'error' | 'answer lost' = 'up'
const requests: string[] = []
afterAll(() => {
  globalThis.fetch = realFetch
})

const delivered = () => new Promise((resolve) => setTimeout(resolve, 50))
const never = () => Promise.reject(new Error('should not ask'))
const otherTabSaves = (ok: boolean) => () => {
  other.postMessage({ type: 'saving', tab: 'other' })
  setTimeout(() => other.postMessage({ type: 'saved', tab: 'other', ok, drafts: [] }), 700)
}

beforeEach(() => {
  heard.length = 0
  requests.length = 0
  answer = null
  server = 'up'
  globalThis.fetch = (async (path: string) => {
    requests.push(path)
    if (server === 'down') throw new TypeError('unreachable')
    if (server === 'error') return { ok: false, status: 502 }
    if (server === 'answer lost' && path === '/sign-out') throw new TypeError('connection reset')
    return path === '/sign-out' ? { ok: true, redirected: true, status: 200 } : { ok: false, status: 401 }
  }) as unknown as typeof fetch
})

it('stays signed in, in every tab, when the server does not end the session', async () => {
  for (server of ['down', 'error'] as const) {
    heard.length = 0
    expect(await signOutEverywhere(never)).toBe('failed')
    await delivered()
    expect(heard).toEqual(['save', 'stay'])
    expect(document.body.inert).toBe(false)
  }
})

it('asks before losing a draft another tab could not save, holding that tab meanwhile', async () => {
  answer = otherTabSaves(false)
  const asked = async () => {
    await delivered()
    expect(heard).toEqual(['save'])
    expect(document.body.inert).toBe(false)
    return false
  }
  expect(await signOutEverywhere(asked)).toBe('stayed')
  await delivered()
  expect(heard).toEqual(['save', 'stay'])
  expect(requests).toEqual([])
})

it('leaves when the session ended though the answer got lost', async () => {
  server = 'answer lost'
  expect(await signOutEverywhere(never)).toBe('left')
  await delivered()
  expect(requests).toEqual(['/sign-out', '/'])
  expect(heard).toEqual(['save', 'leave'])
})

it('waits for the other tabs to save, then takes them along once signed out', async () => {
  answer = otherTabSaves(true)
  expect(await signOutEverywhere(never)).toBe('left')
  await delivered()
  expect(requests).toEqual(['/sign-out'])
  expect(heard).toEqual(['save', 'leave'])
  // Nothing more can be typed while the page is on its way out.
  expect(document.body.inert).toBe(true)
})
