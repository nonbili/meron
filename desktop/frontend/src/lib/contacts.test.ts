import { afterEach, expect, it } from 'bun:test'
import { splitAddressList } from './address'
import { formatContact, suggestContacts } from './contacts'
import { settings$ } from '../states/settings'

afterEach(() => settings$.suggestContactsFrom.set('everyone'))

it('quotes display names that would otherwise split the address list', () => {
  expect(formatContact({ name: 'Aki', addr: 'aki@example.com' })).toBe('Aki <aki@example.com>')
  expect(formatContact({ name: '', addr: 'aki@example.com' })).toBe('aki@example.com')
  const jane = formatContact({ name: 'Doe, Jane', addr: 'jane@example.com' })
  expect(jane).toBe('"Doe, Jane" <jane@example.com>')
  expect(splitAddressList(`${jane}, bob@example.com`)).toEqual([jane, 'bob@example.com'])
  expect(formatContact({ name: 'Say "hi"', addr: 'hi@example.com' })).toBe('"Say \\"hi\\"" <hi@example.com>')
})

it('asks for the addresses from mail the setting names', async () => {
  const asked: Record<string, unknown>[] = []
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (method: string, params: Record<string, unknown>) => {
          if (method === 'mail.suggestContacts') asked.push(params)
          return { contacts: [] }
        },
      },
    },
  }
  await suggestContacts('acct', 'ad')
  settings$.suggestContactsFrom.set('written')
  await suggestContacts('acct', 'ad')
  settings$.suggestContactsFrom.set('none')
  await suggestContacts('acct', 'ad')
  expect(asked.map((params) => params.from)).toEqual(['everyone', 'written', 'none'])
})
