import { afterEach, expect, it } from 'bun:test'
import {
  holdStorageForProfile,
  isMainWindow,
  onServerProfile,
  openedProfile,
  openProfile,
  profilePagePath,
  profileStoragePath,
} from './profileStorage'

class MemoryStorage implements Storage {
  private items = new Map<string, string>()
  failOnSet: string | null = null
  get length() {
    return this.items.size
  }
  clear() {
    this.items.clear()
  }
  getItem(key: string) {
    return this.items.get(key) ?? null
  }
  key(index: number) {
    return [...this.items.keys()][index] ?? null
  }
  removeItem(key: string) {
    this.items.delete(key)
  }
  setItem(key: string, value: string) {
    if (key === this.failOnSet) throw new Error('quota')
    this.items.set(key, value)
  }
  entries() {
    return Object.fromEntries(this.items)
  }
}

/** The app's side: each profile's storage, as it keeps them. */
function fakeApp(
  kept: Record<string, Record<string, string>>,
  failPut = false,
  notice?: unknown,
  opensOn?: string,
  openFails = false,
) {
  const calls: string[] = []
  const fetchFn = async (input: string, init?: RequestInit) => {
    const url = new URL(input, 'http://wails.localhost')
    expect((init?.headers as Record<string, string>)['X-Meron-Request']).toBe('1')
    if (url.pathname === profilePagePath) {
      calls.push('open')
      expect(url.searchParams.get('profile')).toBe(openProfile(document))
      expect(url.searchParams.get('main')).toBe('1')
      if (openFails) return new Response('no', { status: 500 })
      const id = opensOn ?? openProfile(document)
      return new Response(JSON.stringify({ id, kind: id === 'local' ? 'local' : 'server', notice }))
    }
    expect(url.pathname).toBe(profileStoragePath)
    const profile = url.searchParams.get('profile')!
    const method = init?.method ?? 'GET'
    calls.push(`${method} ${profile}`)
    if (method === 'PUT') {
      if (failPut) return new Response('no', { status: 500 })
      kept[profile] = JSON.parse(String(init!.body)).items
      return new Response(null, { status: 204 })
    }
    return new Response(JSON.stringify({ items: kept[profile] ?? {} }))
  }
  return { calls, fetchFn }
}

function pageOn(profile: string | null) {
  document.head.innerHTML = profile === null ? '' : `<meta name="meron-profile" content="${profile}">`
  return document
}

afterEach(() => {
  document.head.innerHTML = ''
})

it('names the profile Go opened the page on', () => {
  expect(openProfile(pageOn(null))).toBeNull()
  expect(onServerProfile(pageOn(null))).toBe(false)
  expect(onServerProfile(pageOn('local'))).toBe(false)
  expect(onServerProfile(pageOn('server-0123456789abcdef'))).toBe(true)
})

it("leaves this computer's storage alone until a server profile opens", async () => {
  const storage = new MemoryStorage()
  storage.setItem('meron.tabs', '["inbox"]')
  const app = fakeApp({})
  await holdStorageForProfile(pageOn('local'), storage, app.fetchFn)
  await holdStorageForProfile(pageOn(null), storage, app.fetchFn)
  expect(app.calls).toEqual(['open'])
  expect(storage.entries()).toEqual({ 'meron.tabs': '["inbox"]' })
})

it("keeps the storage it holds and takes back the open profile's", async () => {
  const storage = new MemoryStorage()
  storage.setItem('meron.tabs', '["inbox"]')
  const kept: Record<string, Record<string, string>> = { 'server-a': { 'meron.tabs': '["studio"]' } }
  const app = fakeApp(kept)

  await holdStorageForProfile(pageOn('server-a'), storage, app.fetchFn)
  expect(kept.local).toEqual({ 'meron.tabs': '["inbox"]' })
  expect(storage.entries()).toEqual({ 'meron.tabs': '["studio"]', 'meron.profile': 'server-a' })

  // Opened again on it: nothing to do.
  await holdStorageForProfile(pageOn('server-a'), storage, app.fetchFn)
  expect(app.calls).toEqual(['open', 'PUT local', 'GET server-a', 'open'])

  storage.setItem('meron.tabs', '["studio","sent"]')
  await holdStorageForProfile(pageOn('local'), storage, app.fetchFn)
  expect(kept['server-a']).toEqual({ 'meron.tabs': '["studio","sent"]' })
  expect(storage.entries()).toEqual({ 'meron.tabs': '["inbox"]', 'meron.profile': 'local' })
})

it("doesn't clear what it holds when the app can't keep it", async () => {
  const storage = new MemoryStorage()
  storage.setItem('meron.tabs', '["inbox"]')
  const app = fakeApp({ 'server-a': { 'meron.tabs': '["studio"]' } }, true)
  expect(await holdStorageForProfile(pageOn('server-a'), storage, app.fetchFn)).toBe('failed')
  expect(storage.entries()).toEqual({ 'meron.tabs': '["inbox"]' })
})

it("doesn't keep a swap cut short over the profile it was taking", async () => {
  const storage = new MemoryStorage()
  storage.setItem('meron.tabs', '["inbox"]')
  const kept: Record<string, Record<string, string>> = { 'server-a': { 'meron.tabs': '["studio"]', big: 'x' } }
  const app = fakeApp(kept)
  storage.failOnSet = 'big'
  await holdStorageForProfile(pageOn('server-a'), storage, app.fetchFn)
  expect(storage.getItem('meron.profile')).toBe('swapping:server-a')

  // Next time, the app's copy is taken again, and not written over.
  storage.failOnSet = null
  await holdStorageForProfile(pageOn('server-a'), storage, app.fetchFn)
  expect(app.calls).toEqual(['open', 'PUT local', 'GET server-a', 'open', 'GET server-a'])
  expect(storage.entries()).toEqual({ 'meron.tabs': '["studio"]', big: 'x', 'meron.profile': 'server-a' })
  expect(kept['server-a']).toEqual({ 'meron.tabs': '["studio"]', big: 'x' })
})

it('tells Go the page opens, and keeps what Go told it', async () => {
  const notice = { kind: 'signed_out', profile: 'server-a', server: 'Studio mail' }
  const app = fakeApp({}, false, notice)
  await holdStorageForProfile(pageOn('server-a'), new MemoryStorage(), app.fetchFn)
  expect(app.calls[0]).toBe('open')
  expect(openedProfile()?.notice).toEqual(notice as never)
})

it('loads again when its profile changed as it loaded', async () => {
  const storage = new MemoryStorage()
  storage.setItem('meron.tabs', '["studio"]')
  storage.setItem('meron.profile', 'server-a')
  // The page says server-a, but the server signed the app out meanwhile.
  const app = fakeApp({}, false, undefined, 'local')
  expect(await holdStorageForProfile(pageOn('server-a'), storage, app.fetchFn)).toBe('reload')
  expect(app.calls).toEqual(['open'])
  expect(storage.getItem('meron.tabs')).toBe('["studio"]')
})

it("doesn't start without telling Go it opens", async () => {
  const storage = new MemoryStorage()
  const app = fakeApp({}, false, undefined, undefined, true)
  expect(await holdStorageForProfile(pageOn('local'), storage, app.fetchFn)).toBe('failed')
  expect(await holdStorageForProfile(pageOn(null), storage, app.fetchFn)).toBe('ready')
})

it('tells the main window from the others', () => {
  expect(isMainWindow('')).toBe(true)
  expect(isMainWindow('?x=1')).toBe(true)
  for (const search of ['?threadWindow=a', '?compose=standalone', '?eml=b', '?source=c']) {
    expect(isMainWindow(search)).toBe(false)
  }
})

it('keeps its marker through a swap cut short as it clears', async () => {
  const storage = new MemoryStorage()
  storage.setItem('meron.tabs', '["inbox"]')
  const app = fakeApp({ 'server-a': { 'meron.tabs': '["studio"]' } })
  const remove = storage.removeItem.bind(storage)
  let removed = 0
  storage.removeItem = (key: string) => {
    if (key === 'meron.profile') throw new Error('the marker went')
    if (++removed > 0) throw new Error('quit')
    remove(key)
  }
  expect(await holdStorageForProfile(pageOn('server-a'), storage, app.fetchFn, '')).toBe('failed')
  expect(storage.getItem('meron.profile')).toBe('swapping:server-a')
})

it('swaps a full storage', async () => {
  const storage = new MemoryStorage()
  storage.setItem('meron.tabs', '["inbox"]')
  const kept: Record<string, Record<string, string>> = { 'server-a': { 'meron.tabs': '["studio"]' } }
  const app = fakeApp(kept)
  const set = storage.setItem.bind(storage)
  storage.setItem = (key: string, value: string) => {
    if (key === 'meron.profile' && storage.getItem('meron.tabs') === '["inbox"]') throw new Error('quota')
    set(key, value)
  }
  expect(await holdStorageForProfile(pageOn('server-a'), storage, app.fetchFn, '')).toBe('ready')
  expect(kept.local).toEqual({ 'meron.tabs': '["inbox"]' })
  expect(storage.entries()).toEqual({ 'meron.tabs': '["studio"]', 'meron.profile': 'server-a' })
})
