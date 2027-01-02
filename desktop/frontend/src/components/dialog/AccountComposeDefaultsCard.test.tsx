import { afterEach, beforeEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { useValue } from '@legendapp/state/react'
import { accounts$ } from '../../states/accounts'
import { testAccount } from '../../test/account'
import { AccountComposeDefaultsCard } from './AccountComposeDefaultsCard'

const calls: any[] = []

beforeEach(() => {
  calls.length = 0
  accounts$.set([testAccount({ id: 'work' })])
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: unknown) => {
          if (command === 'account.setComposeDefaults') calls.push(payload)
          return {}
        },
      },
    },
  }
})
afterEach(cleanup)

function Card() {
  return <AccountComposeDefaultsCard account={useValue(accounts$)[0]} />
}

it('saves the finished addresses when a field is left, and clears them', async () => {
  render(<Card />)
  const cc = screen.getByLabelText('Cc')
  for (const value of ['ada@example.co', 'ada@example.com', 'ada@example.com, gra']) {
    fireEvent.change(cc, { target: { value } })
  }
  expect(calls).toEqual([])
  fireEvent.blur(cc)
  await waitFor(() => expect(calls).toEqual([{ id: 'work', from: '', reply_to: '', cc: 'ada@example.com', bcc: '' }]))
  expect((cc as HTMLInputElement).value).toBe('ada@example.com, gra')

  fireEvent.change(cc, { target: { value: 'ada@example.com, grace, ' } })
  fireEvent.blur(cc)
  expect(calls).toHaveLength(1)
  expect(screen.getByLabelText('Cc').closest('[title]')).not.toBeNull()

  fireEvent.change(cc, { target: { value: '' } })
  fireEvent.blur(cc)
  await waitFor(() => expect(calls.at(-1)).toEqual({ id: 'work', from: '', reply_to: '', cc: '', bcc: '' }))
  expect(accounts$[0].compose_defaults.peek()).toBeNull()
})

it('saves what was typed when the settings close', async () => {
  const { unmount } = render(<Card />)
  fireEvent.change(screen.getByLabelText('Bcc'), { target: { value: 'archive@example.com' } })
  unmount()
  await waitFor(() =>
    expect(calls).toEqual([{ id: 'work', from: '', reply_to: '', cc: '', bcc: 'archive@example.com' }]),
  )
})

it('shows the saved addresses again when a change fails', async () => {
  accounts$[0].compose_defaults.set({ from: '', reply_to: '', cc: '', bcc: 'archive@example.com' })
  ;(window as any).go.main.App.Invoke = async () => Promise.reject(new Error('unavailable'))
  render(<Card />)
  const bcc = screen.getByLabelText('Bcc') as HTMLInputElement
  fireEvent.change(bcc, { target: { value: '' } })
  expect(bcc.value).toBe('')
  fireEvent.blur(bcc)
  await waitFor(() => expect(bcc.value).toBe('archive@example.com'))
  expect(accounts$[0].compose_defaults.bcc.peek()).toBe('archive@example.com')
})

it('leaves alone what changed elsewhere while it was open', async () => {
  accounts$[0].compose_defaults.set({ from: '', reply_to: '', cc: '', bcc: 'archive@example.com' })
  const { unmount } = render(<Card />)
  act(() => accounts$[0].compose_defaults.set({ from: '', reply_to: 'team@example.com', cc: '', bcc: '' }))
  expect((screen.getByLabelText('Bcc') as HTMLInputElement).value).toBe('')

  fireEvent.change(screen.getByLabelText('Cc'), { target: { value: 'ada@example.com' } })
  unmount()
  await waitFor(() =>
    expect(calls).toEqual([{ id: 'work', from: '', reply_to: 'team@example.com', cc: 'ada@example.com', bcc: '' }]),
  )

  render(<Card />).unmount()
  expect(calls).toHaveLength(1)
})

it('offers the aliases as the From, and keeps the one picked when an address changes', async () => {
  accounts$[0].assign({
    email: 'me@example.com',
    aliases: [
      { email: 'Hello@example.com', name: '' },
      { email: '', name: '' },
    ],
  })
  render(<Card />)
  const from = screen.getByLabelText('From') as HTMLSelectElement
  expect([...from.options].map((option) => option.text)).toEqual(['me@example.com', 'Hello@example.com'])
  expect(from.value).toBe('')
  fireEvent.change(from, { target: { value: 'hello@example.com' } })
  await waitFor(() => expect(calls).toEqual([{ id: 'work', from: 'Hello@example.com', reply_to: '', cc: '', bcc: '' }]))

  const cc = screen.getByLabelText('Cc')
  fireEvent.change(cc, { target: { value: 'ada@example.com' } })
  fireEvent.blur(cc)
  await waitFor(() => expect(calls.at(-1)).toMatchObject({ from: 'Hello@example.com', cc: 'ada@example.com' }))

  fireEvent.change(from, { target: { value: '' } })
  await waitFor(() => expect(calls.at(-1)).toMatchObject({ from: '', cc: 'ada@example.com' }))

  // An alias since removed is not one to send from.
  act(() => {
    accounts$[0].compose_defaults.from.set('gone@example.com')
  })
  expect(from.value).toBe('')
  act(() => accounts$[0].aliases.set([]))
  expect(screen.queryByLabelText('From')).toBeNull()
})
