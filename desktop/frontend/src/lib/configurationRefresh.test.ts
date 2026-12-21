import { afterEach, expect, test } from 'bun:test'
import { configurationRefresh } from './configurationRefresh'
import { settings$, WRITE_SESSION } from '../states/settings'
import { accounts$ } from '../states/accounts'
import type { Account } from '../types'

// These tests drive the shared settings observable, so put the values they
// touch back or later test files inherit them.
const pristine = {
  spellCheck: settings$.spellCheck.get(),
  threadListWidth: settings$.threadListWidth.get(),
  language: settings$.language.get(),
  signature: settings$.signature.get(),
}

afterEach(() => {
  settings$.spellCheck.set(pristine.spellCheck)
  settings$.threadListWidth.set(pristine.threadListWidth)
  settings$.language.set(pristine.language)
  settings$.signature.set(pristine.signature)
  accounts$.set([])
})

test('configuration refresh only hydrates changed keys and ignores unrelated stale prefs', async () => {
  const calls: any[] = []
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          calls.push({ command, payload })
          if (command === 'account.list') return { accounts: [] }
          return { prefs: { signature: 'new signature', thread_list_width: 100, custom_themes: [] } }
        },
      },
    },
  }
  settings$.threadListWidth.set(420)
  settings$.language.set('ja')
  const refresh = configurationRefresh()
  await refresh.refresh({ keys: ['signature'] })
  expect(settings$.threadListWidth.get()).toBe(420)
  expect(settings$.signature.get()).toBe('new signature')
  expect(settings$.language.get()).toBe('ja')
  expect(calls.some((call) => call.command === 'account.list')).toBe(false)
  expect(calls.find((call) => call.command === 'app.prefsGet')?.payload).toEqual({ keys: ['signature'] })
  calls.length = 0
  await refresh.refresh()
  expect(settings$.language.get()).toBe('ja')
  expect(calls.some((call) => call.command === 'app.prefsGet')).toBe(false)
  refresh.dispose()
})

test('missing prefs are harmless', async () => {
  ;(window as any).go = {
    main: { App: { Invoke: async (command: string) => (command === 'account.list' ? { accounts: [] } : {}) } },
  }
  const refresh = configurationRefresh()
  await refresh.refresh({ keys: ['signature'] })
  refresh.dispose()
})

test('an engine restart cannot empty existing accounts and settings refresh independently', async () => {
  const account = { id: 'existing', email: 'existing@example.com' } as Account
  accounts$.set([account])
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string) => {
          if (command === 'account.list') return { accounts: [] }
          return { prefs: { spell_check: false } }
        },
      },
    },
  }
  const refresh = configurationRefresh()
  await refresh.refresh()
  expect(accounts$.get()).toEqual([account])
  ;(window as any).go.main.App.Invoke = async (command: string) => {
    if (command === 'account.list') throw new Error('engine unavailable')
    return { prefs: { spell_check: false } }
  }
  settings$.spellCheck.set(true)
  await refresh.refresh({ keys: ['spell_check'] })
  expect(settings$.spellCheck.get()).toBe(false)
  expect(accounts$.get()).toEqual([account])
  refresh.dispose()
})

test('does not read back its own setting writes over newer local edits', async () => {
  let reads = 0
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string) => {
          if (command === 'app.prefsGet') reads++
          return { prefs: { signature: 'older text' } }
        },
      },
    },
  }
  const refresh = configurationRefresh()
  settings$.signature.set('newer local text')
  await refresh.refresh({ keys: ['signature'], session: WRITE_SESSION })
  expect(reads).toBe(0)
  expect(settings$.signature.peek()).toBe('newer local text')
  await refresh.refresh({ keys: ['signature'], session: 'another-window' })
  expect(reads).toBe(1)
  expect(settings$.signature.peek()).toBe('older text')
  refresh.dispose()
})

test('a setting edited here while the read is out keeps the edit', async () => {
  let answer: ((value: unknown) => void) | null = null
  ;(window as any).go = {
    main: {
      App: {
        Invoke: (command: string) =>
          command === 'app.prefsGet' ? new Promise((resolve) => (answer = resolve)) : Promise.resolve({ ok: true }),
      },
    },
  }
  settings$.signature.set('before')
  const refresh = configurationRefresh()
  const read = refresh.refresh({ keys: ['signature'] })
  while (!answer) await new Promise((resolve) => setTimeout(resolve, 1))
  // Edited here while the read is out: written as the user typed it.
  settings$.signature.set('typed here')
  ;(answer as (value: unknown) => void)({ prefs: { signature: 'from another device' } })
  await read
  expect(settings$.signature.get()).toBe('typed here')
  refresh.dispose()
})

test('a read waits for a write of the setting already sent', async () => {
  const order: string[] = []
  let landed: (value: unknown) => void = () => {}
  ;(window as any).go = {
    main: {
      App: {
        Invoke: (command: string, payload: any) => {
          order.push(command)
          if (command === 'app.prefsSet') return new Promise((resolve) => (landed = resolve))
          if (command === 'app.prefsGet') return Promise.resolve({ prefs: { signature: payload.keys && 'typed here' } })
          return Promise.resolve({ ok: true })
        },
      },
    },
  }
  settings$.signature.set('typed here')
  const refresh = configurationRefresh()
  const read = refresh.refresh({ keys: ['signature'] })
  await new Promise((resolve) => setTimeout(resolve, 10))
  expect(order).not.toContain('app.prefsGet')
  landed({ ok: true })
  await read
  expect(order.indexOf('app.prefsGet')).toBeGreaterThan(order.indexOf('app.prefsSet'))
  expect(settings$.signature.get()).toBe('typed here')
  refresh.dispose()
})
