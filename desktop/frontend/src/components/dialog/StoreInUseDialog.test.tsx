import { afterEach, beforeEach, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { storeInUse$ } from '../../states/storeInUse'
import { StoreInUseDialog } from './StoreInUseDialog'

let calls: Array<[string, unknown]>
let refuse: boolean
beforeEach(() => {
  calls = []
  refuse = false
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          calls.push([command, payload])
          if (command === 'store.askOtherToQuit' && refuse) throw new Error('no answer')
          return { ok: true }
        },
      },
    },
  }
})

afterEach(() => {
  cleanup()
  storeInUse$.set(null)
  delete (window as any).go
})

test('stays hidden while no other app has the mail open', () => {
  render(<StoreInUseDialog />)
  expect(screen.queryByRole('alertdialog')).toBeNull()
})

test('names the other app and goes away once it closed', () => {
  storeInUse$.set({ app: 'Meron for GNOME' })
  render(<StoreInUseDialog />)
  const dialog = screen.getByRole('alertdialog')
  expect(dialog.textContent).toContain('Meron for GNOME is already running')
  expect(dialog.textContent).toContain(
    'Only one Meron app can use your accounts at a time. Quit Meron for GNOME to continue.',
  )
  act(() => storeInUse$.set(null))
  expect(screen.queryByRole('alertdialog')).toBeNull()
})

test('speaks of another Meron app when the name is unknown; Cancel quits this one', () => {
  storeInUse$.set({ app: null })
  render(<StoreInUseDialog />)
  expect(screen.getByRole('alertdialog').textContent).toContain('Another Meron app is already running')
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(calls).toEqual([['app.exit', {}]])
})

test('asks the other app to quit, and says so when it cannot be asked', async () => {
  storeInUse$.set({ app: 'Meron for GNOME' })
  render(<StoreInUseDialog />)
  refuse = true
  fireEvent.click(screen.getByRole('button', { name: 'Quit Meron for GNOME' }))
  await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('Please quit it yourself'))
  expect(calls).toEqual([['store.askOtherToQuit', {}]])
  refuse = false
  fireEvent.click(screen.getByRole('button', { name: 'Quit Meron for GNOME' }))
  await waitFor(() => expect(screen.queryByRole('alert')).toBeNull())
  // Busy until the other app has quit and `ready` closes the dialog.
  expect((screen.getByRole('button', { name: 'Cancel' }) as HTMLButtonElement).disabled).toBe(true)
})
