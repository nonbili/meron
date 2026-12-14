import { afterEach, expect, it } from 'bun:test'
import { cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import { accounts$ } from '../../states/accounts'
import type { Account } from '../../types'
import { AppConfirm } from '../dialog/AppConfirm'
import { ScheduledMailButton } from './ScheduledMail'
import { ScheduledList, ScheduledReader } from './ScheduledView'
import { scheduledView$ } from '../../states/scheduled'

afterEach(() => {
  cleanup()
  accounts$.set([])
  scheduledView$.set({ items: null, loadError: '', selected: '' })
})

it('lists scheduled mail, reads a message, and requires confirmation to resend an unconfirmed one', async () => {
  accounts$.set([{ id: 'alice', email: 'alice@example.com', display_name: 'Alice' } as Account])
  const calls: unknown[] = []
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: unknown) => {
          if (command === 'scheduled.list')
            return {
              items: [
                {
                  id: 'mail',
                  send_at: 100,
                  retry_at: 0,
                  status: 'uncertain',
                  detail: '',
                  subject: 'Overdue message',
                  to: 'bob@example.com',
                  account: 'alice',
                },
              ],
            }
          if (command === 'scheduled.read')
            return {
              from: 'alice@example.com',
              to: 'bob@example.com',
              cc: '',
              bcc: '',
              subject: 'Overdue message',
              body: 'See you soon',
              html: null,
              attachments: [{ filename: 'plan.pdf', mime: 'application/pdf', size: 2048 }],
            }
          calls.push({ command, payload })
          return {}
        },
      },
    },
  }

  const view = render(
    <>
      <ScheduledList />
      <ScheduledReader />
      <AppConfirm />
    </>,
  )
  fireEvent.click(await view.findByRole('button', { name: /Overdue message/ }))
  expect(await view.findByText('See you soon')).toBeTruthy()
  expect(view.getByText('plan.pdf')).toBeTruthy()

  fireEvent.click(view.getByRole('button', { name: 'Send now' }))
  const confirmation = await view.findByRole('alertdialog', { name: 'Delivery unconfirmed' })
  expect(calls).toHaveLength(0)
  fireEvent.click(within(confirmation).getByRole('button', { name: 'Cancel' }))
  await waitFor(() => expect(view.queryByRole('alertdialog')).toBeNull())

  fireEvent.click(view.getByRole('button', { name: 'Send now' }))
  fireEvent.click(within(await view.findByRole('alertdialog')).getByRole('button', { name: 'Send' }))
  await waitFor(() =>
    expect(calls).toEqual([
      {
        command: 'scheduled.sendNow',
        payload: { id: 'mail', send_at: undefined, confirm_uncertain: true },
      },
    ]),
  )

  // Discarding waits in the menu, away from a stray click.
  await waitFor(() => expect(view.getByRole('button', { name: 'More actions' })).toHaveProperty('disabled', false))
  fireEvent.click(view.getByRole('button', { name: 'More actions' }))
  fireEvent.click(view.getByRole('button', { name: 'Discard message' }))
  const discard = await view.findByRole('alertdialog', { name: 'Discard message' })
  expect(calls).toHaveLength(1)
  fireEvent.click(within(discard).getByRole('button', { name: 'Discard message' }))
  await waitFor(() => expect(calls).toHaveLength(2))
  expect(calls[1]).toMatchObject({ command: 'scheduled.dismiss', payload: { id: 'mail' } })
})

it('shows the rail tile only while mail is scheduled, with its count', async () => {
  let items: unknown[] = []
  const listeners: Record<string, () => void> = {}
  ;(window as any).runtime = {
    EventsOn: (name: string, callback: () => void) => {
      listeners[name] = callback
      return () => delete listeners[name]
    },
  }
  ;(window as any).go = { main: { App: { Invoke: async () => ({ items }) } } }

  const view = render(<ScheduledMailButton variant="rail" />)
  await waitFor(() => expect(listeners['scheduled.changed']).toBeDefined())
  expect(view.queryByRole('button', { name: 'Scheduled' })).toBeNull()

  items = [
    {
      id: 'a',
      send_at: 100,
      retry_at: 0,
      status: 'queued',
      detail: '',
      subject: 'A',
      to: 'b@example.com',
      account: 'x',
    },
    {
      id: 'b',
      send_at: 200,
      retry_at: 0,
      status: 'queued',
      detail: '',
      subject: 'B',
      to: 'b@example.com',
      account: 'x',
    },
  ]
  listeners['scheduled.changed']()
  const tile = await view.findByRole('button', { name: 'Scheduled' })
  expect(tile.parentElement?.textContent).toBe('2')

  items = []
  listeners['scheduled.changed']()
  await waitFor(() => expect(view.queryByRole('button', { name: 'Scheduled' })).toBeNull())
  delete (window as any).runtime
})

it('gives way to an account, a board or the calendar, and replaces the calendar itself', async () => {
  const { ui$ } = await import('../../states/ui')
  const { openScheduled } = await import('../../states/scheduled')
  const { openMailAccount } = await import('../../states/kanban')
  const { openCalendar } = await import('../../states/calendar')
  ;(window as any).go = { main: { App: { Invoke: async () => ({ items: [], events: [] }) } } }
  ui$.calendarOpen.set(true)
  openScheduled()
  expect(ui$.calendarOpen.peek()).toBe(false)
  expect(ui$.scheduledOpen.peek()).toBe(true)
  openCalendar()
  expect(ui$.scheduledOpen.peek()).toBe(false)
  openScheduled()
  openMailAccount('unified')
  expect(ui$.scheduledOpen.peek()).toBe(false)

  // Its own close button leads back out, the only way on a narrow window without the rail.
  openScheduled()
  const view = render(<ScheduledList />)
  fireEvent.click(view.getByRole('button', { name: 'Close' }))
  expect(ui$.scheduledOpen.peek()).toBe(false)
  ui$.calendarOpen.set(false)
})

it('announces a sent message, and clears one whose Sent copy is missing without asking', async () => {
  const { ui$ } = await import('../../states/ui')
  accounts$.set([{ id: 'alice', email: 'alice@example.com', display_name: 'Alice' } as Account])
  const listeners: Record<string, (detail?: unknown) => void> = {}
  ;(window as any).runtime = {
    EventsOn: (name: string, callback: (detail?: unknown) => void) => {
      listeners[name] = callback
      return () => delete listeners[name]
    },
  }
  const calls: string[] = []
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string) => {
          if (command === 'scheduled.list')
            return {
              items: [
                {
                  id: 'mail',
                  send_at: 100,
                  retry_at: 0,
                  status: 'unsaved',
                  detail: 'no Sent folder found',
                  subject: 'Report',
                  to: 'bob@example.com',
                  account: 'alice',
                },
              ],
            }
          if (command === 'scheduled.read')
            return { from: '', to: '', cc: '', bcc: '', subject: 'Report', body: '', html: null, attachments: [] }
          calls.push(command)
          return {}
        },
      },
    },
  }
  const view = render(
    <>
      <ScheduledMailButton variant="rail" />
      <ScheduledList />
      <ScheduledReader />
    </>,
  )
  await waitFor(() => expect(listeners['scheduled.sent']).toBeDefined())
  listeners['scheduled.sent']({ to: 'bob@example.com' })
  expect(ui$.toast.peek()).toBe('Scheduled message sent to bob@example.com')

  fireEvent.click(await view.findByRole('button', { name: /Report/ }))
  expect(await view.findByText('no Sent folder found')).toBeTruthy()
  fireEvent.click(view.getByRole('button', { name: 'Remove from list' }))
  await waitFor(() => expect(calls).toEqual(['scheduled.dismiss']))
  delete (window as any).runtime
})
