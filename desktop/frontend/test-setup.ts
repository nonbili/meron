// Browser environment for `bun test`.
//
// Most of the suite is pure logic, but the parts worth testing hardest — the
// composer's autosave, the settings editors' ownership of what they save — are
// React wiring, and wiring only misbehaves once state, effects and unmounts are
// real. happy-dom gives those tests a DOM to render into; the pure-logic tests
// neither notice nor pay for it (registration is a few milliseconds).
import { GlobalRegistrator } from '@happy-dom/global-registrator'

if (!(globalThis as any).document) {
  GlobalRegistrator.register({ url: 'https://meron.test/' })
}

// React 19's `act` needs this to keep effect flushing deterministic; without it
// every render logs a warning about updates not wrapped in act().
;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

// happy-dom implements matchMedia, but not the query parsing settings.ts relies
// on at import time; a permissive stub keeps the theme bootstrap deterministic.
;(globalThis as any).matchMedia ??= () => ({
  matches: false,
  addEventListener: () => {},
  removeEventListener: () => {},
})

// Go's side of composer attachments (composer_media.go), answered in memory:
// a file the page uploads lands under a key, and /media/<key> serves it back.
// A test that stubs fetch itself replaces this.
{
  const staged = new Map<string, Blob>()
  const realFetch = globalThis.fetch
  let next = 0
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(
      typeof input === 'string' ? input : input instanceof URL ? input.href : input.url,
      location.href,
    )
    if (url.pathname === '/composer/upload' && init?.method === 'POST') {
      const body = (init.body as Blob | null) ?? new Blob()
      const name = url.searchParams.get('name') ?? ''
      const key = `staged-${++next}${name.includes('.') ? name.slice(name.lastIndexOf('.')) : ''}`
      staged.set(key, body)
      const mime = (init.headers as Record<string, string>)?.['Content-Type'] ?? 'application/octet-stream'
      return Response.json({ key, name, mime, size: body.size, digest: `digest-${key}` })
    }
    const key = url.pathname.startsWith('/media/') ? url.pathname.slice('/media/'.length) : ''
    if (staged.has(key)) return new Response(staged.get(key))
    return realFetch(input, init)
  }) as typeof fetch
}
