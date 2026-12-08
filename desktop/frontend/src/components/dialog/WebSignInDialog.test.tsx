import { afterEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { webSignIn$ } from '../../states/webSignIn'
import { WebSignInDialog } from './WebSignInDialog'

const previousGo = (window as any).go
afterEach(() => {
  cleanup()
  webSignIn$.set(null)
  ;(window as any).go = previousGo
})

function backend(handle: (command: string, payload: any) => unknown = () => ({ ok: true })) {
  const calls: { command: string; payload: any }[] = []
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          calls.push({ command, payload })
          return handle(command, payload)
        },
      },
    },
  }
  return calls
}

const SIGN_IN = { url: 'https://accounts.example/auth?state=s1', state: 's1', provider: 'gmail' }

it('shows nothing until a sign-in asks for it', () => {
  const view = render(<WebSignInDialog />)
  expect(view.queryByRole('dialog')).toBeNull()
})

it('opens the sign-in page and finishes with the pasted address', async () => {
  const calls = backend()
  const opened: string[] = []
  const realOpen = window.open
  window.open = ((url: string) => {
    opened.push(url)
    return null
  }) as typeof window.open
  try {
    webSignIn$.set(SIGN_IN)
    const view = render(<WebSignInDialog />)
    fireEvent.click(view.getByText('Open sign-in page'))
    expect(opened).toEqual([SIGN_IN.url])

    fireEvent.change(view.getByLabelText('Address from the address bar'), {
      target: { value: 'http://127.0.0.1:4711/?state=s1&code=c' },
    })
    fireEvent.click(view.getByText('Finish sign-in'))
    await waitFor(() => expect(webSignIn$.peek()).toBeNull())
    expect(calls).toEqual([
      { command: 'oauth.completeRedirect', payload: { url: 'http://127.0.0.1:4711/?state=s1&code=c' } },
    ])
  } finally {
    window.open = realOpen
  }
})

it('keeps the dialog open with the reason when the address does not work', async () => {
  backend(() => {
    throw new Error('That address belongs to no sign-in in progress. Start the sign-in again.')
  })
  webSignIn$.set(SIGN_IN)
  const view = render(<WebSignInDialog />)
  fireEvent.change(view.getByLabelText('Address from the address bar'), {
    target: { value: 'http://127.0.0.1/?state=x' },
  })
  fireEvent.click(view.getByText('Finish sign-in'))
  await view.findByText('That address belongs to no sign-in in progress. Start the sign-in again.')
  expect(webSignIn$.peek()).toEqual(SIGN_IN)
})

it('cancels the sign-in when the dialog is closed', async () => {
  const calls = backend()
  webSignIn$.set(SIGN_IN)
  const view = render(<WebSignInDialog />)
  await act(async () => fireEvent.click(view.getByText('Cancel')))
  expect(calls).toEqual([{ command: 'oauth.cancelRedirect', payload: { state: 's1' } }])
  expect(webSignIn$.peek()).toBeNull()
})
