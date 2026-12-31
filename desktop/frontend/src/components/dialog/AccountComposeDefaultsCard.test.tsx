import { afterEach, beforeEach, expect, it } from 'bun:test'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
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

it('saves the finished addresses only, and clears them', async () => {
  render(<Card />)
  const cc = screen.getByLabelText('Cc')
  fireEvent.change(cc, { target: { value: 'ada@example.com, gra' } })
  await waitFor(() => expect(calls).toEqual([{ id: 'work', reply_to: '', cc: 'ada@example.com', bcc: '' }]))
  expect((cc as HTMLInputElement).value).toBe('ada@example.com, gra')

  fireEvent.change(cc, { target: { value: 'ada@example.com, grace, ' } })
  fireEvent.blur(cc)
  expect(calls).toHaveLength(1)
  expect(screen.getByLabelText('Cc').closest('[title]')).not.toBeNull()

  fireEvent.change(cc, { target: { value: '' } })
  await waitFor(() => expect(calls.at(-1)).toEqual({ id: 'work', reply_to: '', cc: '', bcc: '' }))
  expect(accounts$[0].compose_defaults.peek()).toBeNull()
})
