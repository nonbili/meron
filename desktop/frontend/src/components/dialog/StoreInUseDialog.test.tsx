import { afterEach, beforeEach, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { storeInUse$ } from '../../states/storeInUse'
import { StoreInUseDialog } from './StoreInUseDialog'

let calls: Array<[string, unknown]>
beforeEach(() => {
  calls = []
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          calls.push([command, payload])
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

test('speaks of another Meron app when the name is unknown, and quits', () => {
  storeInUse$.set({ app: null })
  render(<StoreInUseDialog />)
  expect(screen.getByRole('alertdialog').textContent).toContain('Another Meron app is already running')
  fireEvent.click(screen.getByRole('button', { name: 'Quit' }))
  expect(calls).toEqual([['app.exit', {}]])
})
