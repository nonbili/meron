// The desktop app's window keeps one localStorage (open tabs, the board,
// drafts, settings) whichever profile is open: this computer's mail, or a
// Meron server's. Before anything reads it, the page makes sure the storage
// is the open profile's: if it holds another's, that one is handed to the
// app to keep and the open profile's taken back. Go names the open profile in
// the page (server_session.go); a page without the name (the web version,
// the gateway) has one profile and is left alone.

const marker = 'meron.profile'
const local = 'local'
const swapping = 'swapping:'
export const profileStoragePath = '/_meron/profile-storage'
export const profilePagePath = '/_meron/profile'

export type OpenedProfile = {
  id: string
  kind: 'local' | 'server'
  name?: string
  notice?: { kind: 'signed_out' | 'could_not_open'; profile: string; server: string }
}

let opened: OpenedProfile | null = null

/** What Go told the page as it opened, once holdStorageForProfile has run. */
export const openedProfile = () => opened

/** The profile Go opened the page on, or null where there is only one. */
export function openProfile(doc: Document = document): string | null {
  return doc.querySelector('meta[name="meron-profile"]')?.getAttribute('content') || null
}

/** Whether the desktop app has a Meron server's profile open. */
export function onServerProfile(doc: Document = document): boolean {
  const profile = openProfile(doc)
  return profile !== null && profile !== local
}

/** The main window's page: the others name their window in the address. */
export function isMainWindow(search: string): boolean {
  const query = new URLSearchParams(search)
  return !['threadWindow', 'compose', 'eml', 'source'].some((name) => query.has(name))
}

type Fetch = (input: string, init?: RequestInit) => Promise<Response>

function snapshot(storage: Storage): Record<string, string> {
  const items: Record<string, string> = {}
  for (let i = 0; i < storage.length; i++) {
    const key = storage.key(i)
    if (key === null || key === marker) continue
    const value = storage.getItem(key)
    if (value !== null) items[key] = value
  }
  return items
}

function storageURL(profile: string) {
  return `${profileStoragePath}?profile=${encodeURIComponent(profile)}`
}

/**
 * What came of opening: the page may start (ready), or should load again,
 * its profile having changed as it loaded (reload), or can't start on
 * another profile's storage, which it keeps as it was (failed).
 */
export type ProfileOpening = 'ready' | 'reload' | 'failed'

/**
 * Makes the storage the open profile's, as Go tells it as the page opens.
 * Nothing is cleared until what it holds is kept.
 */
export async function holdStorageForProfile(
  doc: Document = document,
  storage: Storage = localStorage,
  fetchFn: Fetch = (input, init) => fetch(input, init),
  search: string = window.location.search,
): Promise<ProfileOpening> {
  const named = openProfile(doc)
  if (!named) return 'ready'
  const headers = { 'Content-Type': 'application/json', 'X-Meron-Request': '1' }
  // The page tells Go it opens before anything else: until then, Go
  // answers nothing of a profile that has ended for the page before it.
  try {
    const query = new URLSearchParams({ profile: named })
    if (isMainWindow(search)) query.set('main', '1')
    const answer = await fetchFn(`${profilePagePath}?${query}`, { headers, credentials: 'same-origin' })
    if (!answer.ok) throw new Error(`opening: ${answer.status}`)
    opened = (await answer.json()) as OpenedProfile
  } catch (error) {
    console.error('profile', error)
    return 'failed'
  }
  // Ended or opened as the page loaded: the page Go serves now is another.
  if (opened.id !== named) return 'reload'
  const want = opened.id
  const swap = async () => {
    const held = storage.getItem(marker) || local
    if (held === want) return
    // A swap cut short holds part of a profile: the app has it all still.
    if (!held.startsWith(swapping)) {
      const kept = await fetchFn(storageURL(held), {
        method: 'PUT',
        headers,
        credentials: 'same-origin',
        body: JSON.stringify({ items: snapshot(storage) }),
      })
      if (!kept.ok) throw new Error(`keeping ${held}'s storage: ${kept.status}`)
    }
    const answer = await fetchFn(storageURL(want), { headers, credentials: 'same-origin' })
    if (!answer.ok) throw new Error(`taking ${want}'s storage: ${answer.status}`)
    const { items } = (await answer.json()) as { items?: Record<string, string> }
    // Marked first, and kept as the rest goes: a swap cut short anywhere
    // here is known for one, and taken again.
    const others = Object.keys(snapshot(storage))
    try {
      storage.setItem(marker, swapping + want)
    } catch {
      // Full: what it holds is the app's now, so it goes first.
      for (const key of others) storage.removeItem(key)
      storage.setItem(marker, swapping + want)
    }
    for (const key of others) storage.removeItem(key)
    for (const [key, value] of Object.entries(items ?? {})) {
      if (typeof value === 'string') storage.setItem(key, value)
    }
    storage.setItem(marker, want)
  }
  try {
    if (storage.getItem(marker) === want || (!storage.getItem(marker) && want === local)) return 'ready'
    // One window at a time: two opening together would each keep the other's.
    const locks = (navigator as Navigator & { locks?: LockManager }).locks
    if (locks) await locks.request('meron.profileStorage', swap)
    else await swap()
    return 'ready'
  } catch (error) {
    // Not started on another profile's storage, nor on part of this one's.
    console.error('profile storage', error)
    return 'failed'
  }
}
