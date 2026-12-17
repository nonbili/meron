import { beforeEach, expect, it, mock } from 'bun:test'

const calls: unknown[][] = []
const opened: string[] = []
let serverMode = false
let listener: (event: { data: unknown }) => void
let unsubscribed = false
mock.module('@wailsio/runtime', () => ({
  Call: {
    ByName: (...args: unknown[]) => {
      calls.push(args)
      return Promise.resolve(args[1] === 'system.serverMode' ? serverMode : { ok: true })
    },
  },
  Events: {
    On: (_name: string, callback: typeof listener) => {
      listener = callback
      return () => {
        unsubscribed = true
      }
    },
  },
  Clipboard: { SetText: () => {} },
}))

const { installDesktopRuntime } = await import('./wails')

beforeEach(() => {
  calls.length = 0
  opened.length = 0
  serverMode = false
  window.open = ((url: string) => {
    opened.push(`browser:${url}`)
    return null
  }) as typeof window.open
})

it('calls the v3 service by its generated binding name', async () => {
  installDesktopRuntime()
  const result = await (window as any).go.main.App.Invoke('core.status', {})
  expect(result).toEqual({ ok: true })
  expect(calls).toContainEqual(['meron.desktopService.Invoke', 'core.status', {}])
})

it('unwraps event data and preserves the unsubscribe function', () => {
  installDesktopRuntime()
  let detail: unknown
  const off = (window as any).runtime.EventsOn('mail.synced', (data: unknown) => {
    detail = data
  })
  listener({ data: { account: 'test' } })
  expect(detail).toEqual({ account: 'test' })
  off()
  expect(unsubscribed).toBe(true)
})

it('opens links natively in the desktop app', async () => {
  installDesktopRuntime()
  await new Promise((resolve) => setTimeout(resolve, 0))
  ;(window as any).runtime.BrowserOpenURL('https://example.com/?a=1;b=$2')
  expect(calls).toContainEqual([
    'meron.desktopService.Invoke',
    'system.openURL',
    { url: 'https://example.com/?a=1;b=$2' },
  ])
  expect(opened).toEqual([])
})

it("opens links in the user's browser when served by a server build", async () => {
  serverMode = true
  installDesktopRuntime()
  await new Promise((resolve) => setTimeout(resolve, 0))
  ;(window as any).runtime.BrowserOpenURL('https://example.com')
  expect(opened).toEqual(['browser:https://example.com'])
})
